//! The host beneath `std/term` (SPEC §6.1): raw mode for standard input,
//! a read that waits a while, and the terminal's size.
//!
//! The terminal is put back as it was however the program ends: the first
//! `term_raw(1)` keeps its settings and registers an `atexit` handler,
//! which `main` returning, a trap and the signal handler's exit all run.
//! Only `SIGKILL` leaves it raw. A run whose time is virtual (`ayu test`)
//! has no terminal: each is `-1`. A recording keeps what they answered.

use super::Data;
use super::cancel::Interrupt;
use super::memory::{read_string, write_bytes};
use super::record::{blocking_leaving_call, host_call, left, value};
use crate::replay::{Arg, Asked};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// How much one `term_read` takes at most.
const READ_MAX: usize = 4096;

/// Links `term_raw`, `term_read`, `term_take` and `term_size` into
/// `ayu:stdio`.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    linker
        .func_wrap(
            "ayu:stdio",
            "term_raw",
            |mut caller: Caller<'_, T>, on: i64| -> wasmtime::Result<i64> {
                let none = virtual_run(&mut caller);
                let o = host_call(
                    &mut caller,
                    "term.raw",
                    || Asked::new(&[Arg::Int(on)]),
                    || value(if none { -1 } else { raw(on != 0) }),
                )?;
                Ok(o.ret)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:stdio",
            "term_read",
            |mut caller: Caller<'_, T>, timeout_ms: i64| -> wasmtime::Result<i64> {
                let none = virtual_run(&mut caller);
                let interrupt = Interrupt::of(&mut caller);
                blocking_leaving_call(
                    &mut caller,
                    "term.read",
                    (timeout_ms, none, interrupt),
                    |(ms, _, _)| Asked::new(&[Arg::Int(*ms)]),
                    |(ms, none, interrupt)| {
                        if *none {
                            return value(-1);
                        }
                        // A wait that cancelling ends (SPEC §8.2): -2.
                        match read(*ms, interrupt) {
                            Read::Got(bytes) => left(Ok(bytes)),
                            Read::End => value(-1),
                            Read::Cancelled => value(-2),
                        }
                    },
                )
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:stdio",
            "term_take",
            |mut caller: Caller<'_, T>, buf: i32, n: i32| -> wasmtime::Result<()> {
                let bytes = std::mem::take(&mut caller.data_mut().host().pending);
                let n = (n.max(0) as usize).min(bytes.len());
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, &bytes[..n])
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    // A frame of std/term, written as it is (no line break) and flushed. A
    // recording keeps that it was written, not the text: a replay does not
    // draw on the terminal.
    linker
        .func_wrap(
            "ayu:stdio",
            "term_write",
            |mut caller: Caller<'_, T>, ptr: i32| -> wasmtime::Result<i64> {
                let none = virtual_run(&mut caller);
                let memory = caller.get_export("memory");
                let text = read_string(&mut caller, memory, ptr as u32 as i64).unwrap_or_default();
                let o = host_call(
                    &mut caller,
                    "term.write",
                    || Asked::new(&[Arg::Int(text.len() as i64)]),
                    || value(if none { -1 } else { write(&text) }),
                )?;
                Ok(o.ret)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:stdio",
            "term_size",
            |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                let none = virtual_run(&mut caller);
                let o = host_call(
                    &mut caller,
                    "term.size",
                    || Asked::new(&[]),
                    || value(if none { -1 } else { size() }),
                )?;
                Ok(o.ret)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}

/// Whether the run's time is virtual, as `ayu test`'s is: no terminal.
fn virtual_run<T: Data>(caller: &mut Caller<'_, T>) -> bool {
    super::sched::sched_of(caller).is_some() || caller.data_mut().host().virtual_clock.is_some()
}

/// The settings standard input had before the first `raw(true)`.
#[cfg(unix)]
static SAVED: std::sync::Mutex<Option<libc::termios>> = std::sync::Mutex::new(None);

