//! Where a run's time goes, by samples (SPEC §12.7, "Sampling").
//!
//! A thread of the sampler's own sends the program's thread a signal every
//! so often, and the handler writes down the addresses of the compiled code
//! it interrupted: the instruction, and the calls it is in. What they mean
//! is worked out after the run, from Wasmtime's map of machine code to Wasm
//! and the compiler's map of Wasm to lines.
//!
//! Wasmtime's own `GuestProfiler` is not used: it samples where an epoch is
//! checked, at the start of functions and loops, so the time of a line in
//! the middle of a loop is written down at the loop.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result;

use super::{Host, RunOptions, Runner};
use crate::lines::{Line, Lines};

/// How many calls of compiled code a sample keeps, the innermost first.
/// Time in a helper (`ayu.alloc`) belongs to the line that called it, which
/// is a few calls up.
pub const DEPTH: usize = 32;

/// How many samples are kept; later ones are only counted. A minute of one
/// thread, at a sample each millisecond.
const MOST: usize = 60_000;

struct Buffer {
    /// The compiled code's addresses.
    code: Range<usize>,
    /// `MOST` samples of `DEPTH` offsets into the code, plus one; 0 is none.
    frames: Box<[AtomicUsize]>,
    /// Each sample's return address of a function without a frame record
    /// (see [`return_address`]), as an offset plus one; 0 if not in the
    /// code. Whether the interrupted function is one is known only after
    /// the run, so it is kept for every sample.
    leaf: Box<[AtomicUsize]>,
    taken: AtomicUsize,
    /// Samples that found the thread outside the compiled code.
    outside: AtomicUsize,
}

// One run is profiled in a process: a signal handler has no argument of its
// own to find the buffer by.
static BUFFER: OnceLock<Buffer> = OnceLock::new();

/// The threads that run the program now, which are sent the signals.
static THREADS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Whether a run is being sampled.
static ON: AtomicBool = AtomicBool::new(false);

/// A thread that runs the program, until it is dropped there.
pub struct Sampled(usize);

/// This thread runs the program from here on; nothing in a run that is not
/// sampled.
pub fn thread() -> Option<Sampled> {
    ON.load(Ordering::SeqCst).then(|| {
        // Safety: it has no conditions.
        let id = unsafe { libc::pthread_self() } as usize;
        THREADS.lock().unwrap().push(id);
        Sampled(id)
    })
}

impl Drop for Sampled {
    fn drop(&mut self) {
        // Under the lock the signals are sent under: none is sent to a
        // thread that has ended.
        THREADS.lock().unwrap().retain(|t| *t != self.0);
    }
}

/// The interrupted instruction's address, the frame pointer, and the link
/// register (aarch64) or the stack pointer (x86-64).
///
/// # Safety
///
/// `context` is what the kernel gave a handler installed with `SA_SIGINFO`.
unsafe fn registers(context: *mut libc::c_void) -> (usize, usize, usize) {
    let context = context.cast::<libc::ucontext_t>();
    // Safety: the caller's.
    unsafe {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            let s = &(*(*context).uc_mcontext).__ss;
            (s.__pc as usize, s.__fp as usize, s.__lr as usize)
        }
        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        {
            let s = &(*(*context).uc_mcontext).__ss;
            (s.__rip as usize, s.__rbp as usize, s.__rsp as usize)
        }
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        {
            let m = &(*context).uc_mcontext;
            (m.pc as usize, m.regs[29] as usize, m.regs[30] as usize)
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            let r = &(*context).uc_mcontext.gregs;
            (
                r[libc::REG_RIP as usize] as usize,
                r[libc::REG_RBP as usize] as usize,
                r[libc::REG_RSP as usize] as usize,
            )
        }
    }
}

/// Where a function that keeps no frame record (it calls nothing and uses
/// no stack) returns to, from what [`registers`] gave as its third: the
/// link register on aarch64, the top of the stack on x86-64. In any other
/// function it may be something else, so it is used only for those.
///
/// # Safety
///
/// `register` is the third of [`registers`] of an interrupted thread.
unsafe fn return_address(register: usize) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        if register == 0 || !register.is_multiple_of(align_of::<usize>()) {
            return 0;
        }
        // Safety: the interrupted thread's stack pointer, in its stack.
        unsafe { *(register as *const usize) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        register
    }
}