/// Whether the keys are raw now: what is left to put back at exit. A
/// program that turned them back itself has left the screen already, and
/// writing the leaving sequence again would move the cursor back over
/// what it printed since.
#[cfg(unix)]
static RAW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Raw mode on or off: 0, or -1 without a terminal.
#[cfg(unix)]
fn raw(on: bool) -> i64 {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return -1;
    }
    let mut saved = SAVED.lock().unwrap();
    if !on {
        return match *saved {
            Some(t) => {
                RAW.store(false, std::sync::atomic::Ordering::SeqCst);
                // SAFETY: `t` came from `tcgetattr` on the same descriptor.
                if unsafe { libc::tcsetattr(0, libc::TCSANOW, &t) } == 0 {
                    0
                } else {
                    -1
                }
            }
            None => 0,
        };
    }
    // SAFETY: `termios` is plain data, filled in by `tcgetattr`.
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(0, &mut t) } != 0 {
        return -1;
    }
    if saved.is_none() {
        *saved = Some(t);
        // SAFETY: `restore` is an `extern "C" fn()` that only calls
        // `tcsetattr` and writes to standard output.
        unsafe { libc::atexit(restore) };
    }
    // SAFETY: `t` is a valid `termios`.
    unsafe { libc::cfmakeraw(&mut t) };
    RAW.store(true, std::sync::atomic::Ordering::SeqCst);
    if unsafe { libc::tcsetattr(0, libc::TCSANOW, &t) } == 0 {
        0
    } else {
        -1
    }
}

#[cfg(not(unix))]
fn raw(_on: bool) -> i64 {
    -1
}

/// Puts the terminal back as the program found it, when it ends: its
/// settings, and the screen std/term left (the main screen, the cursor
/// shown, no bracketed paste, the keyboard's protocol popped).
#[cfg(unix)]
extern "C" fn restore() {
    use std::io::Write;
    let Ok(mut saved) = SAVED.lock() else {
        return;
    };
    if !RAW.swap(false, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if let Some(t) = saved.take() {
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[0m\x1b[?2026l\x1b[<u\x1b[?2004l\x1b[?25h\x1b[?1049l");
        let _ = out.flush();
        // SAFETY: `t` came from `tcgetattr` on the same descriptor.
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &t) };
    }
}

/// What a read of standard input gave.
enum Read {
    /// Up to [`READ_MAX`] bytes; none if nothing came in time.
    Got(Vec<u8>),
    /// Its end.
    End,
    /// Its task was cancelled, or the run is ending.
    Cancelled,
}

/// What standard input has within `ms` milliseconds. The wait is cut into
/// slices, so that cancelling the task ends it within one.
#[cfg(unix)]
fn read(ms: i64, interrupt: &Interrupt) -> Read {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ms.max(0) as u64);
    loop {
        if interrupt.why().is_some() {
            return Read::Cancelled;
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let wait = match interrupt.slice() {
            Some(slice) => left.min(slice),
            None => left,
        };
        let mut fds = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout = wait.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: one valid `pollfd`.
        let n = unsafe { libc::poll(&mut fds, 1, timeout) };
        if n > 0 {
            break;
        }
        // Nothing yet (n < 0: interrupted, by a new size of the terminal
        // for one).
        if std::time::Instant::now() >= deadline {
            return Read::Got(Vec::new());
        }
    }
    let mut buf = vec![0u8; READ_MAX];
    // SAFETY: `buf` has room for `READ_MAX` bytes.
    let got = unsafe { libc::read(0, buf.as_mut_ptr().cast(), READ_MAX) };
    if got <= 0 {
        return Read::End;
    }
    buf.truncate(got as usize);
    Read::Got(buf)
}

#[cfg(not(unix))]
fn read(_ms: i64, _interrupt: &Interrupt) -> Read {
    Read::End
}

/// The terminal's columns * 65536 + rows, or -1 without one.
#[cfg(unix)]
fn size() -> i64 {
    // SAFETY: `winsize` is plain data, filled in by the ioctl.
    let mut w: libc::winsize = unsafe { std::mem::zeroed() };
    for fd in [1, 0, 2] {
        if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut w) } == 0 && w.ws_col > 0 {
            return i64::from(w.ws_col) * 65536 + i64::from(w.ws_row);
        }
    }
    -1
}

#[cfg(not(unix))]
fn size() -> i64 {
    -1
}

/// Writes `text` to standard output and flushes it: 0, or -1 on an error.
fn write(text: &str) -> i64 {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(_) => -1,
    }
}