/// Only what may run in a signal handler: no lock, no allocation, no call
/// that sets `errno`.
extern "C" fn on_signal(_: libc::c_int, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
    let Some(b) = BUFFER.get() else { return };
    // Safety: the kernel's own argument.
    let (mut pc, mut fp, ra) = unsafe { registers(context) };
    if !b.code.contains(&pc) {
        // Waiting, or in the runtime: the host's code need not keep frame
        // pointers, so the line that called it is not looked for.
        b.outside.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let n = b.taken.fetch_add(1, Ordering::Relaxed);
    if n >= MOST {
        return;
    }
    // Safety: `ra` is the interrupted thread's, as `return_address` needs.
    let leaf = unsafe { return_address(ra) };
    if b.code.contains(&leaf) {
        b.leaf[n].store(leaf - b.code.start + 1, Ordering::Relaxed);
    }
    for k in 0..DEPTH {
        b.frames[n * DEPTH + k].store(pc - b.code.start + 1, Ordering::Relaxed);
        if fp == 0 || !fp.is_multiple_of(align_of::<usize>()) {
            return;
        }
        // Safety: compiled code keeps frame pointers (Wasmtime walks its own
        // stacks by them), so in a function whose `pc` is in the code `fp` is
        // its frame, or its caller's while it is being entered. Both hold
        // the caller's frame pointer and then the return address.
        let (up, back) = unsafe { (*(fp as *const usize), *(fp as *const usize).add(1)) };
        // The stack grows down: a frame that is not above this one is none.
        if up <= fp || !b.code.contains(&back) {
            return;
        }
        // The call, not what follows it, which may be another line's.
        pc = back - 1;
        fp = up;
    }
}

/// What a run's samples found.
pub struct Samples {
    /// The calls each sample was in, the innermost first: the function's
    /// name, and its line with those of the calls it is expanded in. A
    /// helper of the compiler's (`ayu.alloc`) has no line.
    pub stacks: Vec<Vec<(String, Vec<Line>)>>,
    /// Samples that found a thread waiting or in the runtime.
    pub outside: usize,
    /// Those past the most kept.
    pub lost: usize,
}

/// [`super::run_with`] of a module with [`crate::codegen::Options::lines`],
/// sampled each millisecond on every thread of the program. Once in a process.
pub fn run(
    wasm: &[u8],
    name: &str,
    args: &[i64],
    options: RunOptions,
) -> (Result<(Option<i64>, Host)>, Samples) {
    let none = Samples {
        stacks: Vec::new(),
        outside: 0,
        lost: 0,
    };
    let runner = match Runner::with_perf_map(wasm, options.perf_map) {
        Ok(r) => r,
        Err(e) => return (Err(e), none),
    };
    let module = runner.core.module.clone();
    let text = module.text().as_ptr_range();
    let code = text.start as usize..text.end as usize;
    let (result, addresses, outside, lost) = sampled(code, Duration::from_millis(1), || {
        runner.call(name, args, options)
    });
    let lines = Lines::of_module(wasm);
    let map: Vec<(usize, Option<u32>)> = module
        .address_map()
        .map(Iterator::collect)
        .unwrap_or_default();
    // Each function's offset, length, name, and whether it keeps no frame
    // record.
    let mut functions: Vec<_> = module
        .functions()
        .map(|f| {
            (
                f.offset,
                f.len,
                f.name.unwrap_or_default(),
                f.leaf_without_frame,
            )
        })
        .collect();
    functions.sort();
    let function_at = |at: usize| {
        let i = functions.partition_point(|f| f.0 <= at);
        i.checked_sub(1)
            .map(|i| &functions[i])
            .filter(|f| at < f.0 + f.1)
    };
    let frame = |at: usize| {
        let function = function_at(at);
        let name = function.map_or("?".to_string(), |f| f.2.clone());
        let offset = function.and_then(|f| wasm_offset(&map, f.0..f.0 + f.1, at));
        let lines = match (&lines, offset) {
            (Some(l), Some(offset)) => l.at(offset),
            _ => Vec::new(),
        };
        (name, lines)
    };
    let stacks = addresses
        .iter()
        .map(|(s, leaf)| {
            // In a function without a frame record, the frame pointer is its
            // caller's, so the walk went past the caller: it is put back from
            // where the function returns to.
            let mut s = s.clone();
            let frameless = s
                .first()
                .and_then(|&at| function_at(at))
                .is_some_and(|f| f.3);
            if let (true, Some(back)) = (frameless, leaf) {
                s.insert(1, back - 1);
            }
            let calls = s.iter().map(|&at| frame(at));
            // The way in from the host is code of the engine's, not a call.
            calls.filter(|(name, _)| name != "?").collect()
        })
        .collect();
    let samples = Samples {
        stacks,
        outside,
        lost,
    };
    (result, samples)
}

/// Where in the Wasm the machine code at `at` is from, in the function at
/// `function`. `map` says it from each address up to the next, and says
/// `None` of instructions that Cranelift added (a constant, a move between
/// registers: on x86-64, most of a short loop): those are counted with what is
/// before them in the function, or else with what follows.
fn wasm_offset(map: &[(usize, Option<u32>)], function: Range<usize>, at: usize) -> Option<u32> {
    let first = map.partition_point(|m| m.0 < function.start);
    let next = map.partition_point(|m| m.0 <= at);
    let end = map.partition_point(|m| m.0 < function.end);
    let before = map.get(first..next)?.iter().rev().find_map(|m| m.1);
    before.or_else(|| map.get(next..end)?.iter().find_map(|m| m.1))
}

/// What a sample found: the offsets into the code of its calls, the
/// innermost first, and where a function without a frame record would
/// return to (see [`return_address`]), if that is in the code.
type Stack = (Vec<usize>, Option<usize>);

/// Runs `f`, its threads sampled each `every`, with compiled code at `code`:
/// what it gave, each sample's [`Stack`], how many were outside the code,
/// and how many were not kept.
fn sampled<R>(
    code: Range<usize>,
    every: Duration,
    f: impl FnOnce() -> R,
) -> (R, Vec<Stack>, usize, usize) {
    let b = BUFFER.get_or_init(|| Buffer {
        code,
        frames: (0..MOST * DEPTH).map(|_| AtomicUsize::new(0)).collect(),
        leaf: (0..MOST).map(|_| AtomicUsize::new(0)).collect(),
        taken: AtomicUsize::new(0),
        outside: AtomicUsize::new(0),
    });
    // Safety: a handler that only does what a handler may. `SA_RESTART`, so
    // that a read the signal interrupts goes on; `SA_ONSTACK`, as Wasmtime's
    // own handlers have it, for a signal close to the end of the stack.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_signal as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART | libc::SA_ONSTACK;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut());
    }
    ON.store(true, Ordering::SeqCst);
    let result = std::thread::scope(|s| {
        s.spawn(|| {
            while ON.load(Ordering::SeqCst) {
                std::thread::sleep(every);
                for t in THREADS.lock().unwrap().iter() {
                    // Safety: the thread takes itself off the list, under
                    // the lock, before it ends.
                    unsafe { libc::pthread_kill(*t as libc::pthread_t, libc::SIGPROF) };
                }
            }
        });
        // Also when `f` panics: or the scope would wait forever.
        struct Stop;
        impl Drop for Stop {
            fn drop(&mut self) {
                ON.store(false, Ordering::SeqCst);
            }
        }
        let _stop = Stop;
        let _this = thread();
        f()
    });
    let taken = b.taken.load(Ordering::Relaxed);
    let stacks = (0..taken.min(MOST))
        .map(|n| {
            let calls = b.frames[n * DEPTH..(n + 1) * DEPTH]
                .iter()
                .map(|a| a.load(Ordering::Relaxed))
                .take_while(|&a| a != 0)
                .map(|a| a - 1)
                .collect();
            let leaf = b.leaf[n].load(Ordering::Relaxed).checked_sub(1);
            (calls, leaf)
        })
        .collect();
    (
        result,
        stacks,
        b.outside.load(Ordering::Relaxed),
        taken.saturating_sub(MOST),
    )
}

#[cfg(test)]
mod tests {
    use super::wasm_offset;

    /// Wrong at first: such an instruction had no line, so its time was
    /// counted for the function's caller.
    #[test]
    fn an_instruction_cranelift_added_is_counted_with_its_neighbours() {
        // Functions at 0..100 and 100..200.
        let map = [
            (0, None),
            (10, Some(1)),
            (20, None),
            (30, Some(3)),
            (90, None),
            (100, None),
            (110, Some(7)),
        ];
        let at = |at: usize| {
            let function = if at < 100 { 0..100 } else { 100..200 };
            wasm_offset(&map, function, at)
        };
        assert_eq!(at(15), Some(1));
        assert_eq!(at(20), Some(1));
        assert_eq!(at(29), Some(1));
        assert_eq!(at(30), Some(3));
        assert_eq!(at(95), Some(3));
        // Nothing before it in its own function: what follows, and never
        // the function before.
        assert_eq!(at(5), Some(1));
        assert_eq!(at(105), Some(7));
        assert_eq!(wasm_offset(&map, 100..110, 105), None);
        assert_eq!(wasm_offset(&[], 0..100, 5), None);
    }
}
