//! Emits a WebAssembly binary module from the typed IR.
//!
//! Value representation:
//! - `Int`           -> i64
//! - `Bool`          -> i32 (0 or 1)
//! - struct / enum   -> i32 pointer into linear memory
//! - `()` / `Never`  -> no value
//!
//! Heap objects are reference counted (see `RcPlan` and SPEC §9), atomically
//! in modules with threads. Builtins are imported only when used, from the module of the capability
//! they need (e.g. `ayu:stdio`).
//!
//! Contract clauses and holes are *sites*. When one fails at run time, the
//! module stores the site's id in the exported global `ayu_fail` and traps.
//! The custom section `ayu:sites` describes every site, one per line:
//! `kind<TAB>function<TAB>line<TAB>col<TAB>source text`. Site `n` is line `n`.
//! Failing therefore needs no import, and the import section still lists only
//! capabilities.
//!
//! Modules that `spawn` follow wasi-threads (SPEC §8.4): they import a shared
//! memory as `env.memory` and `wasi.thread-spawn`, and export
//! `wasi_thread_start`. Every thread is a separate instance, so per-instance
//! globals cannot hold shared state: the heap's bump offset lives at address 0
//! and is advanced with an atomic add. A task is a heap object:
//! `[0] state (0 running, 1 done, 2 failed, 3 failed and handled by `try_join`) | [4] failed site | [8] which function |
//! [12] next task in its school | [16] result | [24] [32] failed values |
//! [40] cancelled | [44] parent task | [48] address it waits at |
//! [52] spawns until its school looks for finished tasks | [56] deadline |
//! [64] the failures there had been when it last looked | [72..] arguments`.
//! `wasi_thread_start` calls the function, stores the result, sets the state
//! and wakes any `join` waiting on it.
//!
//! Cancellation (SPEC §8.2): each thread keeps its task in a global (0 in the
//! main thread). A task is cancelled if its flag or that of a task above it
//! (through `parent`) is set; a task holds a reference to its parent, so the
//! chain stays alive. Before a wait that cancellation interrupts, a task
//! stores the address it waits at; `cancel` sets the flag and wakes that
//! address. Tasks below it see the flag the next time their waits time out
//! (every 10 ms), or at once under the deterministic scheduler, where
//! `cancel` wakes every waiting thread. A task is also cancelled once its
//! deadline passes (a `school(deadline_ms: ...)` it or a task above it was
//! spawned in; a second global holds the deadline for the tasks the thread
//! spawns now), and once the host sets the shutdown cell, when the requests
//! of a stopping server have had their grace period.
//!
//! Schools (SPEC §8.2): every function in a threaded module is a school, and so
//! is every `school { }` block. A school links the tasks spawned in it through
//! their `next` field and waits for them when it ends. A task the school returns
//! is not waited for: it is marked as unowned (`next = -1`) and the caller
//! adopts it into its own school. In threaded modules a failure throws the
//! `ayu.fail` exception instead of trapping: `wasi_thread_start` catches it and
//! records it in the task, and `join` or the end of the school throws it again
//! in the parent. (wasi-threads ends the whole program when any thread traps.) Modules that use channels but never
//! spawn get the shared memory without the thread imports.
//!
//! A channel is a ring buffer behind a lock:
//! `[0] lock | [4] slots | [8] unbuffered | [16] received (i64) | [24] sent (i64) | [32..] slots`.
//! The two counters only grow; a waiter sleeps on one of them with
//! `memory.atomic.wait64` until it changes. An unbuffered channel has one slot,
//! and `send` also waits until its value has been received.
//!
//! A function with `ensures` clauses is split in two: the exported/called
//! function checks `requires`, calls the body as a separate function (so an
//! early `return` still reaches the checks), then checks `ensures`.

use std::collections::{BTreeSet, HashMap, HashSet};

mod tail_cons;

use crate::ast::{BinOp, UnOp};
use crate::layout::BESIDE_TAG;
use crate::lines::{Refused, Remark};
use crate::range::Ranges;
use crate::typeck::*;
use crate::types::{Ty, TyKind, Types, WORD_FLOAT, WORD_INT, WORD_NAN};
use wasm_encoder::{
    BlockType, Catch, CodeSection, ConstExpr, CustomSection, DataSection, ElementSection, Elements,
    EntityType, ExportKind, ExportSection, Function, FunctionSection, GlobalSection, GlobalType,
    ImportSection, InstructionSink, MemArg, MemArgTarget, MemorySection, MemoryType, Module,
    NameMap, NameSection, RefType, TableSection, TableType, TagKind, TagSection, TagType,
    TypeSection, ValType,
};

/// Global 0 holds the next free heap address. Address 0 is never handed out.
const HEAP_PTR: u32 = 0;
/// Every heap object is preceded by an 8-byte header: `[-8] size | [-4] rc`.
/// `size` is the object's size rounded up to 8 bytes; `rc` is its reference
/// count, or negative for static objects (string literals), which are never freed.
pub const HEADER: u32 = 8;
const HDR_SIZE: u32 = 0;
/// The low bit of an object's size, which is a multiple of 8: set by
/// `Secret.new` on what a `Secret` holds (SPEC §4), so that whatever lets go
/// of the object last, through the `Secret` or a variable that held the value
/// before, fills it with zeros ([`wipe_marked`]). Not a bit of the count,
/// which many places compare with 1. Only a module that makes a `Secret` has
/// objects with it, and only such a module tests it.
const WIPE: i32 = 1;
pub const HDR_RC: u32 = 4;
/// Free lists, in modules without threads: the head of the list for objects
/// of size `8 * k` is at `FREE_LISTS + 4 * k` (k = 1..=128). Slot 0 heads
/// the list of larger objects, of which the first that fits is taken (see
/// [`first_fit`]).
const FREE_LISTS: u32 = 8;
/// In modules with threads: the lock that guards the free lists, which are
/// shared: slot `k` heads a stack of batches of freed objects of size
/// `8 * k`. A batch is a list linked through the objects' first words, and
/// the header of its first object (the count's place) links to the next batch.
const FREE_LOCK: u32 = 4;
/// In modules with threads: the list of caches that no thread uses, linked
/// through their first words. An i64: the first cache in its low half, and
/// in its high half a count of the changes made to the list, so that a
/// thread can take a cache or leave one with a compare-and-exchange and no
/// lock (a head that is the same cache again after other changes does not
/// compare equal). In the two slots after the last.
const CACHES: u32 = FREE_LISTS + 4 * 140;
/// In modules with threads: the global that holds the running thread's cache
/// of freed objects, or 0 in a thread that is not a task (the one that runs
/// `main`) until it first allocates or frees, when it takes one. A module with threads keeps the end
/// of its heap in memory, so the global [`HEAP_PTR`] is free for this.
///
/// A cache has 16 bytes for each size `8 * k`, at `16 * k`: `[0]` a list of
/// freed objects, `[4]` how many, `[8]` a spare batch, `[12]` how many
/// objects a batch has. Allocating pops the list and freeing pushes, with no
/// lock and no atomic instruction. Only a full list (a batch) or an empty one
/// goes to the shared lists, a batch at a time.
const CACHE: u32 = HEAP_PTR;
const CACHE_SIZE: i32 = CACHE_REGION as i32 + 4;
/// In a cache, after the sizes' 16 bytes: 1 once a size's batch has grown
/// (see [`grow_batch`]), until the task gives back what it kept (see
/// [`give_back`]).
const CACHE_GROWN: u32 = 16 * 129;
/// After it: the region the thread is in (see `src/region.rs`), or 0. It is
/// the address of what [`region_begin_function`] kept: the cache as it was
/// before the region, [`CACHE_SIZE`] bytes, then the list of what the region
/// took from the other threads' memory ([`REGION_TOOK`]).
///
/// In a region the cache's lists start empty and take any number of objects,
/// so nothing made in it goes to the shared lists, and nothing comes from
/// them: new small objects come from the thread's chunk, and each new chunk
/// and each large object is put on the region's list ([`REGION_TOOK`]; one
/// it lets go of is kept for its next, [`REGION_FREED`]). At its end those
/// go back whole, and the cache is as it was, its chunk too: what the
/// region made is given back all at once.
const CACHE_REGION: u32 = CACHE_GROWN + 4;
/// In what a region kept, after the cache: the first of the large objects
/// the region took, each linked to the next through the word after its end
/// (its size in the header leaves that word out while the region has it).
const REGION_TOOK: u32 = CACHE_SIZE as u32;
/// After it: those of them the region has let go of, linked through their
/// first words as freed objects are. The region takes its next large object
/// from these if one fits, so a loop in it that makes one and lets it go
/// each round holds one, not one a round.
const REGION_FREED: u32 = REGION_TOOK + 4;
const CACHE_COUNT: u32 = 4;
const CACHE_SPARE: u32 = 8;
/// How many objects of the size a batch has, or 0 for [`BATCH`].
const CACHE_LIMIT: u32 = 12;
/// In a cache, where no size's 16 bytes are (the sizes start at 8, at 16):
/// what is left of the thread's chunk of new memory, from here to the end.
/// Not at 0: a cache no thread uses is linked to the next through its first
/// word (see [`CACHES`]).
const CACHE_CHUNK: u32 = 4;
const CACHE_CHUNK_END: u32 = 8;
/// The size of the thread's next chunk, or 0 for [`FIRST_CHUNK`].
const CACHE_CHUNK_SIZE: u32 = 12;
/// The most memory a thread takes for its new small objects at a time. When
/// each object of new memory came from one bump shared by every thread, the
/// objects of different threads lay side by side, in the same lines of the
/// CPU's cache, and every change of a count in one thread took the line from
/// the others. A chunk of a thread's own keeps its objects together
/// (binary-trees of the Benchmarks Game on 4 threads: 10.0 s to 8.2 s, with
/// batches that grow).
const CHUNK: i32 = 64 * 1024;
/// A thread's first chunk; each next one is twice the last, up to [`CHUNK`].
/// More than [`SMALL_MAX`], so that a chunk is a large object.
const FIRST_CHUNK: i32 = 2 * 1024;
/// A batch's objects at first (see [`batch`]).
const BATCH: i32 = 32;
/// The most bytes of objects of one size a batch grows to (see
/// [`grow_batch`]). An object freed into the shared lists is taken by any
/// thread, and lies in a line of the CPU's cache with objects another thread
/// still uses: with batches of 32 objects, the nodes of binary-trees went
/// from thread to thread, and 4 threads took 4.9 times the CPU of one for
/// its work.
const BATCH_BYTES: i32 = 64 * 1024;
const SMALL_MAX: i32 = 1024;

/// The bytes from which an array that grows takes any large object with the
/// room (see [`room_to_grow`]).
const GROWS_WHOLE: i32 = 16 << 10;
/// In modules without threads, objects of at most [`PAGED_MAX`] bytes live
/// in pages of [`PAGE`] bytes, each of one size, so that objects allocated one after another lie
/// together however the program has freed and reused memory before: with
/// one list a size, freed objects of all the heap come back in the order
/// they were freed, and a list built from them is walked all over memory
/// (`lists` in `bench/`, the same work 20 times, took 1.3 ms the first time
/// and 7 ms the last).
///
/// For the size `8 * k`: the list at `FREE_LISTS + 4 * k` holds the freed
/// objects of the *current* page only, the page is at `PAGES + 4 * k`, and
/// at `PAGES_FREE + 4 * k` is a stack of the other pages that have freed
/// objects. An object freed to another page goes on that page's own list;
/// allocation uses up the current page (its freed objects, then the part
/// never used) before it takes the next page off the stack, or a new one.
///
/// A page starts at a multiple of [`PAGE`], so an object's page is its
/// address with the low bits cleared, and begins with 16 bytes: its list of
/// freed objects (empty while it is the current page), the next page of
/// the stack, where its never-used part begins, and the list an object
/// freed in it goes on. That is the size's while the page is the current
/// one and the page's own while it is on the stack, so freeing reads where
/// to push and does not ask which page this is; it is 0 in a page that is
/// neither (used up, with nothing freed since), which the next object
/// freed in it puts on the stack.
const PAGES: u32 = FREE_LISTS + 4 * 142;
const PAGES_FREE: u32 = PAGES + 4 * 129;
/// In modules with threads, which have no pages: for each site of a region
/// (see `src/region.rs`), how many more times it goes without one, as the
/// site's global is without threads. In memory, so that a task that starts
/// knows what the tasks before it found: each thread has globals of its
/// own, which start again, and a task that makes little would open a region
/// each time it ran. Threads read and write it with no lock: a count that
/// is off by some only moves when the site next opens one. Sites past
/// [`REGION_WAITS_CELLS`] share a cell with an earlier one.
const REGION_WAITS: u32 = PAGES;
const REGION_WAITS_CELLS: u32 = 2 * 129;
const PAGE_BITS: u32 = 12;
const PAGE: i32 = 1 << PAGE_BITS;
const PAGE_LIST: u32 = 0;
const PAGE_NEXT: u32 = 4;
const PAGE_UNUSED: u32 = 8;
const PAGE_TARGET: u32 = 12;
const PAGE_HEADER: i32 = 16;
/// The largest object that lives in a page.
const PAGED_MAX: i32 = 128;
/// String literals start here; the heap starts after them.
const STATIC_START: u32 = PAGES_FREE + 4 * 129;
/// What [`TRACE_ON`] holds from where the function that makes a span calls
/// the span's function to where that one begins ([`traced_function`]).
const TRACE_INSIDE: i32 = 2;
/// 1 while the program has turned tracing off (`set_tracing(false)`, SPEC
/// §12.7): a trace point calls the host only if [`TRACE_ON`] is set and
/// this is 0. It is in memory, not a global, so that one write turns it off
/// in every thread of the run (their memory is shared; each has its own
/// globals). The host writes it, under the run's `TraceControl`.
pub const TRACE_OFF: u32 = FREE_LISTS + 4 * 138;
/// In modules with threads: whether a wait of the module has no timeout: 0
/// until the first `spawn` asks the host ([`Waits`]), then 1 (none) or 2
/// (slices of [`JOIN_WAIT_NS`]).
const WAIT_FOREVER: u32 = FREE_LISTS + 4 * 139;
/// In modules with threads: how many tasks have failed so far. A task adds
/// itself after it has stored its state (and so does the host, for one that
/// stopped on a trap), so a school that finds the count as it left it has
/// no newly failed task in its list.
pub const FAILURES: u32 = FREE_LISTS + 4 * 137;
/// In modules with threads: how many `select`s sleep on [`SEND_COUNT`]
/// (counted as [`CHAN_SLEEPERS`] is).
const SELECT_SLEEPERS: u32 = FREE_LISTS + 4 * 136;
/// In modules with threads built for `ayu bench`: two i64s, the objects and
/// the bytes that tasks which have ended allocated (see [`BenchGen`]).
const BENCH_COUNTS: u32 = FREE_LISTS + 4 * 132;
/// In modules with threads: 1 once every task is cancelled, which the host
/// sets when a shutdown's grace period is over (SPEC §8.2).
pub const SHUTDOWN_CELL: u32 = FREE_LISTS + 4 * 130;
/// In modules with threads: the number of sends so far (wrapping), which a
/// `select` with no ready channel sleeps on. In the free-list slot after the last.
const SEND_COUNT: u32 = FREE_LISTS + 4 * 129;
/// Array layout: `[0] len | [4] capacity | [8..] one slot per element`.
const ARR_LEN: u32 = 0;
const ARR_CAP: u32 = 4;
const ARR_SLOTS: u32 = 8;
/// The size of an array's slots: 8 bytes, but one in `Bytes` and an
/// `Array[Bool]`, and four in an `Array[Float32]`.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    One,
    Four,
    Eight,
}
/// How far to shift an index for its slot's offset.
fn shift(slot: Slot) -> i32 {
    match slot {
        Slot::One => 0,
        Slot::Four => 2,
        Slot::Eight => 3,
    }
}
/// The largest array capacity: its slots must fit in 32-bit memory.
const ARR_MAX: i64 = 1 << 28;
/// String layout: `[0] len (bytes) | [4..] UTF-8 bytes`.
const STR_LEN: u32 = 0;
const STR_BYTES: u32 = 4;
const STR_HELPERS: [&str; 21] = [
    "ayu.str_concat",
    "ayu.str_eq",
    "ayu.int_to_str",
    "ayu.str_find",
    "ayu.str_slice",
    "ayu.str_starts_with",
    "ayu.str_ends_with",
    "ayu.str_trim",
    "ayu.str_is_int",
    "ayu.str_parse_int",
    "ayu.str_byte",
    "ayu.char_to_str",
    "ayu.str_compare",
    "ayu.str_compare_borrowed",
    "ayu.str_append_int",
    "ayu.str_case",
    "ayu.str_split",
    "ayu.str_append_short",
    "ayu.str_find_borrowed",
    "ayu.str_room",
    "ayu.int_len",
];
const STR_CONCAT: u32 = 0;
/// `ayu.str_find` that drops neither string (see [`StrOp::Find`]'s reads).
const STR_FIND_BORROWED: u32 = 18;
/// The length from which a string that is appended to gets room to grow
/// (see [`str_concat_function`]). Below it, copying is cheap, and most
/// strings made of two or three parts stay as long as their text.
const STR_GROWS: i32 = 32;
const STR_EQ: u32 = 1;
const INT_TO_STR: u32 = 2;
const STR_APPEND_INT: u32 = 14;
const STR_APPEND_SHORT: u32 = 17;
/// `ayu.str_room(n)`: an empty string with room for `n` bytes (see
/// [`Ctx::sized_parts`]).
const STR_ROOM: u32 = 19;
/// `ayu.int_len(n)`: the bytes `n` takes written out.
const INT_LEN: u32 = 20;

/// The helper index of a [`StrOp`], after the first three helpers.
fn str_op_index(op: StrOp) -> u32 {
    3 + match op {
        StrOp::Find | StrOp::FindFrom => 0,
        StrOp::Slice => 1,
        StrOp::StartsWith => 2,
        StrOp::EndsWith => 3,
        StrOp::Trim => 4,
        StrOp::IsInt => 5,
        StrOp::ParseInt => 6,
        StrOp::Byte => 7,
        StrOp::FromChar => 8,
        StrOp::Compare => 9,
        // (After the second `compare` and `append_int`.)
        StrOp::Case => 12,
        StrOp::Split => 13,
        StrOp::Word => unreachable!("read where it is"),
    }
}
/// In modules with threads, address 0 holds the number of heap bytes handed out.
const HEAP_CELL: u32 = 0;
/// The largest shared memory, in 64 KiB pages (1 GiB). Shared memories need a maximum.
const MAX_SHARED_PAGES: u64 = 16384;
pub const TASK_STATE: u32 = 0;
pub const TASK_SITE: u32 = 4;
/// The failed site the host records for a task that stopped on a Wasm trap
/// (running out of stack, say): no site of the program.
pub const TRAP_SITE: i32 = -1;
const TASK_CASE: u32 = 8;
const TASK_NEXT: u32 = 12;
const TASK_RESULT: u32 = 16;
const TASK_LEFT: u32 = 24;
const TASK_RIGHT: u32 = 32;
/// An i32, 1 once `cancel` was called on the task.
pub const TASK_CANCEL: u32 = 40;
/// The task whose thread spawned this one (0 for the main thread).
pub const TASK_PARENT: u32 = 44;
/// The address the task waits at, for `cancel` to wake it.
const TASK_WAITING: u32 = 48;
/// An i64: when the task is cancelled, on the clock of `ayu:clock.passed`,
/// or 0 for never. A task takes the deadline its spawner's thread had for
/// the tasks it spawned, so the deadlines of the tasks above it are in it.
pub const TASK_DEADLINE: u32 = 56;
/// In the first task of a school's list, for `ayu.school_prune`: how many
/// more spawns go by before the school walks its list again (0: at the next
/// one), and what [`FAILURES`] was when it last did.
const TASK_BUDGET: u32 = 52;
const TASK_SEEN: u32 = 64;
/// An i32: the log level of the thread that spawned it (SPEC §6.1), which
/// the task starts with, in a module that logs.
const TASK_LOG: u32 = 68;
const TASK_ARGS: u32 = 72;
/// A school walks its list at least once in this many spawns.
const PRUNE_EVERY: i32 = 16;
/// The `ayu.fail` exception tag, in modules with threads.
const FAIL_TAG: u32 = 0;
/// Helper functions that follow `ayu.alloc` in modules with threads.
const HELPERS: [&str; 14] = [
    "ayu.task_wait",
    "ayu.school_end",
    "ayu.school_prune",
    "ayu.adopt",
    "ayu.task_settle",
    "ayu.cancelled",
    "ayu.cancel",
    "ayu.task_join",
    "ayu.fail",
    "ayu.alloc_slow",
    "ayu.free_slow",
    "ayu.give_back",
    "ayu.region_begin",
    "ayu.region_end",
];
/// The helper functions after those in a page ([`Options::page`]).
const PAGE_HELPERS: [&str; 4] = [
    "ayu.page_wait",
    "ayu.page_idle",
    "ayu.page_send",
    "ayu.page_sleep",
];
const PAGE_WAIT: u32 = 0;
const PAGE_IDLE: u32 = 1;
const PAGE_SEND: u32 = 2;
const PAGE_SLEEP: u32 = 3;
/// The globals of the running task that a page exports beside `ayu_task`,
/// for `ayu.js` to give their first values while the task waits.
const PAGE_DEADLINE_EXPORT: &str = "ayu_task_deadline";
const PAGE_LOG_EXPORT: &str = "ayu_task_log";
const TASK_WAIT: u32 = 0;
const SCHOOL_END: u32 = 1;
const SCHOOL_PRUNE: u32 = 2;
const ADOPT: u32 = 3;
const TASK_SETTLE: u32 = 4;
const CANCELLED: u32 = 5;
const CANCEL: u32 = 6;
const TASK_JOIN: u32 = 7;
const FAIL: u32 = 8;
const ALLOC_SLOW: u32 = 9;
const FREE_SLOW: u32 = 10;
/// Gives back what the running task's cache kept because it was busy (see
/// [`give_back`]): called before the task waits on the network or a clock.
/// Memory then goes with the tasks that run, not with those that wait: in
/// `bench/server`, 64 connections each held up to 64 KB of each size it
/// used between requests (91 MB at most, 37 MB with this).
const GIVE_BACK: u32 = 11;
/// Opens a region in a module with threads, and ends one (see
/// [`CACHE_REGION`]).
const REGION_BEGIN: u32 = 12;
const REGION_END: u32 = 13;
/// The global that holds the running thread's task, in modules with
/// threads: after the trace switch, if there is one. Exported as `ayu_task`
/// for the host, whose `sleep` ends early in a cancelled task.
fn task_global(trace: bool) -> u32 {
    TRACE_ON + u32::from(trace)
}
/// The global after it, an i64: the deadline of the tasks the thread spawns
/// now (0 for none), which a `school(deadline_ms: ...)` sets for its block.
fn deadline_global(trace: bool) -> u32 {
    task_global(trace) + 1
}
/// Locals that codegen adds to every function in a threaded module, after the
/// type checker's: the function's school, then scratch values.
const SCRATCH_I32: u32 = 2;
const CHAN_LOCK: u32 = 0;
const CHAN_SLOTS: u32 = 4;
/// The 64-bit word that senders and receivers sleep on. It holds the flags
/// below and a count of changes (sends, receives and `close`), so any change
/// wakes them and none is missed between checking and sleeping.
const CHAN_STATE: u32 = 8;
/// A byte: 1 for an unbuffered channel.
const CHAN_UNBUFFERED: u32 = 8;
/// A byte: 1 once `close` was called.
const CHAN_CLOSED: u32 = 9;
const CHAN_CHANGES: u32 = 12;
const CHAN_HEAD: u32 = 16;
const CHAN_TAIL: u32 = 24;
/// How many threads sleep on the state word, and how many senders sleep
/// until their value is taken: a change wakes them only if there are any.
/// A thread counts itself before it looks at what it waits for, and whoever
/// changes that reads the count after the change, so one of the two sees
/// the other (the waiter's wait returns at once if the word has changed).
const CHAN_SLEEPERS: u32 = 32;
const CHAN_HANDOFFS: u32 = 36;
const CHAN_BUF: u32 = 40;

/// How long a wait sleeps between checks, in nanoseconds, on a host that
/// cannot wake every thread ([`Waits`]). Waking is by `notify`; the timeout
/// lets the host stop a waiting thread, and a task see a cancellation that
/// did not wake it: of a task above it, by a deadline or by the shutdown.
const JOIN_WAIT_NS: i64 = 10_000_000;
/// The module and name of the import that wakes every thread of the run
/// ([`Waits`]). greent provides it, and its count of woken threads is never
/// negative; a host that cannot gives -1.
pub const WAKE_MODULE: &str = "greent";
pub const WAKE_ALL: &str = "wake_all";

/// Global 1 holds the id of the failed site (0 while nothing has failed).
const FAIL_SITE: u32 = 1;
/// Globals 2 and 3 hold the values reported with a failure (both sides of
/// `assert_eq`), as i64. Exported as `ayu_fail_left` / `ayu_fail_right`.
const FAIL_VALUES: [u32; 2] = [2, 3];
/// Global 4, exported as `ayu_trace`: trace points call the host only while it
/// is non-zero. The host sets it.
const TRACE_ON: u32 = 4;
/// The global a module exports when its code reads the debug switch
/// (`TExprKind::DebugOutput`): 0, release, until the host sets it to 1 for a
/// debug run (SPEC §12.12). Only the hash seed's global comes after it.
pub const DEBUG_EXPORT: &str = "ayu_debug";

/// The global the host sets to the mutation site `ayu test --mutate` runs
/// (`-1`: none), in a module with sites (`TExprKind::Mutant`).
pub const MUTANT_ACTIVE_EXPORT: &str = "ayu_mutant_active";

/// The globals of reached mutation sites, `ayu_mutant_reached_0` on: bit
/// `k % 64` of the `k / 64`th says that site `k` ran.
pub const MUTANT_REACHED_EXPORT: &str = "ayu_mutant_reached_";
/// The global a module exports when its code reads the run's hash seed
/// (`hash_seed()`, `TExprKind::HashSeed`, which only the prelude calls):
/// an i64 that the host sets to the same value in every instance of a run,
/// before any of the module's code runs (SPEC §4, "The hash seed"). It is
/// the last global. No import and no capability: a function that reads it
/// stays pure.
pub const HASH_SEED_EXPORT: &str = "ayu_hash_seed";
/// The log level outside every call of a function that says `Log`: above
/// every level, so nothing is written (SPEC §6.1).
const LOG_NONE: i32 = 4;
/// The hash seed of an instance the host has not set: any value works, as
/// nothing the program computes depends on it, and it is not 0, so that a
/// hash that multiplies by it does not lose its input.
pub const DEFAULT_HASH_SEED: i64 = 0x2545_f491_4f6c_dd1d;
/// The module's function types, each written once: functions of the same
/// signature share one.
#[derive(Default)]
struct FuncTypes {
    section: TypeSection,
    index: HashMap<(Vec<ValType>, Vec<ValType>), u32>,
}

impl FuncTypes {
    /// The index of the type taking `params` and giving `results`.
    fn func(&mut self, params: Vec<ValType>, results: Vec<ValType>) -> u32 {
        let next = self.section.len();
        *self
            .index
            .entry((params, results))
            .or_insert_with_key(|(p, r)| {
                self.section
                    .ty()
                    .function(p.iter().copied(), r.iter().copied());
                next
            })
    }
}

/// The import module of the trace points. It is not a capability: trace points
/// only observe (SPEC §12.7).
pub const TRACE_MODULE: &str = "ayu:trace";

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Put a trace point at the entry and exit of every function.
    pub trace: bool,
    /// With `trace`: expand small functions in place and compile functions
    /// again for the closures they are called with, as a module without
    /// trace points does. A function expanded in place then has no span of
    /// its own (SPEC §12.7). For a module that is deployed (`ayu build`),
    /// whose tracing is most often off; a run made to trace keeps a span
    /// for every function.
    ///
    /// Such a module is also written as one without trace points is in
    /// everything else (loops without their checks, memory used again, a
    /// count without a branch), and the span of a function is made by a
    /// function of its own ([`traced_function`]), so that tracing turned
    /// off costs a function one read of a global where it begins. Not with
    /// `why`, whose hooks are those of the functions as they are written.
    pub expand: bool,
    /// Route every point where threads synchronize through `ayu:sched`
    /// imports, so the host's deterministic scheduler decides who runs
    /// (SPEC §8.5). Used by `ayu test`.
    pub sched: bool,
    /// For a web page: its tasks run one at a time in one instance, and
    /// change places where one waits ([`page_wait_function`]). The page's
    /// `ayu.js` runs them, through the `ayu:sched` imports.
    pub page: bool,
    /// Report channel creation and every channel lock to `ayu:replay`
    /// imports, so a run with threads can be recorded and replayed
    /// (`crate::replay`). Used by `ayu run --record`.
    pub record: bool,
    /// Report every binding, return, branch and call of the program's own
    /// functions to `ayu:why` imports, and describe them in the `ayu:why`
    /// section (see [`crate::why`]). Only `ayu why` builds this, to replay a
    /// recording on it.
    pub why: bool,
    /// Smaller code where it costs little time: a reference is added by a
    /// call to `ayu.dup`, not written out where it is. For pages, which are
    /// downloaded before they run and whose engine inlines a call so small.
    pub compact: bool,
    /// Every object is asked for by a call of `ayu.alloc`, and every
    /// reference added by one of `ayu.dup`, for `ayu run --counts`, which
    /// counts those calls ([`crate::counts`]).
    pub counted: bool,
    /// Count the elements copied because an array to change was shared, in
    /// the exported global `ayu_copied`. For pages built to count what a
    /// message costs (`ayu build --target web --debug`).
    pub count_copies: bool,
    /// For a host without the case runner (the playground): each of a
    /// test's cases is a plain test (`test:test / case`), whose `run case`
    /// calls the case. A case that fails then fails its test there and
    /// then, so what follows `run case` does not run.
    pub plain_cases: bool,
    /// Mark which line each instruction is from (see [`crate::lines`]), for
    /// a run that is sampled.
    pub lines: bool,
}

/// The global a module built with [`Options::count_copies`] exports: how
/// many elements were copied because an array to change was shared.
pub const COPIED_EXPORT: &str = "ayu_copied";

impl Default for Options {
    fn default() -> Self {
        Options {
            trace: true,
            expand: false,
            sched: false,
            page: false,
            record: false,
            why: false,
            compact: false,
            counted: false,
            count_copies: false,
            plain_cases: false,
            lines: false,
        }
    }
}

/// The `ayu:why` imports (see [`crate::why`]).
#[derive(Clone, Copy)]
struct WhyImports {
    enter: u32,
    val: u32,
    mark: u32,
    chan: u32,
    exit: u32,
}

/// The instrumentation of the function being emitted, in a module built
/// for `ayu why`.
#[derive(Clone, Copy)]
struct WhyCtx<'a> {
    sites: &'a crate::why::Gen<'a>,
    imports: WhyImports,
    /// The function's index in the program.
    func: usize,
    /// Three scratch locals: an i32, an i64 and an f64.
    scratch: u32,
    /// Whether a `return` ends the function's call (not in the body of a
    /// function with `ensures`, which its outer function ends).
    exit: bool,
}

/// Whether `ayu why` instruments a function: the program's own (and its
/// dependencies'), not one of the prelude or a standard package (`std/...`),
/// an `extern` one, a test, or one a `derives` clause wrote (every span of
/// which is the trait's name in the clause).
fn why_instrumented(f: &TFunc) -> bool {
    let derived = f.body.span == f.span;
    !f.prelude && !f.name.starts_with("std/") && f.import.is_none() && f.test.is_none() && !derived
}

/// The import module of a `bench` block's `measure` (SPEC §12.11): `start`
/// returns how many times to run what is measured, and `stop` takes what
/// those runs allocated (objects, then bytes) and a word made of their values.
pub const BENCH_MODULE: &str = "ayu:bench";
/// The import module of `assert_scales` (SPEC §12.2): the prelude's
/// `extern` functions that count the instructions a call runs.
pub const SCALE_MODULE: &str = "ayu:scale";
/// The import module of the inputs of a `for` test (SPEC §12.2): the
/// prelude's `extern` functions that give the choices they are made of.
pub const GEN_MODULE: &str = "ayu:gen";
/// Bench blocks are exported as `bench:<name>` when compiling for `ayu bench`.
pub const BENCH_PREFIX: &str = "bench:";

/// What a module with a `bench` block has for its `measure`.
#[derive(Clone, Copy)]
struct BenchGen {
    /// The `ayu:bench` imports.
    start: u32,
    stop: u32,
    /// The first of three i64 globals: the objects and the bytes this thread
    /// has allocated, which `ayu.alloc` counts, and the word that every
    /// measured value is mixed into, so that none is computed for nothing.
    /// A task adds its counts to [`BENCH_COUNTS`] when it ends.
    globals: u32,
}

impl BenchGen {
    /// At the start of `ayu.alloc`, with the size rounded up: counts the
    /// object.
    fn count(self, s: &mut InstructionSink<'_>, size: u32) {
        s.global_get(self.globals)
            .i64_const(1)
            .i64_add()
            .global_set(self.globals);
        s.global_get(self.globals + 1)
            .local_get(size)
            .i64_extend_i32_u()
            .i64_add()
            .global_set(self.globals + 1);
    }
}

/// The module of the record and replay hooks.
pub const REPLAY_MODULE: &str = "ayu:replay";

/// The kinds of cancellation check that `ayu:replay.cancelled` is told
/// (see `crate::replay::Replay::cancelled`): one whose count is the
/// program's own, and the checks inside a wait whose turns no event records.
pub const CANCEL_CHECK: i32 = 0;
pub const CANCEL_WAIT: i32 = 1;

/// The `ayu:replay` imports: `chan`, `lock` and `locked`, each taking a
/// channel's address, when it is made, before taking its lock and once it
/// holds it; and `cancelled(live, kind) -> bool`, through which every check
/// of whether the task is cancelled passes, so that a recording keeps what
/// it found and a replay gives that (see `crate::replay::Replay::cancelled`).
#[derive(Clone, Copy)]
struct ReplayImports {
    chan: u32,
    lock: u32,
    locked: u32,
    cancelled: u32,
}

/// In a path (see [`Ctx::value`]), what the field is in: the cell of a value
/// held in a word, or the word itself, which holds an Int or a Float.
const STEP_CELL: u32 = 1 << 31;
const STEP_INT: u32 = 1 << 30;
const STEP_FLOAT: u32 = 1 << 29;
/// The object whose address is the low half of a word.
const STEP_HELD: u32 = 1 << 28;
const STEPS: u32 = STEP_CELL | STEP_INT | STEP_FLOAT | STEP_HELD;

/// Whether the word on the stack is the address of a cell (and not 0, what
/// a variable that holds nothing is), as an i32.
fn is_cell(s: &mut InstructionSink<'_>) {
    s.i64_const(1)
        .i64_sub()
        .i64_const(WORD_FLOAT - 1)
        .i64_lt_u();
}

/// Loads the counted value of type `ty` at `offset` of the address on the stack.
fn load_held(s: &mut InstructionSink<'_>, types: &Types, ty: Ty, offset: u32) {
    if types.is_word(ty) {
        s.i64_load(mem(offset, 3));
    } else {
        s.i32_load(mem(offset, 2));
    }
}

/// Sets local `next` to the object of the value of type `ty` at `offset` of
/// the address on the stack, or to 0 for a number held in a word. `scratch` is
/// an i64, which only a word uses.
fn next_held(
    s: &mut InstructionSink<'_>,
    types: &Types,
    ty: Ty,
    offset: u32,
    next: u32,
    scratch: u32,
) {
    load_held(s, types, ty, offset);
    if types.is_word(ty) {
        s.local_tee(scratch).i32_wrap_i64().i32_const(0);
        s.local_get(scratch);
        is_cell(s);
        s.select();
    }
    s.local_set(next);
}

fn val_type(types: &Types, ty: Ty) -> Option<ValType> {
    match types.kind(ty) {
        TyKind::Int => Some(ValType::I64),
        TyKind::Float => Some(ValType::F64),
        TyKind::Float32 => Some(ValType::F32),
        TyKind::Char => Some(ValType::I32),
        TyKind::Adt(..) if types.is_word(ty) => Some(ValType::I64),
        TyKind::Bool | TyKind::Str | TyKind::Adt(..) | TyKind::Fn(..) => Some(ValType::I32),
        TyKind::Unit | TyKind::Never => None,
        TyKind::Param(_) | TyKind::Var(_) => panic!("codegen reached an uninstantiated type"),
        TyKind::Eff(_) => panic!("a capability set is not a value's type"),
    }
}

fn block_type(types: &Types, ty: Ty) -> BlockType {
    match val_type(types, ty) {
        Some(v) => BlockType::Result(v),
        None => BlockType::Empty,
    }
}

/// Why a struct was made in new memory where the compiler had planned to
/// use the memory of a variable's old value (see [`shells_in`]), for
/// `ayu run --counts`. (The memory a `match` leaves to the allocations of
/// an arm is not counted: an empty token there may only mean that another
/// of them took it.)
#[derive(Clone, Copy)]
pub(crate) enum Missed {
    /// The variable was empty: what it held had been given away. (Where
    /// something else still held the old value, the mark is
    /// [`missed_shared`]'s.)
    Empty = 2,
}

/// The variable `e` reads a field of, when it is moved there (`move e`, or
/// `(move e).a`).
fn moved_root(e: &TExpr) -> Option<u32> {
    match &e.kind {
        TExprKind::Move(x) => Some(*x),
        TExprKind::Load {
            obj, take: false, ..
        } => moved_root(obj),
        _ => None,
    }
}

/// The variable that `e`, a field of one or of what is in it (`s.a.b`), is
/// read from, moved there or not, and the offset of the variable's field.
fn field_read(e: &TExpr) -> Option<(u32, u32)> {
    let TExprKind::Load { obj, offset, .. } = &e.kind else {
        return None;
    };
    match &obj.kind {
        TExprKind::Local(x) | TExprKind::Move(x) => Some((*x, *offset)),
        _ => field_read(obj),
    }
}

/// Whether `e` names the variable `x`.
fn names(e: &TExpr, x: u32) -> bool {
    let mut found = matches!(&e.kind,
        TExprKind::Local(y) | TExprKind::Move(y) | TExprKind::SetLocal(y, _) if *y == x);
    for_each_child_ref(e, &mut |c| found = found || names(c, x));
    found
}

/// Marks where memory was not used again, in a module that counts: `nop`,
/// a 64-bit constant (which a line's mark never is) and `drop`, which
/// [`crate::counts`] makes a call to the host.
fn missed(s: &mut InstructionSink<'_>, why: Missed) {
    s.nop().i64_const(why as i64).drop();
}

/// The same for [`Missed::Shared`], with the old value, which is in the
/// local `old`: `nop`, the local and `drop`. [`crate::counts`] tells the
/// host the object, which knows the line that last added a reference to
/// it.
fn missed_shared(s: &mut InstructionSink<'_>, old: u32) {
    s.nop().local_get(old).drop();
}

pub(crate) fn mem(offset: u32, align: u32) -> MemArg {
    MemArg {
        offset: offset as u64,
        align,
        target: MemArgTarget::Memory(0),
        ordering: None,
    }
}

pub fn generate(program: &TProgram, options: Options) -> Vec<u8> {
    let ranges = std::env::var_os("AYU_NO_RANGE").is_none_or(|v| v != "1");
    match crate::dead_arms::removed(program) {
        Some(pruned) => emit(&pruned, options, ranges),
        None => emit(program, options, ranges),
    }
}

/// Like [`generate`], with every overflow and division check the range
/// analysis would leave out (as `AYU_NO_RANGE=1` does): for the tests that
/// compare the two.
pub fn generate_without_ranges(program: &TProgram, options: Options) -> Vec<u8> {
    match crate::dead_arms::removed(program) {
        Some(pruned) => emit(&pruned, options, false),
        None => emit(program, options, false),
    }
}

/// A function to compile: once as it is, and once for each closure it is
/// compiled for.
struct Job {
    /// Its index in the program.
    i: usize,
    /// Its parameters that are a closure, and which.
    called: Vec<(u32, usize)>,
    /// The index of its type.
    ty: u32,
    /// Its trace site, or 0.
    fn_site: u32,
    /// The index of the body of a function with `ensures`, or of the function
    /// itself where it is compiled for a closure.
    inner_index: u32,
    /// The index of the function that makes its span, if one does.
    traced: Option<u32>,
}

/// The code of a [`Job`].
struct Written {
    func: Function,
    inner: Option<Function>,
    traced: Option<Function>,
    /// The sites it uses.
    used_sites: HashSet<u32>,
}

/// What a [`Ctx`] refers to that is of one function.
#[derive(Default)]
struct Own {
    used_sites: std::cell::RefCell<HashSet<u32>>,
    labels: Labels,
    slots: HashMap<*const TExpr, u32>,
    refused: HashMap<*const TExpr, Refused>,
    lens: HashMap<*const TExpr, Vec<(u32, u32, bool)>>,
    shells: HashMap<*const TExpr, (u32, Option<u32>)>,
}

/// About how many bytes of code a function is, to say how many threads a
/// program's functions are worth.
const BYTES_A_FUNCTION: usize = 256;

fn emit(program: &TProgram, options: Options, ranges: bool) -> Vec<u8> {
    // (`ayu why`'s hooks are those of the functions as they are written.)
    let options = Options {
        expand: options.expand && options.trace && !options.why,
        ..options
    };
    if options.why && program.types.any_word() {
        // `ayu why` reads what a value is from memory, at its address.
        let mut cells = program.clone();
        cells.types.in_cells = true;
        return emit(&cells, options, ranges);
    }
    let live = reachable(program);
    let live_funcs = || {
        program
            .funcs
            .iter()
            .zip(&live)
            .filter(|(_, l)| **l)
            .map(|(f, _)| f)
    };
    // `ayu.cancelled` asks the host whether a deadline passed, in a module
    // that has deadlines.
    let mut used = BTreeSet::new();
    for f in live_funcs() {
        builtins_used(&f.body, &mut used);
    }
    if used.contains(&Builtin::ClockDeadline) {
        used.insert(Builtin::ClockPassed);
    }
    let used_builtins: Vec<Builtin> = Builtin::ALL
        .into_iter()
        .filter(|b| used.contains(b))
        .collect();

    let mut types = FuncTypes::default();
    let mut imports = ImportSection::new();
    let mut functions = FunctionSection::new();
    let mut memories = MemorySection::new();
    let mut globals = GlobalSection::new();
    let mut exports = ExportSection::new();
    let mut codes = CodeSection::new();
    let mut tags = TagSection::new();

    let tys = &program.types;
    let add_type = |types: &mut FuncTypes, params: &[Ty], ret: Ty| {
        let params: Vec<ValType> = params.iter().filter_map(|t| val_type(tys, *t)).collect();
        types.func(params, val_type(tys, ret).into_iter().collect())
    };

    for b in &used_builtins {
        let (params, ret) = b.import_sig();
        let ty = add_type(&mut types, &params, ret);
        imports.import(b.import_module(), b.name(), EntityType::Function(ty));
    }

    // Threads: one `wasi_thread_start` case per spawned function.
    let mut spawn_targets: Vec<usize> = Vec::new();
    for f in live_funcs() {
        collect_spawns(&f.body, &mut spawn_targets);
    }
    let spawns = !spawn_targets.is_empty();
    // A readiness check runs in an instance of its own, on the host's
    // thread (SPEC §12.9), so its module shares its memory.
    let threaded = live_funcs().any(|f| f.ready || uses_threads(&f.body));
    let paged = threaded && options.page;
    let thread_spawn = spawns.then(|| {
        // Bool is an i32, so this is the type (i32) -> i32.
        let ty = add_type(&mut types, &[Types::BOOL], Types::BOOL);
        imports.import("wasi", "thread-spawn", EntityType::Function(ty));
        used_builtins.len() as u32
    });
    // The deterministic scheduler wakes every thread itself (`ayu.cancel`).
    let wake_all = (spawns && !options.sched && !paged).then(|| {
        let ty = add_type(&mut types, &[], Types::BOOL);
        imports.import(WAKE_MODULE, WAKE_ALL, EntityType::Function(ty));
        used_builtins.len() as u32 + 1
    });
    let mut import_count =
        used_builtins.len() as u32 + u32::from(spawns) + u32::from(wake_all.is_some());
    let sched = (threaded && (options.sched || paged)).then(|| {
        let i32_ = Types::BOOL;
        let wait = add_type(
            &mut types,
            &[i32_, Types::INT, i32_, i32_, i32_],
            Types::UNIT,
        );
        let notify = add_type(&mut types, &[i32_, i32_], Types::UNIT);
        let yield_ = add_type(&mut types, &[], Types::UNIT);
        imports.import(SCHED_MODULE, "wait", EntityType::Function(wait));
        imports.import(SCHED_MODULE, "notify", EntityType::Function(notify));
        if !paged {
            imports.import(SCHED_MODULE, "yield", EntityType::Function(yield_));
        }
        imports.import(SCHED_MODULE, "idle", EntityType::Function(yield_));
        let first = import_count;
        import_count += if paged { 3 } else { 4 };
        SchedImports {
            wait: first,
            notify: first + 1,
            yield_: (!paged).then_some(first + 2),
            idle: import_count - 1,
        }
    });
    let replay = (threaded && options.record).then(|| {
        let hook = add_type(&mut types, &[Types::BOOL], Types::UNIT);
        for n in ["chan", "lock", "locked"] {
            imports.import(REPLAY_MODULE, n, EntityType::Function(hook));
        }
        let decide = add_type(&mut types, &[Types::BOOL, Types::BOOL], Types::BOOL);
        imports.import(REPLAY_MODULE, "cancelled", EntityType::Function(decide));
        let first = import_count;
        ReplayImports {
            chan: first,
            lock: first + 1,
            locked: first + 2,
            cancelled: first + 3,
        }
    });
    if replay.is_some() {
        import_count += 4;
    }
    // A recording build tells the recorder when a call whose value becomes
    // a `Secret` or a `PII` starts and ends, `ayu:replay.seal(1)` and
    // `seal(0)`: what is answered in between is sealed (see
    // [`crate::sealed`]). A program that makes neither imports nothing.
    let sealed_calls = if options.record {
        crate::sealed::calls(program)
    } else {
        std::collections::HashSet::new()
    };
    let seal = (!sealed_calls.is_empty()).then(|| {
        let hook = add_type(&mut types, &[Types::BOOL], Types::UNIT);
        imports.import(REPLAY_MODULE, "seal", EntityType::Function(hook));
        import_count += 1;
        (import_count - 1, &sealed_calls)
    });

    // Trace points call `ayu:trace.enter(site)` / `exit(site)`, with one site
    // per function instance.
    let mut sites = program.sites.clone();
    let trace = options.trace.then(|| {
        // Bool is an i32, so this is the type (i32) -> ().
        let ty = add_type(&mut types, &[Types::BOOL], Types::UNIT);
        imports.import(TRACE_MODULE, "enter", EntityType::Function(ty));
        imports.import(TRACE_MODULE, "exit", EntityType::Function(ty));
        (import_count, import_count + 1)
    });
    if trace.is_some() {
        import_count += 2;
    }
    let why_gen = options
        .why
        .then(|| crate::why::Gen::new(&program.types, &program.adts));
    let why_imports = options.why.then(|| {
        let site = add_type(&mut types, &[Types::BOOL], Types::UNIT);
        let val = add_type(&mut types, &[Types::BOOL, Types::INT], Types::UNIT);
        let chan = add_type(&mut types, &[Types::BOOL, Types::BOOL], Types::UNIT);
        let exit = add_type(&mut types, &[], Types::UNIT);
        for (n, ty) in [
            ("enter", site),
            ("val", val),
            ("mark", site),
            ("chan", chan),
            ("exit", exit),
        ] {
            imports.import(crate::why::MODULE, n, EntityType::Function(ty));
        }
        WhyImports {
            enter: import_count,
            val: import_count + 1,
            mark: import_count + 2,
            chan: import_count + 3,
            exit: import_count + 4,
        }
    });
    if why_imports.is_some() {
        import_count += 5;
    }
    let bench = live_funcs().any(|f| f.bench).then(|| {
        let start = add_type(&mut types, &[], Types::INT);
        let stop = add_type(&mut types, &[Types::INT; 3], Types::UNIT);
        imports.import(BENCH_MODULE, "start", EntityType::Function(start));
        imports.import(BENCH_MODULE, "stop", EntityType::Function(stop));
        BenchGen {
            start: import_count,
            stop: import_count + 1,
            // After every other global (see where they are declared).
            globals: task_global(options.trace) + if threaded { 2 } else { 0 },
        }
    });
    if bench.is_some() {
        import_count += 2;
    }
    // The debug switch, after every other global, if code reads it.
    let debug = live_funcs().any(|f| reads_debug(&f.body)).then(|| {
        task_global(options.trace)
            + if threaded { 2 } else { 0 }
            + if bench.is_some() { 3 } else { 0 }
    });
    // The hash seed, after that, if code reads it.
    let hash_seed = live_funcs().any(reads_hash_seed).then(|| {
        task_global(options.trace)
            + if threaded { 2 } else { 0 }
            + if bench.is_some() { 3 } else { 0 }
            + u32::from(debug.is_some())
    });
    // The level from which the task writes logs (SPEC §6.1), after that, if
    // code logs or says `Log`: 4 (none) until a function that says `Log`
    // is called.
    let log_global = live_funcs()
        .any(|f| f.log_level.is_some() || reads_log_level(f))
        .then(|| {
            task_global(options.trace)
                + if threaded { 2 } else { 0 }
                + if bench.is_some() { 3 } else { 0 }
                + u32::from(debug.is_some())
                + u32::from(hash_seed.is_some())
        });
    // The count of elements copied, after that, in a module that counts them.
    let copies_global = options.count_copies.then(|| {
        task_global(options.trace)
            + if threaded { 2 } else { 0 }
            + if bench.is_some() { 3 } else { 0 }
            + u32::from(debug.is_some())
            + u32::from(hash_seed.is_some())
            + u32::from(log_global.is_some())
    });
    // A test's cases (SPEC §12.2): `run case(v)` asks the host to run the
    // case, which reads `v` from a global of its Wasm type, after the others.
    let case_run =
        (!options.plain_cases && live_funcs().any(|f| runs_a_case(&f.body))).then(|| {
            let ty = add_type(&mut types, &[Types::BOOL; 3], Types::UNIT);
            imports.import(CASES_MODULE, "run_case", EntityType::Function(ty));
            import_count
        });
    if case_run.is_some() {
        import_count += 1;
    }
    // With `plain_cases`, `run case` calls the case's function itself.
    let case_bodies: HashMap<(u32, u32), u32> = program
        .funcs
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let c = f.case_of.as_ref().filter(|c| c.body)?;
            Some(((c.test, c.case), i as u32))
        })
        .collect();
    let case_cells = CaseCells::new(
        tys,
        live_funcs(),
        task_global(options.trace)
            + if threaded { 2 } else { 0 }
            + if bench.is_some() { 3 } else { 0 }
            + u32::from(debug.is_some())
            + u32::from(hash_seed.is_some())
            + u32::from(log_global.is_some())
            + u32::from(copies_global.is_some()),
    );
    // `ayu test --mutate` (`?mutant(k)`): the active site, then one global
    // of reached bits per 64 sites, after every other global.
    let mutant_sites = live_funcs()
        .flat_map(|f| {
            let mut ks = Vec::new();
            mutant_sites(&f.body, &mut ks);
            ks
        })
        .max()
        .map(|k| k + 1);
    let mutants = mutant_sites.map(|_| {
        let active = task_global(options.trace)
            + if threaded { 2 } else { 0 }
            + if bench.is_some() { 3 } else { 0 }
            + u32::from(debug.is_some())
            + u32::from(hash_seed.is_some())
            + u32::from(log_global.is_some())
            + u32::from(copies_global.is_some())
            + case_cells.0.len() as u32;
        (active, active + 1)
    });
    // A global for each site where a region opens (`src/region.rs`): how
    // many more times to run without one, after the last made little.
    let region_sites = program
        .funcs
        .iter()
        .flat_map(|f| {
            let mut ks = Vec::new();
            region_sites(&f.body, &mut ks);
            ks
        })
        .max()
        .map_or(0, |k| k + 1);
    let region_globals = task_global(options.trace)
        + if threaded { 2 } else { 0 }
        + if bench.is_some() { 3 } else { 0 }
        + u32::from(debug.is_some())
        + u32::from(hash_seed.is_some())
        + u32::from(log_global.is_some())
        + u32::from(copies_global.is_some())
        + case_cells.0.len() as u32
        + mutant_sites.map_or(0, |n| 1 + n.div_ceil(64));
    // `extern` functions (§10.1): one import each, called from the
    // function in place of a body.
    let mut extern_imports: HashMap<usize, u32> = HashMap::new();
    for (i, f) in program.funcs.iter().enumerate() {
        if let (Some((module, name)), true) = (&f.import, live[i]) {
            let ty = add_type(&mut types, &f.params, f.ret);
            imports.import(module, name, EntityType::Function(ty));
            extern_imports.insert(i, import_count);
            import_count += 1;
        }
    }
    let alloc_index = import_count + program.funcs.len() as u32;
    let helper_count = match (threaded, paged) {
        (false, _) => 0,
        (true, false) => HELPERS.len() as u32,
        (true, true) => (HELPERS.len() + PAGE_HELPERS.len()) as u32,
    };
    // In a page a wait goes through a function that puts back what the task
    // had in the globals.
    let page_helper = |h: u32| alloc_index + 1 + HELPERS.len() as u32 + h;
    let page_waits = sched.filter(|_| paged);
    let sched = sched.map(|sc| match paged {
        true => SchedImports {
            wait: page_helper(PAGE_WAIT),
            idle: page_helper(PAGE_IDLE),
            ..sc
        },
        false => sc,
    });
    let arith: HashMap<(SiteKind, u32, usize, usize), u32> = program
        .sites
        .iter()
        .enumerate()
        .filter(|(_, site)| {
            matches!(
                site.kind,
                SiteKind::Divide | SiteKind::Overflow | SiteKind::Shift
            )
        })
        .map(|(i, site)| {
            (
                (site.kind, site.span.file, site.span.line, site.span.col),
                i as u32 + 1,
            )
        })
        .collect();
    // The arithmetic sites of code that is compiled: the others (those of
    // the prelude's functions the program does not call) take no room.
    // Operations that the range analysis proves cannot fail have no check,
    // so their sites are idle too.
    let ranges = if ranges {
        crate::phase("ranges", || {
            Ranges::analyze(&program.types, &program.funcs, &live, &|e: &TExpr| {
                arith.contains_key(&(SiteKind::Overflow, e.span.file, e.span.line, e.span.col))
            })
        })
    } else {
        Ranges::default()
    };
    let mut idle = HashSet::new();
    for (i, site) in program.sites.iter().enumerate() {
        if matches!(
            site.kind,
            SiteKind::Divide | SiteKind::Overflow | SiteKind::Shift
        ) {
            idle.insert(i as u32 + 1);
        }
    }
    for f in live_funcs() {
        for e in std::iter::once(&f.body).chain(f.requires.iter().chain(&f.ensures).map(|(_, c)| c))
        {
            arith_sites(e, &arith, &ranges, &mut |site| {
                idle.remove(&site);
            });
        }
    }
    // The time zones the program can read (`tz_data()`), if any.
    let zones = crate::tzdata::selected(program, &live).map(|w| crate::tzdata::subset(&w));
    let strings = Strings::collect(program, &live, &idle, zones.as_deref());
    let mut used_sites = HashSet::new();
    let str_base = alloc_index + 1 + helper_count;
    let str_count = if strings.used {
        STR_HELPERS.len() as u32
    } else {
        0
    };
    // Reference counting (SPEC §9). With threads, counts change atomically.
    let rc_base = str_base + str_count;
    let rc = Some(RcPlan::new(program, &live, rc_base, threaded, options.why))
        .filter(|r| !r.order.is_empty());
    let rc_count = rc.as_ref().map_or(0, |r| r.function_count());
    // Functions that return a `Result` or an `Option` without its cell.
    // Not those something else calls: the host (exports, tests), a thread's
    // start, a closure's caller, the check of an `ensures`. `ayu why` reads
    // each value a function returns, so there every function returns a cell.
    let unboxed: Vec<bool> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(i, f)| {
            rc.is_some()
                && !options.why
                && live[i]
                && !f.closure
                && !f.export
                && !f.ready
                && f.import.is_none()
                && f.test.is_none()
                // A `result` that only the prelude's trusted `ensures` read
                // (`array_get`'s) is not compiled, so it does not keep the cell.
                && f.ensures.is_empty()
                && !spawn_targets.contains(&i)
                && !(threaded && has_school(tys, &f.body))
                && unboxed_variants(tys, &program.adts, program.provenance, f.ret).is_some()
        })
        .collect();
    let first_inner = rc_base + rc_count;
    // Closures: their bodies are the last functions, and table slot `i` holds
    // closure body `i`. A call through a closure value uses `call_indirect`
    // with the type (closure, params...) -> ret.
    let first_closure = program
        .funcs
        .iter()
        .position(|f| f.closure)
        .unwrap_or(program.funcs.len());
    let mut closure_types: HashMap<Ty, u32> = HashMap::new();
    for f in &program.funcs {
        collect_closure_calls(&f.body, &mut |fty| {
            closure_types.entry(fty).or_insert_with(|| {
                let TyKind::Fn(ps, r, _) = tys.kind(fty) else {
                    unreachable!("closure calls have function types")
                };
                let mut params = vec![fty];
                params.extend(ps);
                add_type(&mut types, &params, *r)
            });
        });
    }
    let borrowed_params: Vec<Vec<bool>> = program
        .funcs
        .iter()
        .map(|f| f.borrowed.iter().take(f.params.len()).copied().collect())
        .collect();
    // With trace points every call is a span, so none is left out, unless
    // the module is built to expand them (`Options::expand`): a function
    // expanded in place then has no span of its own. Nor is a function
    // that says `Log`, whose call sets the log level.
    let inline: Vec<bool> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(i, f)| {
            (!options.trace || options.expand)
                && (f.log_level.is_none() || log_global.is_none())
                && inlinable(f, i, unboxed[i])
        })
        .collect();
    // The types of the blocks that hold such a body where it returns
    // without a cell: no parameters, and the tag and one or two fields.
    let mut ub_blocks = [0; 3];
    // What a channel's `send` and `recv` give goes without a cell too.
    let chan_ub = threaded && rc.is_some() && !options.why;
    if chan_ub || unboxed.iter().any(|u| *u) {
        for (slots, ty) in ub_blocks.iter_mut().enumerate() {
            let mut results = vec![ValType::I32];
            results.resize(1 + slots, ValType::I64);
            *ty = types.func(Vec::new(), results);
        }
    }
    // Which code each function is (`owners::unit`), when the program has a
    // dependency's: a call is expanded in place only within one, so that the
    // host tells whose code made a `Net` or `Fs` call by its frames.
    let units: Option<Vec<Option<&str>>> = program
        .funcs
        .iter()
        .any(|f| crate::owners::unit(f).is_some_and(|u| !u.is_empty()))
        .then(|| program.funcs.iter().map(crate::owners::unit).collect());
    let all_owners: Vec<Vec<bool>> = program
        .funcs
        .iter()
        .map(|f| owners(&program.types, f))
        .collect();
    // With trace points or `ayu why`, each function is compiled once: its
    // sites are its own. (Where a module with trace points expands, a copy
    // is a span of its function's name, and a closure's body written in
    // it has none.)
    let known = if (options.trace && !options.expand) || options.why {
        Known::default()
    } else {
        Known::find(program, &live, &unboxed, &inline, |g| {
            extern_imports.contains_key(&g)
        })
    };
    // The bodies of functions with `ensures` come before those compiled for
    // a closure.
    let first_known = first_inner
        + program
            .funcs
            .iter()
            .enumerate()
            .filter(|(i, f)| {
                live[*i] && !extern_imports.contains_key(i) && !unboxed[*i] && !f.ensures.is_empty()
            })
            .count() as u32;
    let known = Known {
        first: first_known,
        ..known
    };
    let marks = options.lines.then(crate::lines::Marks::default);
    // What the code of every function has in common. What is a function's own
    // (`$own`) cannot be shared between threads. (A name in a macro is what it
    // is here, not where the macro is used: `$owners` is worked out below.)
    macro_rules! base {
        ($own:expr, $marks:expr, $owners:expr) => {
            Ctx {
                region_globals,
                marks: $marks,
                funcs: &program.funcs,
                inline_slots: &$own.slots,
                refused: &$own.refused,
                inline_base: None,
                labels: &$own.labels,
                first_closure,
                known: &known,
                closures: None,
                called: &[],
                closure_types: &closure_types,
                rc: rc.as_ref(),
                owners: &[],
                reuse: None,
                reuse_locals: &[],
                borrowed: &[],
                borrowed_params: &borrowed_params,
                locals: &[],
                rc_scratch: 0,
                dup_scratch: None,
                counted: options.counted,
                word: 0,
                arith: &arith,
                ranges: &ranges,
                proved_bounds: &program.proved_bounds,
                threaded,
                school: None,
                scratch: 0,
                ret: Types::UNIT,
                sched,
                paged,
                replay,
                seal,
                bench,
                debug,
                hash_seed,
                mutants,
                case_run: match case_run {
                    Some(i) => CaseRun::Host(i),
                    None => CaseRun::Direct(&case_bodies),
                },
                case_cells: &case_cells,
                log_global,
                log_scope: None,
                types: &program.types,
                import_count,
                alloc_index,
                used_builtins: &used_builtins,
                params: &[],
                trace,
                fn_site: 0,
                traced: None,
                every_span: options.trace && !options.expand,
                thread_spawn,
                wake_all,
                spawn_targets: &spawn_targets,
                strings: &strings,
                used_sites: &$own.used_sites,
                str_base,
                why: None,
                unboxed: &unboxed,
                ub_blocks,
                all_owners: $owners,
                chan_ub,
                ub_at: std::ptr::null(),
                inline_ret: None,
                len_loops: &$own.lens,
                shells: &$own.shells,
                kept: None,
                stays: 0,
                lens: [(0, 0); LENS_MAX],
                lens_n: 0,
                owned: [0; OWNED_MAX],
                owned_n: 0,
                inside: [std::ptr::null(); INSIDE_MAX],
                inside_n: 0,
                reserved: u32::MAX,
                arms: None,
                ret_unboxed: false,
                ub: 0,
                adts: &program.adts,
                provenance: program.provenance,
                cons: None,
            }
        };
    }
    // A variable that a `match` takes a call's value apart from without the
    // cell holds no object, nor does that `match`'s own: neither is dropped
    // where the function returns (see [`Ctx::holding`]).
    let own = &Own::default();
    let all_owners: Vec<Vec<bool>> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(g, f)| {
            Ctx {
                params: &f.params,
                locals: &f.locals,
                owners: &all_owners[g],
                borrowed: &f.borrowed,
                ..base!(own, None, &all_owners)
            }
            .holding(f)
        })
        .collect();
    // Bodies of functions with `ensures` clauses, emitted after `alloc`:
    // (type, code, name).
    let mut inner_bodies: Vec<(u32, Function, String)> = Vec::new();
    // The functions that make the spans of a module built to deploy
    // ([`Ctx::trace_point`]), emitted after those: (type, code, name).
    let first_traced = known.first + known.order.len() as u32;
    let mut traced_bodies: Vec<(u32, Function, String)> = Vec::new();

    // Every function, then those compiled again for a closure.
    let each_once: Vec<(usize, Vec<(u32, usize)>)> = (0..program.funcs.len())
        .map(|i| (i, Vec::new()))
        .chain(known.order.iter().map(|(g, cs)| {
            let called = known.param[*g]
                .iter()
                .zip(cs)
                .filter_map(|(k, c)| Some((*k, (*c)?)))
                .collect();
            (*g, called)
        }))
        .collect();
    // First what depends on the functions before: each one's type, and where it
    // and what comes with it are in the module.
    let mut jobs = Vec::new();
    let (mut inner_count, mut traced_count) = (0, 0);
    for (i, called) in each_once {
        let f = &program.funcs[i];
        let ty = if unboxed[i] {
            // The tag, then each field as an i64.
            let variants = unboxed_variants(tys, &program.adts, program.provenance, f.ret);
            let slots = variants.iter().flatten().map(Vec::len).max().unwrap_or(0);
            let params: Vec<ValType> = f.params.iter().filter_map(|t| val_type(tys, *t)).collect();
            let mut results = vec![ValType::I32];
            results.resize(1 + slots, ValType::I64);
            types.func(params, results)
        } else {
            add_type(&mut types, &f.params, f.ret)
        };
        // (Compiled again for closures, a function has at least one.)
        if called.is_empty() {
            functions.function(ty);
        }
        if f.export {
            exports.export(&f.name, ExportKind::Func, import_count + i as u32);
        }
        if f.ready {
            exports.export(READY_EXPORT, ExportKind::Func, import_count + i as u32);
        }
        if let Some(c) = f.case_of.as_ref().filter(|_| !options.plain_cases) {
            let kind = if c.body { "body" } else { "case" };
            exports.export(
                &format!("{kind}:{}:{}", c.test, c.case),
                ExportKind::Func,
                import_count + i as u32,
            );
        } else if let Some(test) = f
            .test
            .as_ref()
            .filter(|_| f.case_of.as_ref().is_none_or(|c| !c.body))
        {
            let prefix = if f.bench { BENCH_PREFIX } else { TEST_PREFIX };
            exports.export(
                &format!("{prefix}{test}"),
                ExportKind::Func,
                import_count + i as u32,
            );
        }
        let mut job = Job {
            i,
            called,
            ty,
            fn_site: 0,
            inner_index: first_inner + inner_count,
            traced: None,
        };
        if live[i] {
            // (The body of a function with `ensures`, or the function itself
            // where it is compiled for a closure.)
            let inner = !f.ensures.is_empty() && !unboxed[i] && !extern_imports.contains_key(&i);
            inner_count += u32::from(inner || !job.called.is_empty());
            if trace.is_some() {
                sites.push(Site {
                    kind: SiteKind::Function,
                    func: f.name.clone(),
                    text: f.name.clone(),
                    span: f.span,
                });
                job.fn_site = sites.len() as u32;
            }
            // In a module built to deploy, the span is made by a function of
            // its own, which calls this one.
            if job.fn_site != 0 && options.expand {
                job.traced = Some(first_traced + traced_count);
                traced_count += 1;
            }
        }
        jobs.push(job);
    }
    let direct = rc.as_ref().and_then(|plan| {
        if options.why
            // (Where each function's span is made in the function itself,
            // returning before it would leave `parse` without one.)
            || (options.trace && !options.expand)
            || options.lines
            || options.counted
            || bench.is_some()
            || options.compact
        {
            return None;
        }
        let tree = JsonTree::plan(
            program,
            &live,
            plan,
            &strings,
            import_count,
            // (After `wasi_thread_start`, where the program has tasks.)
            first_traced + traced_count + u32::from(spawns),
        )?;
        (unboxed[tree.parse] && !inline[tree.parse]).then_some(tree)
    });
    // Then the code of each, which depends on no other's.
    let write = |job: &Job,
                 marks: Option<&crate::lines::Marks>,
                 why_gen: Option<&crate::why::Gen>| {
        let &Job {
            i,
            ref called,
            fn_site,
            inner_index,
            traced,
            ..
        } = job;
        let f = &program.funcs[i];
        let own = Own::default();
        // A function nothing calls keeps its index, with a body that is
        // never run, and brings in nothing it would use.
        if !live[i] {
            let mut func = Function::new([]);
            func.instructions().unreachable().end();
            return Written {
                func,
                inner: None,
                traced: None,
                used_sites: HashSet::new(),
            };
        }
        // The type checker only creates locals for value-carrying types.
        let mut locals: Vec<(u32, ValType)> = f
            .locals
            .iter()
            // Locals of type () (e.g. a pattern binding of a `T = ()` field) get an unused slot.
            .map(|t| (1, val_type(tys, *t).unwrap_or(ValType::I32)))
            .collect();
        let wasm_params = f
            .params
            .iter()
            .filter(|t| val_type(tys, **t).is_some())
            .count();
        let scratch = (wasm_params + locals.len()) as u32;
        if threaded {
            // The school list, an i32 scratch value, then an i64 one.
            locals.push((1 + SCRATCH_I32 - 1, ValType::I32));
            locals.push((1, ValType::I64));
            // A scratch object pointer for reference counting.
            locals.push((1, ValType::I32));
        } else {
            // A scratch object pointer for reference counting.
            locals.push((1, ValType::I32));
        }
        // Another scratch i32, after `rc_scratch`, for `conn.read()`.
        locals.push((1, ValType::I32));
        // Three scratch i64s after it, for the operands and the result of
        // Int arithmetic that is checked.
        locals.push((3, ValType::I64));
        // A value without its cell: its tag and a cell, and two fields
        // (`UB_SLOTS`), then the address of a struct returned as its fields.
        let ub = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
        locals.push((2, ValType::I32));
        locals.push((UB_SLOTS as u32, ValType::I64));
        locals.push((1, ValType::I32));
        // The arguments of each call that is expanded in place.
        let next = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
        let mut inline_slots = HashMap::new();
        let mut refused = HashMap::new();
        let first_slot = next;
        let mut expanded = Expanded {
            program,
            tys,
            inline: &inline,
            units: units.as_deref(),
            within: vec![i],
            first: first_slot,
            next,
            locals: &mut locals,
            slots: &mut inline_slots,
            refused: &mut refused,
            unboxed: &unboxed,
        };
        expanded.find(&f.body);
        for (_, e) in f.requires.iter().chain(&f.ensures) {
            expanded.find(e);
        }
        // Compiled for a closure whose body is small: its calls here are
        // the body, in place.
        for &(k, c) in called {
            if closure_inlinable(&program.funcs[c], Some(&inline)) {
                expanded.closure_calls(&f.body, k, c);
            }
        }
        let next = expanded.next;
        // A call refused in one place it is found and expanded in another
        // is expanded in all.
        refused.retain(|call, _| !inline_slots.contains_key(call));
        // The scratch locals of the `ayu why` hooks: an i32, an i64, an f64.
        let why = match (why_gen, why_imports) {
            (Some(sites), Some(imports)) if why_instrumented(f) => {
                locals.extend([(1, ValType::I32), (1, ValType::I64), (1, ValType::F64)]);
                Some(WhyCtx {
                    sites,
                    imports,
                    func: i,
                    scratch: next,
                    exit: true,
                })
            }
            _ => None,
        };
        // The lengths of arrays that loops only push to.
        let mut len_loops = HashMap::new();
        if why.is_none() {
            let first = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
            let mut count = 0;
            len_loops_in(&f.body, &mut Vec::new(), &mut len_loops, &mut || {
                count += 1;
                first + count - 1
            });
            if count > 0 {
                locals.push((count, ValType::I32));
            }
        }
        // The object a reference is added to, where that is written out.
        let dup_scratch = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
        locals.push((1, ValType::I32));
        // A value held in a word: its cell, its tag, then the word.
        let word = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
        if rc.as_ref().is_some_and(|rc| rc.types.any_word()) {
            locals.push((2, ValType::I32));
            locals.push((1, ValType::I64));
        }
        // A function that says `Log`: where its caller's log level waits.
        let log_scope = log_global.and(f.log_level).map(|level| {
            let saved = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
            locals.push((1, ValType::I32));
            (saved, level)
        });
        let owners = &all_owners[i];
        let wrapper = traced.map(|index| {
            let params = wasm_params as u32;
            let me = if called.is_empty() {
                import_count + i as u32
            } else {
                inner_index
            };
            let trace = trace.expect("a site without trace points");
            (index, params, traced_function(trace, fn_site, params, me))
        });
        let traced = wrapper.as_ref().map(|(index, params, _)| (*index, *params));
        let reuse_locals = reuse_locals(&f.body);
        let shells = if rc.is_some() && (trace.is_none() || options.expand) {
            let found = shells_in(
                &f.body,
                owners,
                &|x: u32| match f.params.get(x as usize) {
                    Some(t) => *t,
                    None => f.locals[x as usize - f.params.len()],
                },
                tys,
                &f.borrowed,
                f.params.len(),
            );
            // A struct built of fields of the variable whose memory it
            // takes has its fields worked out first, into locals of its own.
            let mut shells = HashMap::new();
            for (at, x, early) in found {
                let first = early.map(|fields| {
                    let first = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
                    for vt in fields {
                        locals.push((1, vt));
                    }
                    first
                });
                shells.insert(at, (x, first));
            }
            shells
        } else {
            HashMap::new()
        };
        let labels = Labels::default();
        let called_at: Vec<(u32, u32, usize)> = called
            .iter()
            .map(|&(k, c)| (k, import_count + c as u32, c))
            .collect();
        let ctx = Ctx {
            labels: &labels,
            params: &f.params,
            locals: &f.locals,
            owners,
            reuse_locals: &reuse_locals,
            borrowed: &f.borrowed,
            dup_scratch: (!options.compact && !options.counted).then_some(dup_scratch),
            counted: options.counted,
            word,
            rc_scratch: if threaded {
                scratch + SCRATCH_I32 + 1
            } else {
                scratch
            },
            fn_site,
            traced,
            school: (threaded && has_school(tys, &f.body)).then_some(scratch),
            scratch,
            ret: f.ret,
            inline_slots: &inline_slots,
            refused: &refused,
            len_loops: &len_loops,
            shells: &shells,
            kept: None,
            stays: 0,
            why,
            ub,
            ret_unboxed: unboxed[i],
            closures: known.closures.get(i),
            called: &called_at,
            log_scope,
            ..base!(&own, marks, &all_owners)
        };
        // `map` over Floats with a closure of Float arithmetic: two
        // elements an instruction (see [`float_map`]), with locals of its
        // own after the function's.
        let vector = match called[..] {
            [(_, c)] if (trace.is_none() || options.expand) && ctx.why.is_none() => {
                float_map(tys, f, &program.funcs[c]).map(|body| (&program.funcs[c], body))
            }
            _ => None,
        };
        let vector_first = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
        if let Some((closure, (_, t))) = vector {
            locals.push((3, ValType::I32));
            let scalar = val_type(tys, t).expect("a float");
            locals.push((1 + closure.locals.len() as u32, scalar));
            locals.push((1, ValType::V128));
        }
        let lent = tail_cons::lent(f);
        // (Where nothing is freed, a cell has no field to leave open.)
        let whole = unboxed[i] || ctx.rc.is_none();
        let cons = (ctx.why.is_none() && ctx.school.is_none() && vector.is_none())
            .then(|| tail_cons::goes_round(tys, f, i, &lent, &called_at, whole))
            .flatten()
            .map(|builds| {
                let first = wasm_params as u32 + locals.iter().map(|(n, _)| n).sum::<u32>();
                if builds {
                    locals.push((tail_cons::CONS_LOCALS, ValType::I32));
                }
                tail_cons::ConsLoop::new(i, &lent, builds, first)
            });
        let tree = direct
            .filter(|d| i == d.parse && called.is_empty())
            .map(|d| {
                let at = wasm_params as u32 + locals.iter().map(|(n, _)| *n).sum::<u32>();
                locals.extend([(2, ValType::I32), (2, ValType::I64)]);
                (d, [at, at + 1, at + 2, at + 3])
            });
        let mut func = Function::new(locals.clone());
        let mut inner_body = None;
        {
            let mut sink = func.instructions();
            if let Some(marks) = marks {
                marks.function(&mut sink, f.prelude, f.span);
            }
            if let Some((d, temps)) = tree {
                d.enter(
                    &mut sink,
                    &ctx,
                    temps,
                    !f.borrowed.first().copied().unwrap_or(false),
                );
            }
            ctx.trace_point(&mut sink, true);
            ctx.log_enter(&mut sink);
            ctx.why_enter(&mut sink, f);
            for (site, cond) in &f.requires {
                ctx.check(&mut sink, *site, cond);
            }
            if let Some(&import) = extern_imports.get(&i) {
                // Scalars only: no references to count.
                for (p, ty) in f.params.iter().enumerate() {
                    if val_type(tys, *ty).is_some() {
                        sink.local_get(ctx.local(p as u32));
                    }
                }
                sink.call(import);
                if !f.ensures.is_empty() {
                    let result = ctx.local(f.result_local.expect("ensures without a result local"));
                    let has_value = val_type(tys, f.ret).is_some();
                    if has_value {
                        sink.local_set(result);
                    }
                    for (site, cond) in &f.ensures {
                        ctx.check(&mut sink, *site, cond);
                    }
                    if has_value {
                        sink.local_get(result);
                    }
                }
            } else if let Some(at) = cons {
                ctx.cons_function(&mut sink, at, &f.body);
            } else if unboxed[i] {
                // Every way through it ends in a `return`.
                ctx.tail(&mut sink, &f.body);
            } else if let (Some((closure, body)), true) = (vector, f.ensures.is_empty()) {
                ctx.float_map(&mut sink, closure, body, vector_first);
            } else if f.ensures.is_empty() {
                ctx.expr(&mut sink, &f.body);
                ctx.why_return(&mut sink, &f.body, f.ret);
                ctx.end_function_school(&mut sink);
            } else {
                for (p, ty) in f.params.iter().enumerate() {
                    if val_type(tys, *ty).is_some() {
                        sink.local_get(ctx.local(p as u32));
                        // The inner body owns its parameters, and so does this
                        // function, unless both borrow them.
                        if ctx.owners[p] {
                            ctx.dup(&mut sink, *ty);
                        }
                    }
                }
                sink.call(inner_index);
                let result = ctx.local(f.result_local.expect("ensures without a result local"));
                let has_value = val_type(tys, f.ret).is_some();
                if has_value {
                    sink.local_set(result);
                }
                for (site, cond) in &f.ensures {
                    ctx.check(&mut sink, *site, cond);
                }
                if has_value {
                    sink.local_get(result);
                    ctx.dup(&mut sink, f.ret);
                }
                let mut inner = Function::new(locals);
                {
                    let mut s = inner.instructions();
                    if let Some(marks) = marks {
                        marks.function(&mut s, f.prelude, f.span);
                    }
                    // The outer function traces the call; returns in the body must not.
                    let ctx = Ctx {
                        fn_site: 0,
                        traced: None,
                        log_scope: None,
                        why: ctx.why.map(|w| WhyCtx { exit: false, ..w }),
                        ..ctx
                    };
                    if let Some((closure, body)) = vector {
                        ctx.float_map(&mut s, closure, body, vector_first);
                    } else {
                        ctx.expr(&mut s, &f.body);
                        ctx.why_return(&mut s, &f.body, f.ret);
                        ctx.end_function_school(&mut s);
                    }
                    ctx.drop_owners(&mut s);
                    s.end();
                }
                inner_body = Some(inner);
            }
            if !unboxed[i] && cons.is_none() {
                ctx.drop_owners(&mut sink);
                ctx.log_leave(&mut sink);
                ctx.trace_point(&mut sink, false);
                ctx.why_exit(&mut sink);
            }
            sink.end();
        }
        Written {
            func,
            inner: inner_body,
            traced: wrapper.map(|(_, _, func)| func),
            used_sites: own.used_sites.into_inner(),
        }
    };

    // `ayu why` and the marks of lines number what they see as they go.
    let written: Vec<Written> = if marks.is_some() || why_gen.is_some() {
        jobs.iter()
            .map(|job| write(job, marks.as_ref(), why_gen.as_ref()))
            .collect()
    } else {
        let size = live.iter().filter(|l| **l).count() * BYTES_A_FUNCTION;
        crate::threads::each(&jobs, size, |job| write(job, None, None))
    };
    for (job, done) in jobs.iter().zip(written) {
        let f = &program.funcs[job.i];
        used_sites.extend(done.used_sites);
        if let Some(index) = job.traced {
            debug_assert_eq!(index, first_traced + traced_bodies.len() as u32);
            let func = done.traced.expect("the function that makes its span");
            traced_bodies.push((job.ty, func, format!("{}.traced", f.name)));
        }
        let mut inner = |func, name| {
            inner_bodies.push((job.ty, func, name));
        };
        if let Some(body) = done.inner {
            inner(body, format!("{}.body", f.name));
        }
        if job.called.is_empty() {
            codes.function(&done.func);
        } else {
            inner(done.func, f.name.clone());
        }
    }
    assert_eq!(inner_bodies.len() as u32, inner_count, "each at its index");
    // fn alloc(size: i32) -> i32
    let alloc_ty = types.func(vec![ValType::I32], vec![ValType::I32]);
    functions.function(alloc_ty);
    codes.function(&if threaded {
        alloc_fast_function(alloc_index + 1 + ALLOC_SLOW, bench)
    } else {
        alloc_function(bench)
    });
    if threaded {
        let tys = [
            add_type(&mut types, &[Types::BOOL], Types::UNIT),
            add_type(&mut types, &[Types::BOOL, Types::BOOL], Types::UNIT),
            add_type(&mut types, &[Types::BOOL], Types::BOOL),
            add_type(&mut types, &[Types::BOOL, Types::BOOL], Types::BOOL),
            add_type(&mut types, &[Types::BOOL], Types::BOOL),
            add_type(&mut types, &[], Types::BOOL),
            add_type(&mut types, &[Types::BOOL], Types::UNIT),
            add_type(&mut types, &[Types::BOOL], Types::BOOL),
            add_type(&mut types, &[Types::BOOL], Types::UNIT),
            add_type(&mut types, &[Types::BOOL], Types::BOOL),
            add_type(&mut types, &[Types::BOOL], Types::UNIT),
            add_type(&mut types, &[], Types::UNIT),
            add_type(&mut types, &[], Types::BOOL),
            add_type(&mut types, &[Types::BOOL], Types::BOOL),
        ];
        // Schools hold a reference to each task in their list.
        let task_drop = rc.as_ref().and_then(|r| r.task_drop_index());
        let me = task_global(trace.is_some());
        let cancelled = alloc_index + 1 + CANCELLED;
        let passed = used_builtins
            .iter()
            .position(|b| *b == Builtin::ClockPassed)
            .map(|i| i as u32);
        let decide = replay.map(|r| r.cancelled);
        let waits = Waits {
            wake_all,
            me,
            deadlines: used_builtins.contains(&Builtin::ClockDeadline),
        };
        let fail = alloc_index + 1 + FAIL;
        let bodies = [
            task_wait_function(sched, waits, fail),
            school_end_function(alloc_index + 1 + TASK_WAIT, task_drop),
            school_prune_function(alloc_index + 1 + TASK_WAIT, task_drop),
            adopt_function(),
            task_settle_function(sched, waits, me, cancelled, decide),
            cancelled_function(me, passed),
            cancel_function(sched, waits),
            task_join_function(sched, waits, me, cancelled, decide, fail),
            fail_function(alloc_index + 1 + REGION_END),
            shared_alloc_function(alloc_index, strings.heap_start, None),
            match &rc {
                Some(rc) => shared_free_function(alloc_index, rc.free_index()),
                // Nothing is freed: a body that is never called.
                None => {
                    let mut f = Function::new([]);
                    f.instructions().unreachable().end();
                    f
                }
            },
            give_back_function(),
            region_begin_function(alloc_index),
            match &rc {
                Some(rc) => region_end_function(
                    rc.free_index(),
                    std::env::var_os("AYU_REGION_POISON").is_some(),
                ),
                None => {
                    let mut f = Function::new([]);
                    f.instructions().unreachable().end();
                    f
                }
            },
        ];
        for (ty, body) in tys.into_iter().zip(bodies.iter()) {
            functions.function(ty);
            codes.function(body);
        }
        if let Some(sc) = page_waits {
            let trace = trace.is_some();
            let import = |b: Builtin| used_builtins.iter().position(|u| *u == b);
            let import = |b: Builtin| import(b).map(|i| i as u32);
            for (params, ret, to) in [
                (
                    vec![
                        ValType::I32,
                        ValType::I64,
                        ValType::I32,
                        ValType::I32,
                        ValType::I32,
                    ],
                    None,
                    Some(sc.wait),
                ),
                (vec![], None, Some(sc.idle)),
                (
                    vec![ValType::I32],
                    Some(ValType::I64),
                    import(Builtin::HttpSend),
                ),
                (vec![ValType::I64], None, import(Builtin::ClockSleep)),
            ] {
                functions.function(types.func(params.clone(), ret.into_iter().collect()));
                codes.function(&page_wait_function(&params, ret, to, trace, log_global));
            }
        }
        let ty = add_type(&mut types, &[], Types::UNIT);
        tags.tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: ty,
        });
    }
    if strings.used {
        let tys = [
            add_type(&mut types, &[Types::BOOL, Types::BOOL], Types::BOOL),
            add_type(&mut types, &[Types::BOOL, Types::BOOL], Types::BOOL),
            add_type(&mut types, &[Types::INT], Types::BOOL),
            // find, slice, starts_with, ends_with, trim, is_int, parse_int
            add_type(
                &mut types,
                &[Types::STRING, Types::STRING, Types::INT],
                Types::INT,
            ),
            add_type(
                &mut types,
                &[Types::STRING, Types::INT, Types::INT],
                Types::STRING,
            ),
            add_type(&mut types, &[Types::STRING, Types::STRING], Types::BOOL),
            add_type(&mut types, &[Types::STRING, Types::STRING], Types::BOOL),
            add_type(&mut types, &[Types::STRING], Types::STRING),
            add_type(&mut types, &[Types::STRING], Types::BOOL),
            add_type(&mut types, &[Types::STRING], Types::INT),
            // byte, char_to_str, compare
            add_type(&mut types, &[Types::STRING, Types::INT], Types::INT),
            add_type(&mut types, &[Types::CHAR], Types::STRING),
            add_type(&mut types, &[Types::STRING, Types::STRING], Types::INT),
            add_type(&mut types, &[Types::STRING, Types::STRING], Types::INT),
            // append_int, case, split (an array is a pointer, as a string)
            add_type(&mut types, &[Types::STRING, Types::INT], Types::STRING),
            add_type(&mut types, &[Types::STRING, Types::INT], Types::STRING),
            add_type(&mut types, &[Types::STRING, Types::INT], Types::STRING),
            // append_short: the string, the literal, its bytes, their count
            add_type(
                &mut types,
                &[Types::STRING, Types::STRING, Types::INT, Types::BOOL],
                Types::STRING,
            ),
            // find_borrowed (str_room and int_len follow it)
            add_type(
                &mut types,
                &[Types::STRING, Types::STRING, Types::INT],
                Types::INT,
            ),
            // str_room (a byte count, as an i32), int_len
            add_type(&mut types, &[Types::BOOL], Types::STRING),
            add_type(&mut types, &[Types::INT], Types::BOOL),
        ];
        let drop_str = rc.as_ref().map(|r| r.drop_index(Types::STRING));
        let wipes = rc.as_ref().is_some_and(|r| r.wipes());
        let slice = str_base + str_op_index(StrOp::Slice);
        let bodies = [
            str_concat_function(alloc_index, drop_str, threaded, wipes),
            str_eq_function(),
            int_to_str_function(alloc_index),
            str_find_function(drop_str),
            str_slice_function(alloc_index, drop_str),
            str_affix_function(false, drop_str),
            str_affix_function(true, drop_str),
            str_trim_function(slice),
            str_parse_function(false, drop_str),
            str_parse_function(true, drop_str),
            str_byte_function(drop_str),
            char_to_str_function(alloc_index),
            str_compare_function(drop_str),
            str_compare_function(None),
            str_append_int_function(alloc_index, drop_str, rc.is_some(), threaded, wipes),
            str_case_function(alloc_index, drop_str),
            str_split_function(alloc_index, drop_str),
            str_append_short_function(str_base + STR_CONCAT, rc.is_some(), threaded, wipes),
            str_find_function(None),
            str_room_function(alloc_index),
            int_len_function(),
        ];
        for (ty, body) in tys.into_iter().zip(bodies.iter()) {
            functions.function(ty);
            codes.function(body);
        }
    }
    if let Some(rc) = &rc {
        let ptr = add_type(&mut types, &[Types::BOOL], Types::UNIT);
        let dup = add_type(&mut types, &[Types::BOOL], Types::BOOL);
        functions.function(ptr);
        codes.function(&if threaded {
            free_fast_function(alloc_index + 1 + FREE_SLOW, rc.wipes())
        } else {
            free_function(rc.wipes())
        });
        functions.function(dup);
        codes.function(&dup_function(threaded));
        // One copy of the type table for all drop functions: they may intern
        // field types. (A copy per function made codegen quadratic.)
        let mut rc_types = rc.types.clone();
        let held = |types: &mut FuncTypes, ty: Ty| match rc.types.is_word(ty) {
            true => add_type(types, &[Types::INT], Types::UNIT),
            false => ptr,
        };
        for ty in &rc.order {
            functions.function(held(&mut types, *ty));
            codes.function(&rc.drop_function(program, &mut rc_types, *ty, ptr));
        }
        if rc.tasks {
            functions.function(ptr);
            codes.function(&rc.task_drop_function(program, &spawn_targets));
        }
        for c in first_closure..program.funcs.len() {
            functions.function(ptr);
            codes.function(&rc.env_drop_function(program, c));
        }
        if rc.arrays {
            functions.function(add_type(
                &mut types,
                &[Types::INT, Types::BOOL],
                Types::BOOL,
            ));
            codes.function(&array_alloc_function(
                alloc_index,
                !threaded && bench.is_none() && !options.counted,
            ));
            let own = add_type(
                &mut types,
                &[Types::BOOL, Types::BOOL, Types::BOOL, Types::BOOL],
                Types::BOOL,
            );
            functions.function(own);
            codes.function(&array_own_function(rc, threaded, copies_global, bench));
            functions.function(add_type(
                &mut types,
                &[
                    Types::BOOL,
                    Types::INT,
                    Types::INT,
                    Types::INT,
                    Types::INT,
                    Types::INT,
                ],
                Types::INT,
            ));
            codes.function(&bytes_scan_function(false));
            functions.function(add_type(&mut types, &[Types::BOOL, Types::INT], Types::INT));
            codes.function(&bytes_skip_space_function());
            functions.function(add_type(
                &mut types,
                &[Types::BOOL, Types::INT, Types::INT],
                Types::BOOL,
            ));
            codes.function(&bytes_utf8_function());
            functions.function(add_type(
                &mut types,
                &[Types::BOOL, Types::INT, Types::INT],
                Types::INT,
            ));
            codes.function(&bytes_scan_function(true));
            functions.function(add_type(
                &mut types,
                &[Types::BOOL, Types::BOOL, Types::BOOL],
                Types::INT,
            ));
            codes.function(&bytes_json_places_function());
            functions.function(add_type(
                &mut types,
                &[Types::BOOL, Types::BOOL, Types::INT, Types::BOOL],
                Types::INT,
            ));
            codes.function(&bytes_json_tape_function());
            functions.function(add_type(
                &mut types,
                &[Types::BOOL, Types::INT, Types::INT, Types::BOOL],
                Types::INT,
            ));
            codes.function(&bytes_json_unescape_function());
            functions.function(add_type(
                &mut types,
                &[Types::BOOL, Types::INT, Types::INT, Types::INT],
                Types::INT,
            ));
            codes.function(&bytes_mask_function());
        }
        for ty in &rc.marks {
            functions.function(held(&mut types, *ty));
            codes.function(&rc.mark_function(program, &mut rc_types, *ty));
        }
    }
    debug_assert_eq!(first_traced, first_inner + inner_bodies.len() as u32);
    for (ty, body, _) in inner_bodies.iter().chain(&traced_bodies) {
        functions.function(*ty);
        codes.function(body);
    }
    if spawns {
        let index = first_inner + (inner_bodies.len() + traced_bodies.len()) as u32;
        let ty = add_type(&mut types, &[Types::BOOL, Types::BOOL], Types::UNIT);
        functions.function(ty);
        // `ayu why`: the task's arguments, for the parameters of the
        // function it runs.
        let why_start = why_gen.as_ref().zip(why_imports).map(|(why, imports)| {
            let site = why.site(crate::why::Site {
                kind: crate::why::Kind::Start,
                func: String::new(),
                file: 0,
                line: 0,
                col: 0,
                name: String::new(),
                reads: Vec::new(),
                shape: 0,
                a: 0,
                b: 0,
                text: String::new(),
            });
            (site, imports.chan)
        });
        codes.function(
            &base!(own, marks.as_ref(), &all_owners).thread_start(&program.funcs, why_start),
        );
        exports.export("wasi_thread_start", ExportKind::Func, index);
    }

    if let Some(tree) = direct {
        let ctx = base!(own, None, &all_owners);
        functions.function(add_type(
            &mut types,
            &[Types::BOOL, Types::BOOL, Types::INT, Types::BOOL],
            Types::INT,
        ));
        codes.function(&json_second_pass(Some((tree, &ctx))));
        functions.function(add_type(&mut types, &[Types::BOOL; 4], Types::UNIT));
        codes.function(&tree.discard(ctx.rc.unwrap()));
    }
    // The name section: debuggers, profilers (perf maps, browser devtools) and
    // Wasm backtraces show these names instead of function indices.
    let names = std::cell::RefCell::new(NameMap::new());
    let index = std::cell::Cell::new(0);
    let name = |n: &str| {
        names.borrow_mut().append(index.get(), n);
        index.set(index.get() + 1);
    };
    let skip = || index.set(index.get() + 1);
    for b in &used_builtins {
        name(&format!("{}.{}", b.import_module(), b.name()));
    }
    if spawns {
        name("wasi.thread-spawn");
    }
    if wake_all.is_some() {
        name(&format!("{WAKE_MODULE}.{WAKE_ALL}"));
    }
    if sched.is_some() {
        for n in ["wait", "notify", "yield", "idle"] {
            // (A page does not import `yield`.)
            if n != "yield" || !paged {
                name(&format!("{SCHED_MODULE}.{n}"));
            }
        }
    }
    if replay.is_some() {
        for n in ["chan", "lock", "locked", "cancelled"] {
            name(&format!("{REPLAY_MODULE}.{n}"));
        }
    }
    if trace.is_some() {
        name(&format!("{TRACE_MODULE}.enter"));
        name(&format!("{TRACE_MODULE}.exit"));
    }
    if why_imports.is_some() {
        for n in ["enter", "val", "mark", "chan", "exit"] {
            name(&format!("{}.{n}", crate::why::MODULE));
        }
    }
    for (i, f) in program.funcs.iter().enumerate() {
        if let (Some((module, n)), true) = (&f.import, extern_imports.contains_key(&i)) {
            name(&format!("{module}.{n}"));
        }
    }
    for (f, l) in program.funcs.iter().zip(&live) {
        // A function nothing calls is not named: its body is never run.
        if *l {
            name(&f.name);
        } else {
            skip();
        }
    }
    name("ayu.alloc");
    if threaded {
        for h in HELPERS {
            name(h);
        }
        if paged {
            for h in PAGE_HELPERS {
                name(h);
            }
        }
    }
    if strings.used {
        for h in STR_HELPERS {
            name(h);
        }
    }
    if let Some(rc) = &rc {
        name("ayu.free");
        name("ayu.dup");
        for ty in &rc.order {
            name(&format!("ayu.drop[{}]", rc.type_name(program, *ty)));
        }
        if rc.tasks {
            name("ayu.drop[Task]");
        }
        for f in &program.funcs[first_closure..] {
            name(&format!("{}.drop", f.name));
        }
        if rc.arrays {
            name("ayu.array_alloc");
            name("ayu.array_own");
            name("ayu.bytes_scan");
            name("ayu.bytes_skip_space");
            name("ayu.bytes_utf8");
            name("ayu.bytes_scan_text");
            name("ayu.bytes_json_places");
            name("ayu.bytes_json_tape");
            name("ayu.bytes_json_unescape");
            name("ayu.bytes_mask");
        }
        for ty in &rc.marks {
            name(&format!("ayu.mark[{}]", rc.type_name(program, *ty)));
        }
    }
    for (_, _, n) in inner_bodies.iter().chain(&traced_bodies) {
        name(n);
    }
    if spawns {
        name("wasi_thread_start");
    }
    if direct.is_some() {
        name("ayu.json_tree");
        name("ayu.json_discard");
    }
    let mut name_section = NameSection::new();
    name_section.functions(&names.into_inner());

    // Enough pages for the static data: a program with many literals has
    // more than one page of it.
    let pages = (strings.heap_start as u64).div_ceil(1 << 16).max(1);
    if threaded && !paged {
        // The last import: the functions' indices count only functions.
        imports.import(
            "env",
            "memory",
            EntityType::Memory(MemoryType {
                minimum: pages,
                maximum: Some(MAX_SHARED_PAGES),
                memory64: false,
                shared: true,
                page_size_log2: None,
            }),
        );
    } else {
        memories.memory(MemoryType {
            minimum: pages,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
    }
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(if threaded { 0 } else { strings.heap_start }),
    );
    globals.global(
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        &ConstExpr::i32_const(0),
    );
    exports.export("memory", ExportKind::Memory, 0);
    // The host drops what the readiness check returns once it has read it.
    if let Some(drop) = live_funcs()
        .find(|f| f.ready)
        .zip(rc.as_ref())
        .and_then(|(f, rc)| rc.drops.get(&f.ret))
    {
        exports.export(READY_DROP_EXPORT, ExportKind::Func, *drop);
    }
    for _ in FAIL_VALUES {
        globals.global(
            GlobalType {
                val_type: ValType::I64,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i64_const(0),
        );
    }
    if trace.is_some() {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
        exports.export("ayu_trace", ExportKind::Global, TRACE_ON);
    }
    if threaded {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
        exports.export("ayu_task", ExportKind::Global, task_global(trace.is_some()));
        globals.global(
            GlobalType {
                val_type: ValType::I64,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i64_const(0),
        );
    }
    if bench.is_some() {
        for _ in 0..3 {
            globals.global(
                GlobalType {
                    val_type: ValType::I64,
                    mutable: true,
                    shared: false,
                },
                &ConstExpr::i64_const(0),
            );
        }
    }
    if let Some(g) = debug {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
        exports.export(DEBUG_EXPORT, ExportKind::Global, g);
    }
    if let Some(g) = hash_seed {
        globals.global(
            GlobalType {
                val_type: ValType::I64,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i64_const(DEFAULT_HASH_SEED),
        );
        exports.export(HASH_SEED_EXPORT, ExportKind::Global, g);
    }
    if log_global.is_some() {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(LOG_NONE),
        );
    }
    if paged {
        let deadline = deadline_global(trace.is_some());
        exports.export(PAGE_DEADLINE_EXPORT, ExportKind::Global, deadline);
        if let Some(g) = log_global {
            exports.export(PAGE_LOG_EXPORT, ExportKind::Global, g);
        }
    }
    if let Some(g) = copies_global {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
        exports.export(COPIED_EXPORT, ExportKind::Global, g);
    }
    for (v, _) in &case_cells.0 {
        globals.global(
            GlobalType {
                val_type: *v,
                mutable: true,
                shared: false,
            },
            &match v {
                ValType::I64 => ConstExpr::i64_const(0),
                ValType::F32 => ConstExpr::f32_const(0.0.into()),
                ValType::F64 => ConstExpr::f64_const(0.0.into()),
                _ => ConstExpr::i32_const(0),
            },
        );
    }
    if let (Some(n), Some((active, reached))) = (mutant_sites, mutants) {
        globals.global(
            GlobalType {
                val_type: ValType::I64,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i64_const(-1),
        );
        exports.export(MUTANT_ACTIVE_EXPORT, ExportKind::Global, active);
        for i in 0..n.div_ceil(64) {
            globals.global(
                GlobalType {
                    val_type: ValType::I64,
                    mutable: true,
                    shared: false,
                },
                &ConstExpr::i64_const(0),
            );
            exports.export(
                &format!("{MUTANT_REACHED_EXPORT}{i}"),
                ExportKind::Global,
                reached + i,
            );
        }
    }
    for _ in 0..region_sites {
        globals.global(
            GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i32_const(0),
        );
    }
    exports.export("ayu_fail", ExportKind::Global, FAIL_SITE);
    exports.export("ayu_fail_left", ExportKind::Global, FAIL_VALUES[0]);
    exports.export("ayu_fail_right", ExportKind::Global, FAIL_VALUES[1]);

    let mut module = Module::new();
    module.section(&types.section);
    if !imports.is_empty() {
        module.section(&imports);
    }
    module.section(&functions);
    let closures = (program.funcs.len() - first_closure) as u64;
    // Slots: the closure bodies, then (with reference counting) their environment drops.
    let slots = if rc.is_some() { 2 * closures } else { closures };
    // Dropping a function value calls through the table. A program that makes
    // no closure has no such value to drop, but may still have the drop (for
    // a type that can hold one, as `Attr` of std/html), so it gets an empty
    // table for the module to validate.
    let drops_fns = rc.as_ref().is_some_and(|rc| {
        rc.order
            .iter()
            .any(|t| matches!(rc.types.kind(*t), TyKind::Fn(..)))
    });
    if closures > 0 || drops_fns {
        let mut tables = TableSection::new();
        tables.table(TableType {
            element_type: RefType::FUNCREF,
            table64: false,
            minimum: slots,
            maximum: Some(slots),
            shared: false,
        });
        module.section(&tables);
    }
    if !threaded || paged {
        module.section(&memories);
    }
    if threaded {
        module.section(&tags);
    }
    module.section(&globals);
    module.section(&exports);
    if closures > 0 {
        let mut indices: Vec<u32> = (first_closure..program.funcs.len())
            .map(|i| import_count + i as u32)
            .collect();
        if let Some(rc) = &rc {
            indices.extend((0..closures as u32).map(|i| rc.env_drop_base() + i));
        }
        let mut elements = ElementSection::new();
        elements.active(
            Some(0),
            &ConstExpr::i32_const(0),
            Elements::Functions(indices.into()),
        );
        module.section(&elements);
    }
    module.section(&codes);
    if !strings.data.is_empty() {
        // In modules with threads every thread instantiates the module and so
        // rewrites this segment, with the same bytes; literals never change.
        let mut data = DataSection::new();
        data.active(
            0,
            &ConstExpr::i32_const(STATIC_START as i32),
            strings.data.iter().copied(),
        );
        module.section(&data);
    }
    module.section(&name_section);
    if let Some(marks) = &marks {
        module.section(&CustomSection {
            name: crate::lines::SECTION.into(),
            data: marks.section().into(),
        });
        module.section(&CustomSection {
            name: crate::lines::REMARKS.into(),
            data: marks.remarks().into(),
        });
        module.section(&CustomSection {
            name: crate::lines::WHY.into(),
            data: marks.whys().into(),
        });
    }
    // Of the program's sites, those no code written uses are idle too: the
    // sites of functions not compiled, and of checks left out.
    used_sites.extend(own.used_sites.take());
    let used = used_sites;
    for id in 1..=program.sites.len() as u32 {
        if !used.contains(&id) {
            idle.insert(id);
        }
    }
    if (1..=sites.len() as u32).any(|id| !idle.contains(&id)) {
        module.section(&CustomSection {
            name: SITES_SECTION.into(),
            data: sites_data(&sites, &idle).into_bytes().into(),
        });
    }
    let cases: String = live_funcs()
        .filter(|_| !options.plain_cases)
        .filter_map(|f| f.case_of.as_ref().filter(|c| !c.body))
        .map(|c| {
            let name = |s: &str| s.replace(['\t', '\n', '\r'], " ");
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                c.test,
                c.case,
                name(&c.test_name),
                name(&c.case_name),
                u8::from(c.takes_value),
                u8::from(c.has_for)
            )
        })
        .collect();
    if !cases.is_empty() {
        module.section(&CustomSection {
            name: CASES_SECTION.into(),
            data: cases.into_bytes().into(),
        });
    }
    if let Some(why) = &why_gen {
        module.section(&CustomSection {
            name: crate::why::SECTION.into(),
            data: why.encode().into_bytes().into(),
        });
    }
    crate::coalesce::coalesce_locals(&crate::prune::unused_functions_removed(&module.finish()))
}

/// What a failure of a site says, as the host reports it (and as
/// `task.try_join()` gives it): `kind` is the site's kind as `ayu:sites`
/// names it. An `assert_eq` is described without the values it compared.
pub fn failure_text(kind: &str, func: &str, line: usize, col: usize, text: &str) -> String {
    let at = format!("{line}:{col}");
    // A struct's invariant, which the function named for it requires.
    let bare = func.rsplit(':').next().unwrap_or(func);
    if kind == "requires"
        && let Some(ty) = bare.strip_prefix(&crate::ast::invariant_fn(""))
    {
        return format!("invariant failed at {at}: a '{ty}' was built that breaks {text}");
    }
    match kind {
        "requires" => format!(
            "precondition failed at {at}: '{func}' requires {text}; the caller passed arguments that break it"
        ),
        "ensures" => format!(
            "postcondition failed at {at}: {} ensures {text}, but its result breaks it",
            quoted(func)
        ),
        "same" => format!(
            "not the same at {at}: {} gave another result than '{text}' does for its arguments",
            quoted(func)
        ),
        "assert" => format!("assertion failed at {at} in {}", quoted(func)),
        "assert_eq" => format!(
            "assertion failed at {at} in {}: the two sides differ",
            quoted(func)
        ),
        "divide" => format!("division by zero at {at} in {}", quoted(func)),
        "overflow" => format!("integer overflow in `{text}` at {at} in {}", quoted(func)),
        "shift" => format!("shift out of range in `{text}` at {at} in {}", quoted(func)),
        "invariant" => format!(
            "loop invariant failed at {at} in {}: {text} does not hold",
            quoted(func)
        ),
        "decreases" => format!(
            "loop measure failed at {at} in {}: decreases {text}, but it went below 0 or did not decrease",
            quoted(func)
        ),
        _ => format!(
            "reached the unfinished hole {text} in {} at {at}; fill it in (`ayu check` shows what it needs)",
            quoted(func)
        ),
    }
}

/// `'name'` for functions; test names are already quoted (`test "name"`).
pub fn quoted(func: &str) -> String {
    if func.starts_with("test ") {
        func.to_string()
    } else {
        format!("'{func}'")
    }
}

pub const SITES_SECTION: &str = "ayu:sites";
/// The import module of `run case` and of the `Test` capability's helpers.
pub const CASES_MODULE: &str = "ayu:test";
/// The custom section that lists a test's cases (see `runtime::cases`).
pub const CASES_SECTION: &str = "ayu:cases";
/// Test blocks are exported as `test:<name>` when compiling for `ayu test`.
pub const TEST_PREFIX: &str = "test:";

/// A site's kind, as `ayu:sites` names it.
fn site_kind_name(kind: SiteKind) -> &'static str {
    match kind {
        SiteKind::Requires => "requires",
        SiteKind::Ensures => "ensures",
        SiteKind::Hole => "hole",
        SiteKind::Assert => "assert",
        SiteKind::AssertEq => "assert_eq",
        SiteKind::Function => "fn",
        SiteKind::Invariant => "invariant",
        SiteKind::Decreases => "decreases",
        SiteKind::Divide => "divide",
        SiteKind::Overflow => "overflow",
        SiteKind::Shift => "shift",
        SiteKind::Same => "same",
    }
}

/// The lines of `ayu:sites`. An idle site (arithmetic in code that is not
/// compiled) is an empty line, and those at the end are left out.
fn sites_data(sites: &[Site], idle: &HashSet<u32>) -> String {
    let clean = |t: &str| t.replace(['\t', '\n', '\r'], " ");
    let last = (1..=sites.len())
        .rev()
        .find(|id| !idle.contains(&(*id as u32)))
        .unwrap_or(0);
    sites[..last]
        .iter()
        .enumerate()
        .map(|(i, site)| {
            if idle.contains(&(i as u32 + 1)) {
                return "\n".to_string();
            }
            let kind = site_kind_name(site.kind);
            format!(
                "{kind}\t{}\t{}\t{}\t{}\n",
                clean(&site.func),
                site.span.line,
                site.span.col,
                clean(&site.text)
            )
        })
        .collect()
}

/// The locals of a helper function, by name: its parameters, then the locals
/// it declares, numbered in that order as Wasm numbers them.
struct Locals {
    declared: Vec<ValType>,
    next: u32,
}

impl Locals {
    /// The `N` parameters, and the locals to declare after them.
    fn params<const N: usize>() -> ([u32; N], Locals) {
        let params = std::array::from_fn(|i| i as u32);
        let locals = Locals {
            declared: Vec::new(),
            next: N as u32,
        };
        (params, locals)
    }

    fn add(&mut self, ty: ValType) -> u32 {
        self.declared.push(ty);
        self.next += 1;
        self.next - 1
    }

    fn i32(&mut self) -> u32 {
        self.add(ValType::I32)
    }

    fn i64(&mut self) -> u32 {
        self.add(ValType::I64)
    }

    /// The function, with the locals declared.
    fn function(self) -> Function {
        Function::new_with_locals_types(self.declared)
    }
}

/// Bump allocator for modules with threads: the offset lives in shared memory
/// and is advanced atomically. Racing threads may both grow memory; that only
/// wastes a page.
/// `ayu.alloc` in a module with threads: what is most often done, an
/// object popped off the task's cache, in a function of its own, which saves
/// few registers, or new memory from its chunk where nothing freed is to be
/// had; anything else is `ayu.alloc_slow` ([`shared_alloc_function`]),
/// which does it all again. (One function for both saved and restored ten
/// registers at every call: allocating took 14% of a program that reads JSON.)
fn alloc_fast_function(slow: u32, bench: Option<BenchGen>) -> Function {
    let ([size], mut l) = Locals::params();
    let cell = l.i32();
    let object = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    // size = max(8, (size + 7) & ~7)
    s.local_get(size)
        .i32_const(7)
        .i32_add()
        .i32_const(-8)
        .i32_and()
        .local_tee(size)
        .i32_const(8)
        .local_get(size)
        .i32_const(8)
        .i32_gt_u()
        .select()
        .local_set(size);
    if let Some(b) = bench {
        b.count(&mut s, size);
    }
    s.local_get(size).i32_const(SMALL_MAX).i32_le_u();
    s.if_(BlockType::Empty);
    s.global_get(CACHE).local_tee(cell);
    s.if_(BlockType::Empty);
    s.local_get(cell)
        .local_get(size)
        .i32_const(1)
        .i32_shl()
        .i32_add()
        .local_tee(cell)
        .i32_load(mem(0, 2))
        .local_tee(object);
    s.if_(BlockType::Empty);
    s.local_get(cell)
        .local_get(object)
        .i32_load(mem(0, 2))
        .i32_store(mem(0, 2));
    s.local_get(cell)
        .local_get(cell)
        .i32_load(mem(CACHE_COUNT, 2))
        .i32_const(1)
        .i32_sub()
        .i32_store(mem(CACHE_COUNT, 2));
    set_count(&mut s, object, &|s| {
        s.i32_const(1);
    });
    s.local_get(object).return_();
    s.end();
    // None on the list. In a region, which has no spare batch and takes
    // none from the shared list (see [`CACHE_REGION`]), or with no spare
    // batch and the shared list empty (read without the lock: one pushed
    // just now is there for the next), it is new memory from the thread's
    // chunk, as `ayu.alloc_slow` would find after it took the lock.
    s.block(BlockType::Empty); // left for `ayu.alloc_slow`
    s.block(BlockType::Empty); // left for the chunk
    s.global_get(CACHE).i32_load(mem(CACHE_REGION, 2)).br_if(0);
    s.local_get(cell).i32_load(mem(CACHE_SPARE, 2)).br_if(1);
    shared_list(&mut s, size);
    s.i32_load(mem(0, 2)).br_if(1);
    s.end();
    s.global_get(CACHE)
        .i32_load(mem(CACHE_CHUNK, 2))
        .local_tee(object);
    s.if_(BlockType::Empty);
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_add()
        .local_tee(object)
        .local_get(size)
        .i32_add()
        .local_tee(cell)
        .global_get(CACHE)
        .i32_load(mem(CACHE_CHUNK_END, 2))
        .i32_le_u();
    s.if_(BlockType::Empty);
    s.global_get(CACHE)
        .local_get(cell)
        .i32_store(mem(CACHE_CHUNK, 2));
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .local_get(size)
        .i32_store(mem(HDR_SIZE, 2));
    set_count(&mut s, object, &|s| {
        s.i32_const(1);
    });
    s.local_get(object).return_();
    s.end();
    s.end();
    s.end();
    s.end();
    s.end();
    s.local_get(size).call(slow);
    s.end();
    f
}

fn shared_alloc_function(alloc: u32, heap_start: i32, bench: Option<BenchGen>) -> Function {
    let ([size], mut l) = Locals::params();
    let object = l.i32();
    let end = l.i32(); // the size with the header, then the new end
    let cell = l.i32();
    let head = l.i64();
    let mut f = l.function();
    let mut s = f.instructions();
    // size = max(8, (size + 7) & ~7)
    s.local_get(size)
        .i32_const(7)
        .i32_add()
        .i32_const(-8)
        .i32_and()
        .local_tee(size)
        .i32_const(8)
        .local_get(size)
        .i32_const(8)
        .i32_gt_u()
        .select()
        .local_set(size);
    if let Some(b) = bench {
        b.count(&mut s, size);
    }
    // In a region (see [`CACHE_REGION`]), a large object, or the thread's
    // next chunk: one the region let go of, of at most twice the size, as
    // [`first_fit`] takes one; or taken as outside a region, with a word
    // more, and put on the region's list through that word.
    s.local_get(size).i32_const(SMALL_MAX).i32_gt_u();
    s.if_(BlockType::Empty);
    s.global_get(CACHE).local_tee(cell);
    s.if_(BlockType::Empty);
    s.local_get(cell)
        .i32_load(mem(CACHE_REGION, 2))
        .local_tee(end);
    s.if_(BlockType::Empty);
    // `cell` is where the link to `object` is: the list's head, then the
    // object before it.
    s.local_get(end)
        .i32_const(REGION_FREED as i32)
        .i32_add()
        .local_set(cell);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(cell)
        .i32_load(mem(0, 2))
        .local_tee(object)
        .i32_eqz()
        .br_if(1);
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_SIZE, 2))
        .local_get(size)
        .i32_sub()
        .local_get(size)
        .i32_le_u();
    s.if_(BlockType::Empty);
    s.local_get(cell)
        .local_get(object)
        .i32_load(mem(0, 2))
        .i32_store(mem(0, 2));
    set_count(&mut s, object, &|s| {
        s.i32_const(1);
    });
    s.local_get(object).return_();
    s.end();
    s.local_get(object).local_set(cell);
    s.br(0).end().end();
    s.global_get(CACHE)
        .i32_const(0)
        .i32_store(mem(CACHE_REGION, 2));
    s.local_get(size)
        .i32_const(8)
        .i32_add()
        .call(alloc + 1 + ALLOC_SLOW)
        .local_set(object);
    s.global_get(CACHE)
        .local_get(end)
        .i32_store(mem(CACHE_REGION, 2));
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_SIZE, 2))
        .i32_const(8)
        .i32_sub()
        .local_tee(cell)
        .i32_store(mem(HDR_SIZE, 2));
    s.local_get(object)
        .local_get(cell)
        .i32_add()
        .local_get(end)
        .i32_load(mem(REGION_TOOK, 2))
        .i32_store(mem(0, 2));
    s.local_get(end)
        .local_get(object)
        .i32_store(mem(REGION_TOOK, 2));
    s.local_get(object).return_();
    s.end();
    s.end();
    s.end();
    pop_shared(&mut s, alloc, size, object, cell, head);
    s.local_get(size)
        .i32_const(HEADER as i32)
        .i32_add()
        .local_set(end);
    s.i32_const(0)
        .local_get(end)
        .i32_atomic_rmw_add(mem(HEAP_CELL, 2))
        .i32_const(heap_start)
        .i32_add()
        .local_set(object);
    s.local_get(object).local_get(end).i32_add().local_set(end);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    // while end > memory.size * 64KiB
    s.local_get(end)
        .memory_size(0)
        .i32_const(16)
        .i32_shl()
        .i32_le_u()
        .br_if(1);
    s.local_get(end)
        .memory_size(0)
        .i32_const(16)
        .i32_shl()
        .i32_sub()
        .i32_const(16)
        .i32_shr_u()
        .i32_const(1)
        .i32_add()
        .memory_grow(0)
        .i32_const(-1)
        .i32_eq();
    // Growing failed: out of memory, unless another thread grew it meanwhile.
    s.if_(BlockType::Empty);
    s.local_get(end)
        .memory_size(0)
        .i32_const(16)
        .i32_shl()
        .i32_gt_u();
    s.if_(BlockType::Empty).unreachable().end();
    s.end();
    s.br(0).end().end();
    // The header.
    s.local_get(object)
        .local_get(size)
        .i32_store(mem(HDR_SIZE, 2));
    s.local_get(object).i32_const(1).i32_store(mem(HDR_RC, 2));
    s.local_get(object).i32_const(HEADER as i32).i32_add();
    s.end();
    f
}

/// The functions every module may have, by name, as `selfhost/codegen`
/// writes them: `tests/selfhost.rs` compares the two. Those of a module
/// without threads, then those of one with threads (and secrets, and an enum
/// held in one word). The numbers of the functions they call are fixed.
#[doc(hidden)]
pub fn runtime_functions() -> Vec<(&'static str, Vec<u8>)> {
    let mut all = runtime_functions_of(false);
    all.extend(runtime_functions_of(true));
    all
}

fn runtime_functions_of(threads: bool) -> Vec<(&'static str, Vec<u8>)> {
    const ALLOC: u32 = 300;
    let mut types = Types::new();
    if threads {
        // As in a module with an enum held in one word, whichever it is.
        types.words.push(crate::types::Word {
            adt: usize::MAX,
            int: 0,
            float: 1,
            held: 0,
        });
    }
    let rc = RcPlan {
        pairs: Default::default(),
        empties: Default::default(),
        types,
        order: Vec::new(),
        drops: HashMap::new(),
        base: 302,
        closures: 0,
        atomic: threads,
        tasks: false,
        captures: Vec::new(),
        arrays: true,
        marks: if threads {
            vec![Types::STRING]
        } else {
            Vec::new()
        },
    };
    let string = Some(301);
    let (concat, slice) = (305, 306);
    let strings = [
        str_concat_function(ALLOC, string, threads, threads),
        str_eq_function(),
        int_to_str_function(ALLOC),
        str_find_function(string),
        str_slice_function(ALLOC, string),
        str_affix_function(false, string),
        str_affix_function(true, string),
        str_trim_function(slice),
        str_parse_function(false, string),
        str_parse_function(true, string),
        str_byte_function(string),
        char_to_str_function(ALLOC),
        str_compare_function(string),
        str_compare_function(None),
        str_append_int_function(ALLOC, string, true, threads, threads),
        str_case_function(ALLOC, string),
        str_split_function(ALLOC, string),
        str_append_short_function(concat, true, threads, threads),
        str_find_function(None),
        str_room_function(ALLOC),
        int_len_function(),
    ];
    let free = if threads {
        free_fast_function(ALLOC + 1 + FREE_SLOW, true)
    } else {
        free_function(false)
    };
    let rest = [
        ("ayu.free", free),
        ("ayu.dup", dup_function(threads)),
        ("ayu.array_alloc", array_alloc_function(ALLOC, !threads)),
        (
            "ayu.array_own",
            array_own_function(&rc, threads, None, None),
        ),
        ("ayu.bytes_scan", bytes_scan_function(false)),
        ("ayu.bytes_skip_space", bytes_skip_space_function()),
        ("ayu.bytes_utf8", bytes_utf8_function()),
        ("ayu.bytes_scan_text", bytes_scan_function(true)),
        ("ayu.bytes_json_places", bytes_json_places_function()),
        ("ayu.bytes_json_tape", bytes_json_tape_function()),
        ("ayu.bytes_json_unescape", bytes_json_unescape_function()),
        ("ayu.bytes_mask", bytes_mask_function()),
    ];
    let alloc = if threads {
        alloc_fast_function(ALLOC + 1 + ALLOC_SLOW, None)
    } else {
        alloc_function(None)
    };
    let tasks = if threads {
        task_functions(ALLOC, rc.free_index())
    } else {
        Vec::new()
    };
    std::iter::once(("ayu.alloc", alloc))
        .chain(HELPERS.into_iter().zip(tasks))
        .chain(STR_HELPERS.into_iter().zip(strings))
        .chain(rest)
        .map(|(name, f)| (name, f.into_raw_body()))
        .collect()
}

/// The functions after `ayu.alloc` in a module with tasks, with the numbers
/// that `selfhost/codegen` gives them in that comparison.
fn task_functions(alloc: u32, free: u32) -> Vec<Function> {
    let waits = Waits {
        wake_all: Some(10),
        me: 5,
        deadlines: true,
    };
    let (drop, me) = (Some(12), waits.me);
    let [wait, cancelled, fail] = [TASK_WAIT, CANCELLED, FAIL].map(|f| alloc + 1 + f);
    vec![
        task_wait_function(None, waits, fail),
        school_end_function(wait, drop),
        school_prune_function(wait, drop),
        adopt_function(),
        task_settle_function(None, waits, me, cancelled, None),
        cancelled_function(me, Some(11)),
        cancel_function(None, waits),
        task_join_function(None, waits, me, cancelled, None, fail),
        fail_function(alloc + 1 + REGION_END),
        shared_alloc_function(alloc, 4096, None),
        shared_free_function(alloc, free),
        give_back_function(),
        region_begin_function(alloc),
        region_end_function(free, false),
    ]
}

/// What the range analysis proves of a program, as [`emit`] asks it.
pub(crate) fn ranges_of(program: &TProgram) -> Ranges {
    let checks: HashSet<(u32, usize, usize)> = program
        .sites
        .iter()
        .filter(|s| s.kind == SiteKind::Overflow)
        .map(|s| (s.span.file, s.span.line, s.span.col))
        .collect();
    let live = reachable(program);
    Ranges::analyze(&program.types, &program.funcs, &live, &|e: &TExpr| {
        checks.contains(&(e.span.file, e.span.line, e.span.col))
    })
}

/// Which functions can run: those the module's exports and tests reach
/// through calls, spawns and closures. A package's functions, and the
/// main package's private ones, are compiled only if they can run, as the
/// prelude's are only if called (the type checker checks them all); so
/// the capabilities' imports and the shared memory a module asks for are
/// those of what it can do.
pub fn reachable(program: &TProgram) -> Vec<bool> {
    let mut live = vec![false; program.funcs.len()];
    let mut work: Vec<usize> = (0..program.funcs.len())
        .filter(|&i| {
            let f = &program.funcs[i];
            f.export || f.ready || f.test.is_some() || f.case_of.is_some()
        })
        .collect();
    for &i in &work {
        live[i] = true;
    }
    fn walk(e: &TExpr, out: &mut Vec<usize>) {
        match &e.kind {
            TExprKind::Call(Callee::Func(i), _)
            | TExprKind::Spawn {
                callee: Callee::Func(i),
                ..
            } => out.push(*i),
            TExprKind::MakeClosure { func, .. } => out.push(*func),
            _ => {}
        }
        for_each_child_ref(e, &mut |c| walk(c, out));
    }
    let mut found = Vec::new();
    while let Some(i) = work.pop() {
        let f = &program.funcs[i];
        walk(&f.body, &mut found);
        for (_, c) in f.requires.iter().chain(&f.ensures) {
            walk(c, &mut found);
        }
        for j in found.drain(..) {
            if !live[j] {
                live[j] = true;
                work.push(j);
            }
        }
    }
    live
}

/// True if `e` needs the shared memory: it spawns, joins or uses a channel.
/// The bytes a region must make for the next one at its site to open: a
/// region costs some 40 ns (copying the allocator's lists twice), the
/// freeing of a dozen small objects; and its small objects take 4 KB pages.
const REGION_WORTH: i32 = 64 << 10;
/// How many times a site goes without a region after one that made less.
const REGION_WAIT: i32 = 63;

/// The sites of the regions `e` opens (see `src/region.rs`).
fn region_sites(e: &TExpr, out: &mut Vec<u32>) {
    if let TExprKind::Bench(BenchOp::RegionWorth, args) = &e.kind
        && let TExprKind::Int(k) = args[0].kind
    {
        out.push(k as u32);
    }
    for_each_child_ref(e, &mut |c| region_sites(c, out));
}

pub fn uses_threads(e: &TExpr) -> bool {
    let mut found = matches!(
        e.kind,
        TExprKind::Spawn { .. }
            | TExprKind::Join { .. }
            | TExprKind::ChanNew { .. }
            | TExprKind::Send { .. }
            | TExprKind::Recv { .. }
            | TExprKind::Select { .. }
            | TExprKind::ForChan { .. }
            | TExprKind::Close { .. }
            | TExprKind::School { .. }
    );
    for_each_child_ref(e, &mut |c| found |= uses_threads(c));
    found
}

/// The export of the program's readiness check, `@health(ready)` (SPEC
/// §12.9), and of the function that drops the `Result` it returns.
pub const READY_EXPORT: &str = "ayu_ready";
pub const READY_DROP_EXPORT: &str = "ayu_ready_drop";

/// The module of the deterministic scheduler's imports.
pub const SCHED_MODULE: &str = "ayu:sched";

/// What a thread waits for, passed to `ayu:sched.wait` for deadlock reports.
#[derive(Clone, Copy)]
enum WaitFor {
    Task = 0,
    Lock = 1,
    Recv = 2,
    Send = 3,
    Handoff = 4,
    Select = 5,
}

/// The `ayu:sched` imports: `wait(addr, expected, offset, wide, what)`,
/// `notify(addr, offset)`, `yield()`, and `idle()`, a yield at which time
/// may pass (the program's own `cancelled()`).
#[derive(Clone, Copy)]
struct SchedImports {
    wait: u32,
    notify: u32,
    /// None in a page, whose tasks change places only where one waits.
    yield_: Option<u32>,
    idle: u32,
}

/// How the module's waits end when nothing notifies them (SPEC §8.2).
///
/// On a host that can wake every thread of the run (`wake_all`, the import
/// [`WAKE_ALL`]), a wait has no timeout: `cancel` calls it after setting its
/// mark, so the tasks below the cancelled one, and one between its check and
/// its wait, look again (the host leaves a thread that does not wait yet a
/// permit, with which its next wait returns at once); the host calls it
/// after setting [`SHUTDOWN_CELL`], and stopping the run wakes them too.
/// Elsewhere a wait is in slices of [`JOIN_WAIT_NS`], and so is one of a task
/// with a deadline anywhere, which nothing wakes when it passes.
///
/// Which it is, is in [`WAIT_FOREVER`]: the first `spawn` asks, by calling
/// the import once ([`Waits::ask`]). Until then nothing can be cancelled.
#[derive(Clone, Copy)]
struct Waits {
    /// The import, in a module that spawns and is not under the
    /// deterministic scheduler (which has no timeouts).
    wake_all: Option<u32>,
    /// The global of the running task.
    me: u32,
    /// Whether the module has school deadlines.
    deadlines: bool,
}

impl Waits {
    /// Leaves whether waits have no timeout.
    fn forever(self, s: &mut InstructionSink<'_>) {
        s.i32_const(0)
            .i32_atomic_load(mem(WAIT_FOREVER, 2))
            .i32_const(1)
            .i32_eq();
    }

    /// Leaves the timeout of a wait, an i64 for `memory.atomic.wait`. One
    /// that a cancellation ends (`cancellable`) is in slices in a task with
    /// a deadline.
    fn timeout(self, s: &mut InstructionSink<'_>, cancellable: bool) {
        if self.wake_all.is_none() {
            s.i64_const(JOIN_WAIT_NS);
            return;
        }
        s.i64_const(-1).i64_const(JOIN_WAIT_NS);
        self.forever(s);
        if cancellable && self.deadlines {
            // The main thread (task 0) is never cancelled.
            s.global_get(self.me);
            s.if_(BlockType::Result(ValType::I32));
            s.global_get(self.me)
                .i64_load(mem(TASK_DEADLINE, 3))
                .i64_eqz();
            s.else_();
            s.i32_const(1);
            s.end();
            s.i32_and();
        }
        s.select();
    }

    /// At a `spawn`: asks the host, the first time.
    fn ask(self, s: &mut InstructionSink<'_>) {
        let Some(wake_all) = self.wake_all else {
            return;
        };
        s.i32_const(0)
            .i32_atomic_load(mem(WAIT_FOREVER, 2))
            .i32_eqz();
        s.if_(BlockType::Empty);
        s.i32_const(0).i32_const(1).i32_const(2);
        s.call(wake_all).i32_const(0).i32_ge_s().select();
        s.i32_atomic_store(mem(WAIT_FOREVER, 2));
        s.end();
    }
}

/// With `[addr, expected, timeout]` on the stack, waits like
/// `memory.atomic.wait32/64` at `addr + offset` and leaves an i32.
fn emit_wait(
    s: &mut InstructionSink<'_>,
    sched: Option<SchedImports>,
    offset: u32,
    wide: bool,
    what: WaitFor,
) {
    match sched {
        None if wide => {
            s.memory_atomic_wait64(mem(offset, 3));
        }
        None => {
            s.memory_atomic_wait32(mem(offset, 2));
        }
        Some(sc) => {
            s.drop(); // the timeout: the scheduler has no clock
            if !wide {
                s.i64_extend_i32_u();
            }
            s.i32_const(offset as i32)
                .i32_const(i32::from(wide))
                .i32_const(what as i32)
                .call(sc.wait)
                .i32_const(0);
        }
    }
}

/// With `[addr, count]` on the stack, wakes waiters at `addr + offset` like
/// `memory.atomic.notify` and leaves an i32.
fn emit_notify(s: &mut InstructionSink<'_>, sched: Option<SchedImports>, offset: u32) {
    match sched {
        None => {
            s.memory_atomic_notify(mem(offset, 2));
        }
        Some(sc) => {
            s.drop()
                .i32_const(offset as i32)
                .call(sc.notify)
                .i32_const(0);
        }
    }
}

/// A point where the deterministic scheduler may switch threads.
fn emit_yield(s: &mut InstructionSink<'_>, sched: Option<SchedImports>) {
    if let Some(yield_) = sched.and_then(|sc| sc.yield_) {
        s.call(yield_);
    }
}

/// A wait of a page (`import`: `ayu:sched.wait`, `http_send`, `sleep`): while
/// this task waits, others and the page's events run in the same instance.
/// `ayu.js` gives the globals of the running task (its record, the deadline
/// of the tasks it spawns, its log level) their first values as the wait
/// starts, and here the task puts back its own before it goes on. Here and
/// not in JavaScript: between a promise and the task it lets go on, another
/// task's turn may come.
fn page_wait_function(
    params: &[ValType],
    ret: Option<ValType>,
    import: Option<u32>,
    trace: bool,
    log: Option<u32>,
) -> Function {
    let n = params.len() as u32;
    let mut f = Function::new([(2, ValType::I32), (1, ValType::I64)]);
    let mut s = f.instructions();
    let Some(import) = import else {
        // The module has no such wait.
        s.unreachable().end();
        return f;
    };
    let (task, level, deadline) = (n, n + 1, n + 2);
    s.global_get(task_global(trace)).local_set(task);
    s.global_get(deadline_global(trace)).local_set(deadline);
    if let Some(g) = log {
        s.global_get(g).local_set(level);
    }
    for i in 0..n {
        s.local_get(i);
    }
    s.call(import);
    s.local_get(task).global_set(task_global(trace));
    s.local_get(deadline).global_set(deadline_global(trace));
    if let Some(g) = log {
        s.local_get(level).global_set(g);
    }
    let _ = ret; // (It is on the stack, as the import left it.)
    s.end();
    f
}

/// `ayu.fail(site)`: records `site` as the failure and throws.
///
/// The one `throw` of a module's code. A function with a `throw` of its
/// own, even one that never runs, was measured several times slower under
/// Wasmtime (`fib(35)` with its overflow check: 157 ms, and 31 ms with the
/// check calling this).
/// `ayu.fail(site)`: throws the failure. The regions the thread is in end
/// first (`region_end` is [`REGION_END`]): whatever catches it goes on with
/// the cache of a thread that is in none.
fn fail_function(region_end: u32) -> Function {
    let ([site], mut l) = Locals::params();
    let kept = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.global_get(CACHE);
    s.if_(BlockType::Empty);
    s.loop_(BlockType::Empty);
    s.global_get(CACHE)
        .i32_load(mem(CACHE_REGION, 2))
        .local_tee(kept);
    s.if_(BlockType::Empty);
    s.local_get(kept).call(region_end).drop();
    s.br(1);
    s.end();
    s.end();
    s.end();
    s.local_get(site).global_set(FAIL_SITE);
    s.throw(FAIL_TAG);
    s.end();
    f
}

/// Sets the failure globals from the failed task in local `task` and throws
/// (`fail` is `ayu.fail`).
fn rethrow(s: &mut InstructionSink<'_>, task: u32, fail: u32) {
    s.local_get(task)
        .i64_load(mem(TASK_LEFT, 3))
        .global_set(FAIL_VALUES[0]);
    s.local_get(task)
        .i64_load(mem(TASK_RIGHT, 3))
        .global_set(FAIL_VALUES[1]);
    s.local_get(task).i32_load(mem(TASK_SITE, 2)).call(fail);
    s.unreachable();
}

/// `ayu.task_wait(task)`: waits until the task has ended; a failure is thrown again.
fn task_wait_function(sched: Option<SchedImports>, waits: Waits, fail: u32) -> Function {
    let ([task], l) = Locals::params();
    let mut f = l.function();
    let mut s = f.instructions();
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .br_if(1);
    s.local_get(task).i32_const(0);
    waits.timeout(&mut s, false);
    emit_wait(&mut s, sched, TASK_STATE, false, WaitFor::Task);
    s.drop().br(0);
    s.end().end();
    // Failed, handled by `try_join` or not.
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .i32_const(2)
        .i32_ge_u();
    s.if_(BlockType::Empty);
    rethrow(&mut s, 0, fail);
    s.end();
    s.end();
    f
}

/// With nothing on the stack, leaves 1 if the running task is cancelled and
/// about to wait at the address `addr` pushes, 0 otherwise. The address is
/// stored first, so a `cancel` that comes after the check wakes it.
///
/// In a recording build, the answer passes through `decide`, the
/// `ayu:replay.cancelled` hook, with the kind of the check
/// (`CANCEL_CHECK` or `CANCEL_WAIT`).
fn emit_cancel_check(
    s: &mut InstructionSink<'_>,
    me: u32,
    cancelled: u32,
    decide: Option<(u32, i32)>,
    addr: &dyn Fn(&mut InstructionSink<'_>),
) {
    s.global_get(me);
    s.if_(BlockType::Result(ValType::I32));
    s.global_get(me);
    addr(s);
    s.i32_atomic_store(mem(TASK_WAITING, 2));
    s.call(cancelled);
    if let Some((hook, kind)) = decide {
        s.i32_const(kind).call(hook);
    }
    s.else_();
    s.i32_const(0); // the main thread is never cancelled
    s.end();
}

/// In a recording build, leaves whether the replay says that the wait about
/// to start (one of kind `CANCEL_WAIT`) is cancelled: always 0 in
/// the recorded run, whose checks inside the wait decide.
fn emit_wait_decided(s: &mut InstructionSink<'_>, me: u32, hook: u32) {
    s.global_get(me);
    s.if_(BlockType::Result(ValType::I32));
    s.i32_const(-1).i32_const(CANCEL_WAIT).call(hook);
    s.else_();
    s.i32_const(0);
    s.end();
}

/// `ayu.task_settle(task) -> 0 | 1 | 2`: waits until the task has ended,
/// without throwing its failure: 0 if it finished, 1 if it failed, 2 if the
/// running task was cancelled first. A failure is marked as handled (state
/// 3), so its school does not throw it again.
fn task_settle_function(
    sched: Option<SchedImports>,
    waits: Waits,
    me: u32,
    cancelled: u32,
    decide: Option<u32>,
) -> Function {
    let ([task], l) = Locals::params();
    let mut f = l.function();
    let mut s = f.instructions();
    if let Some(hook) = decide {
        emit_wait_decided(&mut s, me, hook);
        s.if_(BlockType::Empty);
        s.i32_const(2).return_();
        s.end();
    }
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .br_if(1);
    let wait = decide.map(|h| (h, CANCEL_WAIT));
    emit_cancel_check(&mut s, me, cancelled, wait, &|s| {
        s.local_get(task).i32_const(TASK_STATE as i32).i32_add();
    });
    s.if_(BlockType::Empty);
    s.i32_const(2).return_();
    s.end();
    s.local_get(task).i32_const(0);
    waits.timeout(&mut s, true);
    emit_wait(&mut s, sched, TASK_STATE, false, WaitFor::Task);
    s.drop().br(0);
    s.end().end();
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .i32_const(2)
        .i32_ge_u();
    s.if_(BlockType::Result(ValType::I32));
    s.local_get(task)
        .i32_const(3)
        .i32_atomic_store(mem(TASK_STATE, 2));
    s.i32_const(1);
    s.else_();
    s.i32_const(0);
    s.end();
    s.end();
    f
}

/// `ayu.task_join(task) -> cancelled`: waits until the task has ended, and
/// throws its failure again, like `ayu.task_wait`; returns 1 instead of
/// waiting if the running task is cancelled.
fn task_join_function(
    sched: Option<SchedImports>,
    waits: Waits,
    me: u32,
    cancelled: u32,
    decide: Option<u32>,
    fail: u32,
) -> Function {
    let ([task], l) = Locals::params();
    let mut f = l.function();
    let mut s = f.instructions();
    if let Some(hook) = decide {
        emit_wait_decided(&mut s, me, hook);
        s.if_(BlockType::Empty);
        s.i32_const(1).return_();
        s.end();
    }
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .br_if(1);
    let wait = decide.map(|h| (h, CANCEL_WAIT));
    emit_cancel_check(&mut s, me, cancelled, wait, &|s| {
        s.local_get(task).i32_const(TASK_STATE as i32).i32_add();
    });
    s.if_(BlockType::Empty);
    s.i32_const(1).return_();
    s.end();
    s.local_get(task).i32_const(0);
    waits.timeout(&mut s, true);
    emit_wait(&mut s, sched, TASK_STATE, false, WaitFor::Task);
    s.drop().br(0);
    s.end().end();
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .i32_const(2)
        .i32_ge_u();
    s.if_(BlockType::Empty);
    rethrow(&mut s, task, fail);
    s.end();
    s.i32_const(0);
    s.end();
    f
}

/// `ayu.cancelled() -> bool`: whether the running task, or a task above it,
/// is cancelled; or its deadline passed (with `passed`, the import that
/// says so, in a module with deadlines); or the host cancelled every task.
fn cancelled_function(me: u32, passed: Option<u32>) -> Function {
    let ([], mut l) = Locals::params();
    let task = l.i32();
    let deadline = l.i64();
    let mut f = l.function();
    let mut s = f.instructions();
    s.global_get(me).local_tee(task);
    s.i32_eqz().if_(BlockType::Empty);
    s.i32_const(0).return_(); // the main thread is never cancelled
    s.end();
    s.i32_const(0).i32_atomic_load(mem(SHUTDOWN_CELL, 2));
    s.if_(BlockType::Empty);
    s.i32_const(1).return_();
    s.end();
    if let Some(passed) = passed {
        s.local_get(task)
            .i64_load(mem(TASK_DEADLINE, 3))
            .local_tee(deadline)
            .i64_eqz()
            .i32_eqz();
        s.if_(BlockType::Empty);
        s.local_get(deadline).call(passed);
        s.if_(BlockType::Empty);
        s.i32_const(1).return_();
        s.end();
        s.end();
    }
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(task).i32_eqz().br_if(1);
    s.local_get(task).i32_atomic_load(mem(TASK_CANCEL, 2));
    s.if_(BlockType::Empty);
    s.i32_const(1).return_();
    s.end();
    s.local_get(task)
        .i32_load(mem(TASK_PARENT, 2))
        .local_set(task)
        .br(0);
    s.end().end();
    s.i32_const(0);
    s.end();
    f
}

/// `ayu.cancel(task)`: marks a task that has not ended as cancelled and
/// wakes it where it waits. Under the deterministic scheduler, and on a host
/// that can ([`Waits`]), it wakes every waiting thread instead, so the tasks
/// below it see the flag too (each wait checks again what it waits for).
fn cancel_function(sched: Option<SchedImports>, waits: Waits) -> Function {
    let ([task], mut l) = Locals::params();
    let addr = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .if_(BlockType::Empty)
        .return_()
        .end();
    s.local_get(task)
        .i32_const(1)
        .i32_atomic_store(mem(TASK_CANCEL, 2));
    if sched.is_some() {
        // Address -1: every waiting thread.
        s.i32_const(-1).i32_const(-1);
        emit_notify(&mut s, sched, 0);
        s.drop();
    } else {
        if let Some(wake_all) = waits.wake_all {
            waits.forever(&mut s);
            s.if_(BlockType::Empty);
            s.call(wake_all).drop().return_();
            s.end();
        }
        s.local_get(task)
            .i32_atomic_load(mem(TASK_WAITING, 2))
            .local_tee(addr);
        s.if_(BlockType::Empty);
        s.local_get(addr).i32_const(-1);
        emit_notify(&mut s, sched, 0);
        s.drop();
        s.end();
    }
    s.end();
    f
}

/// `ayu.school_end(list, keep)`: waits for every task in the list except
/// `keep` (the school's result), which is marked as unowned for the caller to adopt.
fn school_end_function(task_wait: u32, task_drop: Option<u32>) -> Function {
    let ([task, keep], mut l) = Locals::params();
    let next = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(task).i32_eqz().br_if(1);
    s.local_get(task)
        .i32_load(mem(TASK_NEXT, 2))
        .local_set(next);
    s.local_get(task).local_get(keep).i32_eq();
    s.if_(BlockType::Empty);
    s.local_get(task).i32_const(-1).i32_store(mem(TASK_NEXT, 2));
    s.else_();
    // A failure `try_join` handled is not thrown again.
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .i32_const(3)
        .i32_ne();
    s.if_(BlockType::Empty);
    s.local_get(task).call(task_wait);
    s.end();
    if let Some(d) = task_drop {
        s.local_get(task).call(d);
    }
    s.end();
    s.local_get(next).local_set(task).br(0);
    s.end().end();
    s.end();
    f
}

/// `ayu.school_prune(list) -> list`: unlinks the tasks that have finished, so a
/// long-running school (a server's accept loop) only keeps live tasks, and
/// throws the failure of any task that failed and that only the school holds.
///
/// Every `spawn` calls it, and it walks the list only when it has to, so a
/// school with many live tasks does not walk them all for each new one:
///
/// - when a task has failed since the last walk ([`FAILURES`] changed), or
///   the last walk left a failed task that code still held, or a task was
///   adopted since: a failure is thrown at the same `spawn` as if every
///   call walked;
/// - otherwise once in as many spawns as the last walk kept tasks (at least
///   [`PRUNE_EVERY`]), so the list is at most about twice the live tasks.
fn school_prune_function(task_wait: u32, task_drop: Option<u32>) -> Function {
    let ([task], mut l) = Locals::params();
    let head = l.i32();
    let prev = l.i32();
    let next = l.i32();
    let state = l.i32();
    let failures = l.i32();
    let kept = l.i32();
    let pending = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(task).i32_eqz();
    s.if_(BlockType::Empty).i32_const(0).return_().end();
    // Read before the walk: a task that fails during it is counted after.
    s.i32_const(0)
        .i32_atomic_load(mem(FAILURES, 2))
        .local_set(failures);
    s.local_get(task)
        .i32_load(mem(TASK_BUDGET, 2))
        .i32_const(0)
        .i32_ne()
        .local_get(task)
        .i32_load(mem(TASK_SEEN, 2))
        .local_get(failures)
        .i32_eq()
        .i32_and();
    s.if_(BlockType::Empty).local_get(task).return_().end();
    s.local_get(task).local_set(head);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(task).i32_eqz().br_if(1);
    s.local_get(task)
        .i32_load(mem(TASK_NEXT, 2))
        .local_set(next);
    s.local_get(task)
        .i32_atomic_load(mem(TASK_STATE, 2))
        .local_tee(state)
        .i32_const(2)
        .i32_eq();
    // Failed and (below) not thrown: the next spawn looks again.
    s.if_(BlockType::Empty)
        .i32_const(1)
        .local_set(pending)
        .end();
    s.local_get(state).i32_const(2).i32_eq();
    if task_drop.is_some() {
        // Only once the school holds the last reference: while code still
        // has the task, it may handle the failure with `try_join`. (The end
        // of the school throws it if nobody does.)
        s.local_get(task)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_atomic_load(mem(HDR_RC, 2))
            .i32_const(1)
            .i32_eq()
            .i32_and();
    }
    s.if_(BlockType::Empty);
    s.local_get(task).call(task_wait); // throws
    s.end();
    // Done (1), or failed and handled (3).
    s.local_get(state).i32_const(1).i32_and();
    s.if_(BlockType::Empty);
    s.local_get(prev).i32_eqz();
    s.if_(BlockType::Empty);
    s.local_get(next).local_set(head);
    s.else_();
    s.local_get(prev)
        .local_get(next)
        .i32_store(mem(TASK_NEXT, 2));
    s.end();
    if let Some(d) = task_drop {
        s.local_get(task).call(d);
    }
    s.else_();
    s.local_get(task).local_set(prev);
    s.local_get(kept).i32_const(1).i32_add().local_set(kept);
    s.end();
    s.local_get(next).local_set(task).br(0);
    s.end().end();
    s.local_get(head);
    s.if_(BlockType::Empty);
    // max(PRUNE_EVERY, kept), or 0 with a failed task left.
    s.local_get(head);
    s.local_get(pending);
    s.if_(BlockType::Result(ValType::I32));
    s.i32_const(0);
    s.else_();
    s.local_get(kept)
        .i32_const(PRUNE_EVERY)
        .local_get(kept)
        .i32_const(PRUNE_EVERY)
        .i32_gt_s()
        .select();
    s.end();
    s.i32_store(mem(TASK_BUDGET, 2));
    s.local_get(head)
        .local_get(failures)
        .i32_store(mem(TASK_SEEN, 2));
    s.end();
    s.local_get(head);
    s.end();
    f
}

/// `ayu.adopt(task, list) -> list`: links an unowned task (one returned from
/// the school that spawned it) into `list`.
fn adopt_function() -> Function {
    let ([task, list], l) = Locals::params();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(task)
        .i32_load(mem(TASK_NEXT, 2))
        .i32_const(-1)
        .i32_eq();
    s.if_(BlockType::Result(ValType::I32));
    s.local_get(task)
        .local_get(list)
        .i32_store(mem(TASK_NEXT, 2));
    // It may have failed long ago: the next spawn walks the list.
    s.local_get(task)
        .i32_const(0)
        .i32_store(mem(TASK_BUDGET, 2));
    s.local_get(task);
    s.else_();
    s.local_get(list);
    s.end();
    s.end();
    f
}

/// The distinct functions that `spawn` runs, in order of first appearance.
fn collect_spawns(e: &TExpr, out: &mut Vec<usize>) {
    if let TExprKind::Spawn {
        callee: Callee::Func(i),
        ..
    } = &e.kind
        && !out.contains(i)
    {
        out.push(*i);
    }
    for_each_child_ref(e, &mut |c| collect_spawns(c, out));
}

/// Pops a free object of the size in local `size` (already rounded) and
/// returns it from the enclosing function. Locals `object` and `cell` are
/// scratch. The object still holds what the freed one held: the code that
/// allocates writes every field it will read, or fills the object with
/// zeros first (tasks and channels, whose states and counters start at 0).
fn pop_free_list(s: &mut InstructionSink<'_>, size: u32, object: u32, cell: u32) {
    s.local_get(size).i32_const(SMALL_MAX).i32_le_u();
    s.if_(BlockType::Empty);
    {
        // Pop the size class's free list.
        s.local_get(size)
            .i32_const(1)
            .i32_shr_u()
            .i32_const(FREE_LISTS as i32)
            .i32_add()
            .local_tee(cell)
            .i32_load(mem(0, 2))
            .local_tee(object);
        s.if_(BlockType::Empty);
        s.local_get(cell)
            .local_get(object)
            .i32_load(mem(0, 2))
            .i32_store(mem(0, 2));
        set_count(s, object, &|s| {
            s.i32_const(1);
        });
        s.local_get(object).return_();
        s.end();
    }
    s.else_();
    first_fit(s, false, size, object, cell);
    s.end();
}

/// Stores what `value` pushes in the header of the object in local `object`,
/// where its count is.
fn set_count(s: &mut InstructionSink<'_>, object: u32, value: &dyn Fn(&mut InstructionSink<'_>)) {
    s.local_get(object).i32_const(HEADER as i32).i32_sub();
    value(s);
    s.i32_store(mem(HDR_RC, 2));
}

/// Pushes how many objects a batch of the size whose 16 bytes of the cache
/// are at local `cell` has: [`BATCH`] at first, more once the thread has
/// passed batches to and from the shared lists (see [`grow_batch`]).
fn batch(s: &mut InstructionSink<'_>, cell: u32) {
    s.local_get(cell).i32_load(mem(CACHE_LIMIT, 2));
    s.i32_const(BATCH);
    s.local_get(cell).i32_load(mem(CACHE_LIMIT, 2));
    s.select();
}

/// Doubles the batch of the size in local `size`, whose 16 bytes of the
/// cache are at local `cell`, up to [`BATCH_BYTES`] of objects: the thread
/// has just given the shared lists a batch, or taken one.
fn grow_batch(s: &mut InstructionSink<'_>, cell: u32, size: u32) {
    s.local_get(cell);
    batch(s, cell);
    s.i32_const(1).i32_shl();
    s.i32_const(BATCH_BYTES).local_get(size).i32_div_u();
    batch(s, cell);
    s.i32_const(1).i32_shl();
    s.i32_const(BATCH_BYTES).local_get(size).i32_div_u();
    s.i32_lt_u();
    s.select();
    s.i32_store(mem(CACHE_LIMIT, 2));
    s.global_get(CACHE)
        .i32_const(1)
        .i32_store(mem(CACHE_GROWN, 2));
}

/// Pushes the word in the header of the object in local `object`, where its
/// count is: for the first object of a batch, the next batch.
fn get_count(s: &mut InstructionSink<'_>, object: u32) {
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_RC, 2));
}

/// Takes the first object that fits the size in local `size`, being of at
/// least that and at most twice that, from the list of large objects and
/// returns it from the enclosing function. It is handed out whole, so
/// without the upper bound a small request takes a large object, and the
/// next large request needs new memory, each time a program frees one large
/// array and allocates a small one and a large one. `cell` is
/// the cell that links to `object`: the list head, or the previous object.
/// With `lock`, the list is shared between threads.
fn first_fit(s: &mut InstructionSink<'_>, lock: bool, size: u32, object: u32, cell: u32) {
    let fits = |s: &mut InstructionSink<'_>| {
        s.local_get(size).i32_sub().local_get(size).i32_le_u();
    };
    take_large(s, lock, object, cell, &fits, &|s| {
        s.local_get(object).return_();
    });
}

/// Takes the first object from the list of large objects of whose size
/// `fits` says so (it finds that on the stack and leaves whether it does),
/// with a count of 1, and does what `taken` says, which leaves the blocks it
/// is in (two of them end here). Falls through with 0 in `object` where none
/// fits. `cell` and `lock` are as in [`first_fit`].
fn take_large(
    s: &mut InstructionSink<'_>,
    lock: bool,
    object: u32,
    cell: u32,
    fits: &dyn Fn(&mut InstructionSink<'_>),
    taken: &dyn Fn(&mut InstructionSink<'_>),
) {
    if lock {
        spin_lock(s);
    }
    s.i32_const(FREE_LISTS as i32).local_set(cell);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(cell)
        .i32_load(mem(0, 2))
        .local_tee(object)
        .i32_eqz()
        .br_if(1);
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_SIZE, 2));
    fits(s);
    s.if_(BlockType::Empty);
    s.local_get(cell)
        .local_get(object)
        .i32_load(mem(0, 2))
        .i32_store(mem(0, 2));
    set_count(s, object, &|s| {
        s.i32_const(1);
    });
    if lock {
        unlock(s);
    }
    taken(s);
    s.end();
    s.local_get(object).local_set(cell);
    s.br(0).end().end();
    if lock {
        unlock(s);
    }
}

/// In [`array_own_function`], for an array held alone that must grow to
/// `new_cap` elements: takes a free large object with the room, which is left
/// in `copy` as an empty array, or 0 where there is none. To grow to
/// [`GROWS_WHOLE`] bytes or more it takes any, whole, as the array may well
/// grow into it (an array that `push` builds again and again is then copied
/// once, and not each time it doubles). To grow to less it takes one of at
/// most twice the size, as [`first_fit`] does: there may be many such arrays
/// (the runs a sorted list is kept in), each in a megabyte.
///
/// Without threads this comes before each growth at the end of the heap
/// (see [`grow_at_heap_end`]), which makes a large object out of a smaller
/// one: if it did not look for one that is free, a program that builds an
/// array and frees it, again and again, would add one each time. Where the
/// array's own object has the room for `capacity`, it is left to grow there.
#[allow(clippy::too_many_arguments)]
fn room_to_grow(
    s: &mut InstructionSink<'_>,
    lock: bool,
    array: u32,
    unique: u32,
    capacity: u32,
    new_cap: u32,
    shift: u32,
    copy: u32,
    cell: u32,
    size: u32,
    wipes: bool,
    bench: Option<BenchGen>,
) {
    s.i32_const(0).local_set(copy);
    s.block(BlockType::Empty);
    s.local_get(unique).i32_eqz().br_if(0);
    if lock {
        // In a region (see [`CACHE_REGION`]) the copy is one of its own
        // large objects, which `ayu.alloc` makes.
        s.global_get(CACHE).local_tee(cell);
        s.if_(BlockType::Empty);
        s.local_get(cell).i32_load(mem(CACHE_REGION, 2)).br_if(1);
        s.end();
    }
    s.local_get(new_cap)
        .i32_const(ARR_MAX as i32)
        .i32_gt_u()
        .br_if(0);
    if !lock {
        s.local_get(array)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2));
        unmarked(s, wipes);
        s.i32_const(ARR_SLOTS as i32)
            .i32_sub()
            .local_get(shift)
            .i32_shr_u()
            .local_get(capacity)
            .i32_ge_u()
            .br_if(0);
    }
    s.local_get(new_cap)
        .local_get(shift)
        .i32_shl()
        .i32_const(ARR_SLOTS as i32 + 7)
        .i32_add()
        .i32_const(-8)
        .i32_and()
        .local_tee(size)
        .i32_const(if lock { GROWS_WHOLE } else { SMALL_MAX + 1 })
        .i32_lt_u()
        .br_if(0);
    // At most as much more than `size` as `size`, or than any object has.
    // (Less than `size` is more than either.)
    let fits = |s: &mut InstructionSink<'_>| {
        s.local_get(size)
            .i32_sub()
            .local_get(size)
            .i32_const(GROWS_WHOLE)
            .i32_ge_u()
            .i32_const(i32::MAX)
            .i32_mul()
            .local_get(size)
            .i32_or()
            .i32_le_u();
    };
    take_large(s, lock, copy, cell, &fits, &|s| {
        if let Some(b) = bench {
            b.count(s, size);
        }
        s.local_get(copy).i32_const(0).i32_store(mem(ARR_LEN, 2));
        s.local_get(copy)
            .local_get(new_cap)
            .i32_store(mem(ARR_CAP, 2));
        s.br(3);
    });
    s.end();
}

/// Pushes the address of the shared list for the size in local `size`.
fn shared_list(s: &mut InstructionSink<'_>, size: u32) {
    s.local_get(size)
        .i32_const(1)
        .i32_shr_u()
        .i32_const(FREE_LISTS as i32)
        .i32_add();
}

/// In a module with threads: pops a free object of the size in local `size`
/// (already rounded) and returns it from the enclosing function, or falls
/// through if there is none. A task takes it from its cache, which it fills
/// a batch at a time from the shared lists, and so does the thread that is
/// not a task, which gets its cache here the first time (`alloc` is this
/// function). Locals `object` and `cell` are scratch.
fn pop_shared(
    s: &mut InstructionSink<'_>,
    alloc: u32,
    size: u32,
    object: u32,
    cell: u32,
    head: u32,
) {
    s.loop_(BlockType::Empty); // run again once the thread has a cache
    s.local_get(size).i32_const(SMALL_MAX).i32_le_u();
    s.if_(BlockType::Empty);
    s.global_get(CACHE);
    s.if_(BlockType::Empty);
    {
        // cell = the cache's 16 bytes for this size
        s.global_get(CACHE)
            .local_get(size)
            .i32_const(1)
            .i32_shl()
            .i32_add()
            .local_set(cell);
        s.block(BlockType::Empty); // left with nothing to pop
        s.block(BlockType::Empty); // left with the list's first object
        s.local_get(cell)
            .i32_load(mem(0, 2))
            .local_tee(object)
            .br_if(0);
        // The list is empty: the spare batch becomes the list.
        s.local_get(cell)
            .i32_load(mem(CACHE_SPARE, 2))
            .local_tee(object);
        s.if_(BlockType::Empty);
        s.local_get(cell)
            .i32_const(0)
            .i32_store(mem(CACHE_SPARE, 2));
        s.local_get(cell);
        batch(s, cell);
        s.i32_store(mem(CACHE_COUNT, 2));
        s.br(1);
        s.end();
        // No spare either: a batch from the shared list. (Not in a region:
        // what it makes is given back whole, and this was made before it.)
        s.global_get(CACHE).i32_load(mem(CACHE_REGION, 2)).br_if(1);
        spin_lock(s);
        shared_list(s, size);
        s.i32_load(mem(0, 2)).local_tee(object);
        s.if_(BlockType::Empty);
        shared_list(s, size);
        get_count(s, object);
        s.i32_store(mem(0, 2));
        unlock(s);
        // The batch was made by a thread whose batches may be longer or
        // shorter than this one's. The count is then wrong, which only moves
        // where this list next becomes a batch: its end is where its link is 0.
        s.local_get(cell);
        batch(s, cell);
        s.i32_store(mem(CACHE_COUNT, 2));
        grow_batch(s, cell, size);
        s.br(1);
        s.end();
        unlock(s);
        s.br(1);
        s.end();
        // Pop `object`.
        s.local_get(cell)
            .local_get(object)
            .i32_load(mem(0, 2))
            .i32_store(mem(0, 2));
        s.local_get(cell)
            .local_get(cell)
            .i32_load(mem(CACHE_COUNT, 2))
            .i32_const(1)
            .i32_sub()
            .i32_store(mem(CACHE_COUNT, 2));
        set_count(s, object, &|s| {
            s.i32_const(1);
        });
        s.local_get(object).return_();
        s.end();
        // None freed anywhere: new memory, from the thread's own chunk (see
        // [`CHUNK`]), and a new chunk when it is used up.
        s.loop_(BlockType::Empty);
        s.global_get(CACHE)
            .i32_load(mem(CACHE_CHUNK, 2))
            .local_tee(object);
        s.if_(BlockType::Empty);
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_add()
            .local_tee(object)
            .local_get(size)
            .i32_add()
            .global_get(CACHE)
            .i32_load(mem(CACHE_CHUNK_END, 2))
            .i32_le_u();
        s.if_(BlockType::Empty);
        s.global_get(CACHE)
            .local_get(object)
            .local_get(size)
            .i32_add()
            .i32_store(mem(CACHE_CHUNK, 2));
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .local_get(size)
            .i32_store(mem(HDR_SIZE, 2));
        set_count(s, object, &|s| {
            s.i32_const(1);
        });
        s.local_get(object).return_();
        s.end();
        s.end();
        // The next chunk is twice the last, from [`FIRST_CHUNK`] to
        // [`CHUNK`]: a task that allocates little holds little. Larger than
        // the sizes a cache holds, so this does not come back here. (From
        // `ayu.alloc_slow`, this function: a chunk is not an object of the
        // program's, which `ayu.alloc` counts in a benchmark.)
        s.global_get(CACHE)
            .i32_load(mem(CACHE_CHUNK_SIZE, 2))
            .local_tee(cell)
            .i32_const(FIRST_CHUNK)
            .local_get(cell)
            .select()
            .local_tee(cell)
            .call(alloc + 1 + ALLOC_SLOW)
            .local_set(object);
        s.global_get(CACHE)
            .local_get(object)
            .i32_store(mem(CACHE_CHUNK, 2));
        // To the end of the object it got, which may be larger than asked:
        // a large object comes whole from the first one on the list that is
        // large enough.
        s.global_get(CACHE)
            .local_get(object)
            .local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2))
            .i32_add()
            .i32_store(mem(CACHE_CHUNK_END, 2));
        s.global_get(CACHE)
            .local_get(cell)
            .i32_const(1)
            .i32_shl()
            .i32_const(CHUNK)
            .local_get(cell)
            .i32_const(CHUNK)
            .i32_lt_u()
            .select()
            .i32_store(mem(CACHE_CHUNK_SIZE, 2));
        s.br(0);
        s.end();
    }
    s.else_();
    {
        // The thread that is not a task, at its first allocation: with a
        // cache like a task's, it takes the allocator's lock once in a
        // batch too.
        enter_cache(s, alloc, object, head);
        s.br(2); // again, from the loop's start
    }
    s.end();
    s.else_();
    first_fit(s, true, size, object, cell);
    s.end();
    s.end(); // loop
}

/// Gives the thread its cache of freed objects: one that an ended thread
/// left, or a new one. A task takes it as it starts, and the thread that is
/// not a task at its first allocation or free. It takes no lock (see
/// [`CACHES`]): every task does this, and they start many at a time. Locals
/// `cache` (i32) and `head` (i64) are scratch.
fn enter_cache(s: &mut InstructionSink<'_>, alloc: u32, cache: u32, head: u32) {
    s.block(BlockType::Empty); // left with a cache in `cache`
    s.loop_(BlockType::Empty);
    s.i32_const(CACHES as i32)
        .i64_atomic_load(mem(0, 3))
        .local_tee(head)
        .i32_wrap_i64()
        .local_tee(cache);
    s.if_(BlockType::Empty);
    // The list without its first cache. Another thread may have taken the
    // cache since, so what is read from it may be anything: the exchange
    // then fails, as the count has moved.
    s.i32_const(CACHES as i32).local_get(head);
    bump_changes(s, head);
    s.local_get(cache)
        .i32_load(mem(0, 2))
        .i64_extend_i32_u()
        .i64_or();
    s.i64_atomic_rmw_cmpxchg(mem(0, 3))
        .local_get(head)
        .i64_eq()
        .br_if(2);
    s.br(1);
    s.end();
    s.end(); // loop: the list is empty
    // Larger than the sizes a cache holds, so this does not come back here.
    s.i32_const(CACHE_SIZE)
        .call(alloc)
        .local_tee(cache)
        .i32_const(0)
        .i32_const(CACHE_SIZE)
        .memory_fill(0);
    s.end();
    s.local_get(cache).global_set(CACHE);
}

/// At the end of a task, before [`leave_cache`]: what the task kept because it
/// was busy goes to the shared lists, so that a cache no task uses holds
/// little. For each size whose batch has grown (see [`grow_batch`]), its list
/// and spare batch go to the shared list as two batches, and the size starts
/// again at [`BATCH`]. A task that took more than one chunk gives the rest of
/// its chunk to the list of large objects, and the next task starts again at
/// [`FIRST_CHUNK`]. Tasks end a moment after they say they have, so a task
/// that starts then takes a new cache: without this, every such cache kept
/// up to 64 KB of each size and a chunk. With `chunk` false, the batches
/// only: before a task waits (see [`GIVE_BACK`]), when it keeps its chunk to
/// go on with (the chunk's rest given away at each wait took more memory, in
/// `bench/server`, than it saved). Locals `cell`, `object` and `size` are
/// scratch.
fn give_back(s: &mut InstructionSink<'_>, cell: u32, object: u32, size: u32, chunk: bool) {
    // The sizes, if one has grown: `cell` from the cache's 16 bytes for 8 to
    // those for SMALL_MAX.
    s.global_get(CACHE).i32_load(mem(CACHE_GROWN, 2));
    s.if_(BlockType::Empty);
    s.global_get(CACHE)
        .i32_const(0)
        .i32_store(mem(CACHE_GROWN, 2));
    s.global_get(CACHE).i32_const(16).i32_add().local_set(cell);
    s.loop_(BlockType::Empty);
    s.local_get(cell).i32_load(mem(CACHE_LIMIT, 2));
    s.if_(BlockType::Empty);
    {
        s.local_get(cell)
            .global_get(CACHE)
            .i32_sub()
            .i32_const(1)
            .i32_shr_u()
            .local_set(size);
        for at in [0, CACHE_SPARE] {
            s.local_get(cell).i32_load(mem(at, 2)).local_tee(object);
            s.if_(BlockType::Empty);
            spin_lock(s);
            set_count(s, object, &|s| {
                shared_list(s, size);
                s.i32_load(mem(0, 2));
            });
            shared_list(s, size);
            s.local_get(object).i32_store(mem(0, 2));
            unlock(s);
            s.end();
        }
        s.local_get(cell).i64_const(0).i64_store(mem(0, 3));
        s.local_get(cell).i64_const(0).i64_store(mem(8, 3));
    }
    s.end();
    s.local_get(cell)
        .i32_const(16)
        .i32_add()
        .local_tee(cell)
        .global_get(CACHE)
        .i32_const(CACHE_GROWN as i32)
        .i32_add()
        .i32_lt_u()
        .br_if(0);
    s.end();
    s.end();
    if !chunk {
        return;
    }
    // The rest of the chunk, if the task took more than its first.
    s.global_get(CACHE)
        .i32_load(mem(CACHE_CHUNK_SIZE, 2))
        .i32_const(2 * FIRST_CHUNK)
        .i32_gt_u();
    s.if_(BlockType::Empty);
    {
        // What is left is `end - chunk`, which may be less than a header
        // (or 0): compared before the header is taken off, so that it does
        // not wrap around to a large size and give away the memory after
        // the chunk, which another object holds.
        s.global_get(CACHE)
            .i32_load(mem(CACHE_CHUNK_END, 2))
            .global_get(CACHE)
            .i32_load(mem(CACHE_CHUNK, 2))
            .local_tee(object)
            .i32_sub()
            .local_tee(size)
            .i32_const(HEADER as i32 + SMALL_MAX)
            .i32_gt_u();
        s.if_(BlockType::Empty);
        s.local_get(size)
            .i32_const(HEADER as i32)
            .i32_sub()
            .local_set(size);
        s.local_get(object)
            .local_get(size)
            .i32_store(mem(HDR_SIZE, 2));
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_add()
            .local_set(object);
        spin_lock(s);
        s.local_get(object)
            .i32_const(FREE_LISTS as i32)
            .i32_load(mem(0, 2))
            .i32_store(mem(0, 2));
        s.i32_const(FREE_LISTS as i32)
            .local_get(object)
            .i32_store(mem(0, 2));
        unlock(s);
        s.global_get(CACHE)
            .i32_const(0)
            .i32_store(mem(CACHE_CHUNK, 2));
        s.global_get(CACHE)
            .i32_const(0)
            .i32_store(mem(CACHE_CHUNK_END, 2));
        s.end();
        s.global_get(CACHE)
            .i32_const(0)
            .i32_store(mem(CACHE_CHUNK_SIZE, 2));
    }
    s.end();
}

/// [`GIVE_BACK`]: [`give_back`] in a thread that has a cache.
fn give_back_function() -> Function {
    let ([], mut l) = Locals::params();
    let (cell, object, size) = (l.i32(), l.i32(), l.i32());
    let mut f = l.function();
    let mut s = f.instructions();
    s.global_get(CACHE);
    s.if_(BlockType::Empty);
    give_back(&mut s, cell, object, size, false);
    s.end();
    s.end();
    f
}

/// At the end of a thread: leaves its cache, with the freed objects in it,
/// for a thread that starts later. Locals `cache` (i32) and `head` (i64)
/// are scratch.
fn leave_cache(s: &mut InstructionSink<'_>, cache: u32, head: u32) {
    s.global_get(CACHE).local_set(cache);
    s.i32_const(0).global_set(CACHE);
    s.loop_(BlockType::Empty);
    s.local_get(cache);
    s.i32_const(CACHES as i32)
        .i64_atomic_load(mem(0, 3))
        .local_tee(head)
        .i32_wrap_i64()
        .i32_store(mem(0, 2));
    s.i32_const(CACHES as i32).local_get(head);
    bump_changes(s, head);
    s.local_get(cache).i64_extend_i32_u().i64_or();
    s.i64_atomic_rmw_cmpxchg(mem(0, 3))
        .local_get(head)
        .i64_ne()
        .br_if(0);
    s.end();
}

/// Pushes the high half of the i64 local `head` plus one, the low half 0.
fn bump_changes(s: &mut InstructionSink<'_>, head: u32) {
    s.local_get(head)
        .i64_const(32)
        .i64_shr_u()
        .i64_const(1)
        .i64_add()
        .i64_const(32)
        .i64_shl();
}

/// Takes the allocator lock at [`FREE_LOCK`]: 0 when free, 1 when held, 2
/// when held and a thread may be waiting for it. It is held only inside the
/// allocator, which never blocks or yields, so it is nearly always free (and
/// under the deterministic scheduler, always). A thread that finds it held
/// sleeps instead of spinning: the holder may have been stopped by the host
/// in the middle, and spinning would burn the time it needs to finish.
fn spin_lock(s: &mut InstructionSink<'_>) {
    s.block(BlockType::Empty);
    s.i32_const(FREE_LOCK as i32)
        .i32_const(0)
        .i32_const(1)
        .i32_atomic_rmw_cmpxchg(mem(0, 2))
        .i32_eqz()
        .br_if(0);
    s.loop_(BlockType::Empty);
    s.i32_const(FREE_LOCK as i32)
        .i32_const(2)
        .i32_atomic_rmw_xchg(mem(0, 2))
        .i32_eqz()
        .br_if(1);
    s.i32_const(FREE_LOCK as i32)
        .i32_const(2)
        .i64_const(-1)
        .memory_atomic_wait32(mem(0, 2))
        .drop()
        .br(0);
    s.end();
    s.end();
}

fn unlock(s: &mut InstructionSink<'_>) {
    s.i32_const(FREE_LOCK as i32)
        .i32_const(0)
        .i32_atomic_rmw_xchg(mem(0, 2))
        .i32_const(2)
        .i32_eq();
    s.if_(BlockType::Empty);
    s.i32_const(FREE_LOCK as i32)
        .i32_const(1)
        .memory_atomic_notify(mem(0, 2))
        .drop();
    s.end();
}

/// Initializes a newly allocated cell. Both locals are Wasm i32s.
fn init_cell(s: &mut InstructionSink<'_>, object: u32, size: u32) {
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .local_get(size)
        .i32_store(mem(HDR_SIZE, 2));
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_const(1)
        .i32_store(mem(HDR_RC, 2));
}

/// If the current page has room, take its next unused cell and run
/// `found` with its address on the stack. The free list was empty.
fn take_unused(
    s: &mut InstructionSink<'_>,
    page: u32,
    size: u32,
    object: u32,
    found: impl FnOnce(&mut InstructionSink<'_>),
) {
    s.local_get(page)
        .i32_load(mem(PAGE_UNUSED, 2))
        .i32_const(HEADER as i32)
        .i32_add()
        .local_tee(object)
        .local_get(size)
        .i32_add()
        .local_get(page)
        .i32_const(PAGE)
        .i32_add()
        .i32_le_u();
    s.if_(BlockType::Empty);
    s.local_get(page)
        .local_get(object)
        .local_get(size)
        .i32_add()
        .i32_store(mem(PAGE_UNUSED, 2));

    init_cell(s, object, size);
    s.local_get(object);
    found(s);
    s.end();
}

/// `ayu.alloc(size)`: rounds `size` up to 8 bytes and gives an object of
/// that size with count 1: a freed one if there is one, or new memory. A
/// small object comes from a page of its size (see [`PAGES`]); a larger one
/// from the list of large objects, or from the end of the heap.
fn alloc_function(bench: Option<BenchGen>) -> Function {
    let ([size], mut l) = Locals::params();
    let object = l.i32();
    let cell = l.i32(); // a link cell, then the new heap end
    let page = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    // size = max(8, (size + 7) & ~7)
    s.local_get(size)
        .i32_const(7)
        .i32_add()
        .i32_const(-8)
        .i32_and()
        .local_tee(size)
        .i32_const(8)
        .local_get(size)
        .i32_const(8)
        .i32_gt_u()
        .select()
        .local_set(size);
    if let Some(b) = bench {
        b.count(&mut s, size);
    }
    pop_free_list(&mut s, size, object, cell);
    let current = mem(PAGES - FREE_LISTS, 2);
    let stack = mem(PAGES_FREE - FREE_LISTS, 2);
    // Pushes the size's cell, which its page and its stack of pages are at
    // fixed distances from.
    let slot = |s: &mut InstructionSink<'_>| {
        s.local_get(size)
            .i32_const(1)
            .i32_shr_u()
            .i32_const(FREE_LISTS as i32)
            .i32_add();
    };
    s.local_get(size).i32_const(PAGED_MAX).i32_le_u();
    s.if_(BlockType::Empty);
    {
        slot(&mut s);
        s.local_tee(cell).i32_load(current).local_tee(page);
        s.if_(BlockType::Empty);
        {
            take_unused(&mut s, page, size, object, |s| {
                s.return_();
            });
            // It is used up, and no longer the current one.
            s.local_get(page)
                .i32_const(0)
                .i32_store(mem(PAGE_TARGET, 2));
        }
        s.end();
        s.local_get(cell).i32_load(stack).local_tee(page);
        s.if_(BlockType::Empty);
        {
            // A page with freed objects: it is the current one now, and
            // its list the size's.
            s.local_get(cell)
                .local_get(page)
                .i32_load(mem(PAGE_NEXT, 2))
                .i32_store(stack);
            s.local_get(cell).local_get(page).i32_store(current);
            s.local_get(page)
                .local_get(cell)
                .i32_store(mem(PAGE_TARGET, 2));
            s.local_get(page)
                .i32_load(mem(PAGE_LIST, 2))
                .local_set(object);
            s.local_get(page).i32_const(0).i32_store(mem(PAGE_LIST, 2));
            s.local_get(cell)
                .local_get(object)
                .i32_load(mem(0, 2))
                .i32_store(mem(0, 2));
            set_count(&mut s, object, &|s| {
                s.i32_const(1);
            });
            s.local_get(object).return_();
        }
        s.end();
        // A new page, at the next multiple of its size past the heap: the
        // object is its first, and the heap ends where the page does.
        s.global_get(HEAP_PTR)
            .i32_const(PAGE - 1)
            .i32_add()
            .i32_const(-PAGE)
            .i32_and()
            .local_tee(cell)
            .i32_const(PAGE_HEADER + HEADER as i32)
            .i32_add()
            .local_set(object);
        s.local_get(cell).i32_const(PAGE).i32_add().local_set(cell);
    }
    s.else_();
    {
        // At the end of the heap: object = heap + 8, end = object + size.
        s.global_get(HEAP_PTR)
            .i32_const(HEADER as i32)
            .i32_add()
            .local_tee(object)
            .local_get(size)
            .i32_add()
            .local_set(cell);
    }
    s.end();
    // if end > memory.size * 64KiB: grow by enough pages
    s.local_get(cell)
        .memory_size(0)
        .i32_const(16)
        .i32_shl()
        .i32_gt_u();
    s.if_(BlockType::Empty);
    s.local_get(cell)
        .memory_size(0)
        .i32_const(16)
        .i32_shl()
        .i32_sub()
        .i32_const(16)
        .i32_shr_u()
        .i32_const(1)
        .i32_add();
    s.memory_grow(0).i32_const(-1).i32_eq();
    s.if_(BlockType::Empty).unreachable().end();
    s.end();
    s.local_get(cell).global_set(HEAP_PTR);
    // The new page's header, written here and not before the memory grew
    // so that no more is kept across that than without pages: the page is
    // found again from its first object.
    s.local_get(size).i32_const(PAGED_MAX).i32_le_u();
    s.if_(BlockType::Empty);
    {
        s.local_get(object)
            .i32_const(PAGE_HEADER + HEADER as i32)
            .i32_sub()
            .local_set(page);
        slot(&mut s);
        s.local_tee(cell).local_get(page).i32_store(current);
        s.local_get(page).i32_const(0).i32_store(mem(PAGE_LIST, 2));
        s.local_get(page).i32_const(0).i32_store(mem(PAGE_NEXT, 2));
        s.local_get(page)
            .local_get(cell)
            .i32_store(mem(PAGE_TARGET, 2));
        s.local_get(page)
            .local_get(object)
            .local_get(size)
            .i32_add()
            .i32_store(mem(PAGE_UNUSED, 2));
    }
    s.end();
    init_cell(&mut s, object, size);
    s.local_get(object);
    s.end();
    f
}

/// Layout and function indices for the optional direct JSON reader, which
/// builds a full tree: an object's fields in its array ([`RcPlan::pairs`])
/// or each in a cell of its own, as the program has them.
#[derive(Clone, Copy)]
struct JsonTree {
    parse: usize,
    prefer: u32,
    number: u32,
    build: u32,
    null: i64,
    yes: i64,
    no: i64,
    value: Ty,
    /// Whether an object's fields are cells of their own, as in a program
    /// that uses such an array in a way the inline layout does not allow.
    boxed: bool,
}

impl JsonTree {
    fn plan(
        p: &TProgram,
        live: &[bool],
        rc: &RcPlan,
        strings: &Strings,
        imports: u32,
        build: u32,
    ) -> Option<Self> {
        let find = |name: &str| {
            p.funcs
                .iter()
                .enumerate()
                .position(|(i, f)| live[i] && f.name == name)
        };
        let parse = find("std/json:parse_text")?;
        let prefer = find("std/json:prefer_tape")?;
        let number = find("std/json:number_at")?;
        let value = p.funcs[number].ret;
        let w = p.types.word(value)?;
        // A change to Value's layout must disable this specialization.
        let AdtKind::Enum { variants } = &p.adts[w.adt].kind else {
            return None;
        };
        let [null, boolean, int, float, string, array, object] = variants.as_slice() else {
            return None;
        };
        let element = |fields: &[Ty]| {
            let [t] = fields else { return None };
            match p.types.kind(*t) {
                TyKind::Adt(id, args) if *id == ARRAY => args.first().copied(),
                _ => None,
            }
        };
        let pair = element(&object.fields)?;
        let TyKind::Adt(result, args) = p.types.kind(p.funcs[parse].ret) else {
            return None;
        };
        if *result != RESULT
            || args.first() != Some(&value)
            || !null.fields.is_empty()
            || boolean.fields != [Types::BOOL]
            || int.fields != [Types::INT]
            || float.fields != [Types::FLOAT]
            || string.fields != [Types::STRING]
            || element(&array.fields) != Some(value)
            || !matches!(p.types.kind(pair),TyKind::Adt(_,xs) if xs.as_slice()==[Types::STRING,value])
            || w.int != 2
            || w.float != 3
            || w.held != 0b1110000
            || !rc.arrays
            || !strings.used
        {
            return None;
        }
        if p.funcs[parse].params != [Types::BYTES, Types::BOOL]
            || p.funcs[prefer].params != [Types::BYTES]
            || p.funcs[prefer].ret != Types::BOOL
            || p.funcs[number].params != [Types::BYTES, Types::INT]
            || ![number, prefer]
                .iter()
                .all(|&i| p.funcs[i].borrowed.first() == Some(&true))
            || ![Types::STRING, Types::BYTES, value]
                .iter()
                .all(|t| rc.drops.contains_key(t))
        {
            return None;
        }
        Some(Self {
            parse,
            prefer: imports + prefer as u32,
            number: imports + number as u32,
            build,
            null: *strings.nullary.get(&Some(0))? as i64,
            yes: *strings.word_cells.get(&(1, 1))? as i64,
            no: *strings.word_cells.get(&(1, 0))? as i64,
            value,
            boxed: !rc.pairs.contains(&pair),
        })
    }

    // The open scopes partition the stack. An object's last name may
    // still be waiting for its value. Completed children each own one word.
    fn discard(self, rc: &RcPlan) -> Function {
        let ([base, top, frames, depth], mut l) = Locals::params();
        let at = l.i32();
        let frame = l.i32();
        let object = l.i32();
        let mut f = l.function();
        let mut s = f.instructions();
        s.loop_(BlockType::Empty);
        s.local_get(depth).i32_eqz().if_(BlockType::Empty);
        s.local_get(top)
            .local_get(base)
            .i32_gt_u()
            .if_(BlockType::Empty);
        s.local_get(base)
            .i64_load(mem(0, 3))
            .call(rc.drop_index(self.value))
            .end();
        s.return_().end();
        s.local_get(frames)
            .local_get(depth)
            .i32_const(1)
            .i32_sub()
            .local_tee(depth)
            .i32_const(7)
            .i32_shl()
            .i32_add()
            .local_tee(frame)
            .i32_load(mem(0, 2))
            .local_set(at);
        s.local_get(frame)
            .i32_load8_u(mem(24, 0))
            .i32_const(9)
            .i32_eq()
            .local_set(object);
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(at).local_get(top).i32_ge_u().br_if(1);
        s.local_get(object).if_(BlockType::Empty);
        s.local_get(at)
            .i32_load(mem(BESIDE_TAG, 2))
            .call(rc.drop_index(Types::STRING));
        s.local_get(at)
            .i32_const(8)
            .i32_add()
            .local_tee(at)
            .local_get(top)
            .i32_ge_u()
            .br_if(2)
            .end();
        s.local_get(at)
            .i64_load(mem(0, 3))
            .call(rc.drop_index(self.value));
        s.local_get(at)
            .i32_const(8)
            .i32_add()
            .local_set(at)
            .br(0)
            .end()
            .end();
        s.local_get(frame)
            .i32_load(mem(0, 2))
            .local_set(top)
            .br(0)
            .end()
            .end();
        f
    }

    fn enter(
        self,
        s: &mut InstructionSink<'_>,
        ctx: &Ctx<'_>,
        [places, stack, count, root]: [u32; 4],
        owned: bool,
    ) {
        let rc = ctx.rc.unwrap();
        let text = ctx.local(0);
        let valid = ctx.local(1);
        s.local_get(valid).if_(BlockType::Empty);
        s.local_get(text)
            .i32_load(mem(ARR_LEN, 2))
            .i32_const(32768)
            .i32_ge_u()
            .if_(BlockType::Empty);
        s.local_get(text).call(self.prefer).if_(BlockType::Empty);
        s.local_get(text)
            .i32_load(mem(ARR_LEN, 2))
            .i64_extend_i32_u()
            .i64_const(63)
            .i64_add()
            .i64_const(6)
            .i64_shr_u()
            .i64_const(24)
            .i64_mul()
            .i64_const(24)
            .i64_add()
            .i32_const(0)
            .call(rc.array_alloc_index())
            .local_set(places);
        s.local_get(text)
            .local_get(places)
            .i32_const(1)
            .call(rc.array_own_index() + 5)
            .local_set(count);
        // One slot per place suffices even for a partial tree. The last
        // 200 frames use 16 slots each. Keep the allocator's size bound.
        s.local_get(count)
            .i64_const(ARR_MAX - 3201)
            .i64_le_u()
            .if_(BlockType::Empty);
        s.local_get(count)
            .i64_const(3201)
            .i64_add()
            .i32_const(3)
            .call(rc.array_alloc_index())
            .local_set(stack);
        s.local_get(text)
            .local_get(places)
            .local_get(count)
            .local_get(stack)
            .call(self.build)
            .local_set(root);
        s.local_get(stack).call(rc.drop_index(Types::BYTES)).end();
        s.local_get(places).call(rc.drop_index(Types::BYTES));
        s.local_get(root).i64_eqz().i32_eqz().if_(BlockType::Empty);
        if owned {
            s.local_get(text).call(rc.drop_index(Types::BYTES));
        }
        s.i32_const(0).local_get(root).i64_const(0).return_();
        s.end().end().end().end();
    }
}

/// `ayu.bytes_json_tape(text, places, count, tape) -> len`: the second pass
/// of a JSON text, over the `count` places `ayu.bytes_json_places` found,
/// into the slots of the `Array[Int]` `tape` (room for `count + count / 2 + 3211`).
/// It checks the grammar (each place where a value, a name, a comma, a
/// colon or a closing bracket may be; no more than 200 nested), and writes
/// the entries of `json.Doc` (see std/json): 0 null, 1 true, 2 false, 3 an
/// Int and it, 5 a string or 6 a name as it is (where it starts, then its
/// length), 8 an array and 9 an object (the entry after them, and from bit
/// 36 how many items or fields they have). What it
/// leaves to std/json it writes as 12 a string and 13 a name with an escape,
/// 14 a number that may be out of range or a whole one of more than 18
/// digits, and 15 any other number (where they start); all but 15 are
/// listed after the entries, and so is each name that may be the same as
/// one before it in its object (its two bits in one word of a 512-bit
/// filter, from a hash of its length and first and last 8 bytes, set
/// already), with one more than its object's entry from bit 32, and each
/// object with a name with an escape, or with such a name past its 128th.
/// The last slot says how many. It gives how
/// many slots that is, or -1 where the text is not JSON (std/json then asks
/// `parse` what is wrong).
fn bytes_json_tape_function() -> Function {
    json_second_pass(None)
}

// Both readers consume the same masks and enforce the same grammar.
// The direct reader uses the tape space as a stack of owned words.
fn json_second_pass(direct: Option<(JsonTree, &Ctx<'_>)>) -> Function {
    let ([text, places, count, tape], mut l) = Locals::params();
    let [base, tlen, pp, tbase, tw, fx, top, sc, sp] = [(); 9].map(|()| l.i32());
    let [need_name, scr, off, c, d, q, k, kind, end, neg] = [(); 10].map(|()| l.i32());
    let [nd, ex, fl] = [(); 3].map(|()| l.i32());
    let [escaped_bit, v, x, hh] = [(); 4].map(|()| l.i64());
    let run = l.i32();
    let bits = l.i64();
    let flags = l.i64();
    let block = l.i32();
    let extra = direct.map(|_| [l.i32(), l.i32(), l.i32(), l.i32(), l.i64(), l.i64()]);
    // (Only there: the tape reader's locals are `selfhost/codegen`'s too.)
    let fields = direct.map(|_| [l.i32(), l.i32()]);
    let mut f = l.function();
    let mut s = f.instructions();
    let fail = |s: &mut InstructionSink<'_>| {
        if let Some((tree, _)) = direct {
            s.local_get(tbase)
                .local_get(tw)
                .local_get(sc)
                .local_get(sp)
                .call(tree.build + 1)
                .i64_const(0)
                .return_();
        } else {
            s.i64_const(-1).return_();
        }
    };
    // The lowest set bit is the current place. Refill only on block
    // boundaries. The terminator is legal only after the root value,
    // which checks for it before calling peek.
    let refill = |s: &mut InstructionSink<'_>| {
        s.local_get(bits).i64_eqz().if_(BlockType::Empty);
        s.local_get(pp)
            .i64_load(mem(0, 3))
            .local_tee(bits)
            .i64_eqz()
            .if_(BlockType::Empty);
        fail(s);
        s.end();
        s.local_get(pp).i64_load(mem(8, 3)).local_set(flags);
        s.local_get(pp).i32_load(mem(16, 2)).local_set(block);
        s.local_get(pp).i32_const(24).i32_add().local_set(pp);
        s.end();
    };
    let advance = |s: &mut InstructionSink<'_>| {
        s.local_get(bits)
            .local_get(bits)
            .i64_const(1)
            .i64_sub()
            .i64_and()
            .local_set(bits);
    };
    let peek = |s: &mut InstructionSink<'_>, byte: u32| {
        refill(s);
        s.local_get(base)
            .local_get(block)
            .local_get(bits)
            .i64_ctz()
            .i32_wrap_i64()
            .i32_add()
            .local_tee(off)
            .i32_add()
            .i32_load8_u(mem(0, 0))
            .local_set(byte);
    };
    // The byte of the text at `at` (a local) into `byte`, 256 past the end.
    let byte_at = |s: &mut InstructionSink<'_>, at: u32, byte: u32| {
        s.local_get(at).local_get(tlen).i32_lt_u();
        s.if_(BlockType::Result(ValType::I32));
        s.local_get(base)
            .local_get(at)
            .i32_add()
            .i32_load8_u(mem(0, 0));
        s.else_();
        s.i32_const(256);
        s.end();
        s.local_set(byte);
    };
    // Whether the byte in `byte` may follow a number or a word: the end, a
    // space, a tab, a line end, `, ] } : " [ {`.
    let mask_low: i64 = [9, 10, 13, 32, 34, 44, 58].iter().map(|b| 1i64 << b).sum();
    let mask_high: i64 = [91, 93, 123, 125].iter().map(|b| 1i64 << (b - 64)).sum();
    let ends = |s: &mut InstructionSink<'_>, byte: u32| {
        s.local_get(byte).i32_const(64).i32_lt_u();
        s.if_(BlockType::Result(ValType::I32));
        s.i64_const(mask_low)
            .local_get(byte)
            .i64_extend_i32_u()
            .i64_shr_u()
            .i32_wrap_i64()
            .i32_const(1)
            .i32_and();
        s.else_();
        s.local_get(byte).i32_const(128).i32_lt_u();
        s.if_(BlockType::Result(ValType::I32));
        s.i64_const(mask_high)
            .local_get(byte)
            .i32_const(64)
            .i32_sub()
            .i64_extend_i32_u()
            .i64_shr_u()
            .i32_wrap_i64()
            .i32_const(1)
            .i32_and();
        s.else_();
        s.local_get(byte).i32_const(256).i32_eq();
        s.end();
        s.end();
    };
    // The index of the entry at `tw`, as an i64.
    let index = |s: &mut InstructionSink<'_>| {
        s.local_get(tw)
            .local_get(tbase)
            .i32_sub()
            .i32_const(3)
            .i32_shr_u()
            .i64_extend_i32_u();
    };
    // The entry at `tw` listed for std/json.
    let list = |s: &mut InstructionSink<'_>| {
        s.local_get(fx).i32_const(8).i32_sub().local_tee(fx);
        index(s);
        s.i64_store(mem(0, 3));
    };
    // The object of `scr` listed for std/json, once.
    let mark = |s: &mut InstructionSink<'_>| {
        s.local_get(scr)
            .i64_load(mem(24, 3))
            .local_tee(x)
            .i64_const(256)
            .i64_and()
            .i64_eqz();
        s.if_(BlockType::Empty);
        s.local_get(scr)
            .local_get(x)
            .i64_const(256)
            .i64_or()
            .i64_store(mem(24, 3));
        s.local_get(fx).i32_const(8).i32_sub().local_tee(fx);
        s.local_get(scr).i64_load(mem(0, 3)).i64_store(mem(0, 3));
        s.end();
    };
    // The array or object of `scr` closed: its entry says where it ends
    // and, from bit 36, how many items or fields it has (one more than its
    // commas, or none).
    let close = |s: &mut InstructionSink<'_>, empty: bool| {
        if let Some((tree, ctx)) = direct {
            let [start, len, shift, dest, n, _] = extra.unwrap();
            s.local_get(scr).i32_load(mem(0, 2)).local_set(start);
            s.local_get(scr)
                .i32_load8_u(mem(24, 0))
                .i32_const(9)
                .i32_eq()
                .i32_const(3)
                .i32_add()
                .local_set(shift);
            s.local_get(tw)
                .local_get(start)
                .i32_sub()
                .local_tee(len)
                .local_get(shift)
                .i32_shr_u()
                .i64_extend_i32_u()
                .local_set(n);
            s.local_get(n);
            if tree.boxed {
                s.i32_const(3);
            } else {
                s.local_get(shift);
            }
            s.call(ctx.rc.unwrap().array_alloc_index())
                .local_tee(dest)
                .if_(BlockType::Empty);
            s.local_get(dest)
                .local_get(n)
                .i32_wrap_i64()
                .i32_store(mem(ARR_LEN, 2));
            let whole = |s: &mut InstructionSink<'_>| {
                s.local_get(dest)
                    .i32_const(ARR_SLOTS as i32)
                    .i32_add()
                    .local_get(start)
                    .local_get(len)
                    .memory_copy(0, 0);
            };
            if tree.boxed {
                let [field, cell] = fields.unwrap();
                // Each field in a cell of its own: what is on the stack is
                // a tuple's tag, its name beside that, and its value.
                s.local_get(shift)
                    .i32_const(4)
                    .i32_eq()
                    .if_(BlockType::Empty);
                s.local_get(start).local_set(field);
                s.block(BlockType::Empty).loop_(BlockType::Empty);
                s.local_get(field).local_get(tw).i32_ge_u().br_if(1);
                s.i32_const(16).call(ctx.alloc_index).local_set(cell);
                s.local_get(cell)
                    .local_get(field)
                    .i64_load(mem(0, 3))
                    .i64_store(mem(0, 3));
                s.local_get(cell)
                    .local_get(field)
                    .i64_load(mem(8, 3))
                    .i64_store(mem(8, 3));
                s.local_get(dest)
                    .local_get(field)
                    .local_get(start)
                    .i32_sub()
                    .i32_const(1)
                    .i32_shr_u()
                    .i32_add()
                    .local_get(cell)
                    .i64_extend_i32_u()
                    .i64_store(mem(ARR_SLOTS, 3));
                s.local_get(field)
                    .i32_const(16)
                    .i32_add()
                    .local_set(field)
                    .br(0)
                    .end()
                    .end();
                s.else_();
                whole(s);
                s.end();
            } else {
                whole(s);
            }
            s.end();
            // The high word is tag + 1: 6 for arrays, 7 for objects.
            s.local_get(start)
                .local_get(dest)
                .i64_extend_i32_u()
                .local_get(shift)
                .i32_const(3)
                .i32_add()
                .i64_extend_i32_u()
                .i64_const(32)
                .i64_shl()
                .i64_or()
                .i64_store(mem(0, 3));
            s.local_get(start).i32_const(8).i32_add().local_set(tw);
            s.local_get(sp).i32_const(1).i32_sub().local_set(sp);
            return;
        }
        s.local_get(tbase)
            .local_get(scr)
            .i64_load(mem(0, 3))
            .i32_wrap_i64()
            .i32_const(3)
            .i32_shl()
            .i32_add();
        index(s);
        s.i64_const(4)
            .i64_shl()
            .local_get(scr)
            .i64_load(mem(24, 3))
            .local_tee(x)
            .i64_const(255)
            .i64_and()
            .i64_or();
        if !empty {
            s.local_get(x)
                .i64_const(16)
                .i64_shr_u()
                .i64_const(1)
                .i64_add()
                .i64_const(36)
                .i64_shl()
                .i64_or();
        }
        s.i64_store(mem(0, 3));
        s.local_get(sp).i32_const(1).i32_sub().local_set(sp);
    };
    // The place after an opening quote must be its closing quote.
    // Test that bit in the escape mask, even when it is in a new block.
    let string = |s: &mut InstructionSink<'_>, plain: i64, escaped: i64| {
        advance(s);
        refill(s);
        s.local_get(block)
            .local_get(bits)
            .i64_ctz()
            .i32_wrap_i64()
            .i32_add()
            .local_set(end);
        s.i64_const(0)
            .local_get(bits)
            .i64_sub()
            .local_get(bits)
            .i64_and()
            .local_get(flags)
            .i64_and()
            .local_set(escaped_bit);
        if let Some((_, ctx)) = direct {
            let [ptr, _, _, _, from, to] = extra.unwrap();
            s.local_get(off)
                .i32_const(1)
                .i32_add()
                .i64_extend_i32_u()
                .local_set(from);
            s.local_get(end).i64_extend_i32_u().local_set(to);
            s.local_get(end)
                .local_get(off)
                .i32_sub()
                .i32_const(1)
                .i32_sub()
                .local_set(k);
            s.local_get(escaped_bit).i64_eqz().if_(BlockType::Empty);
            ctx.copy_text(s, text, from, to, ptr);
            s.else_();
            // One with escapes, a name too, is what it stands for: never
            // longer than it is written, and not JSON where that is empty.
            let rc = ctx.rc.unwrap();
            s.local_get(k)
                .i32_const(20)
                .i32_add()
                .call(ctx.alloc_index)
                .local_tee(ptr);
            s.local_get(text)
                .local_get(from)
                .local_get(to)
                .local_get(ptr)
                .call(rc.array_own_index() + 7)
                .i32_wrap_i64()
                .i32_store(mem(0, 2));
            s.local_get(ptr)
                .i32_load(mem(0, 2))
                .i32_const(1)
                .i32_sub()
                .local_get(k)
                .i32_ge_u()
                .if_(BlockType::Empty);
            s.local_get(ptr).call(rc.drop_index(Types::STRING));
            fail(s);
            s.end();
            s.end();
            s.local_get(tw).local_get(ptr).i64_extend_i32_u();
            if plain == 6 {
                s.i64_const(32).i64_shl();
            } else {
                s.i64_const(5 << 32).i64_or();
            }
            s.i64_store(mem(0, 3));
            return;
        }
        s.local_get(tw);
        s.local_get(off)
            .i32_const(1)
            .i32_add()
            .i64_extend_i32_u()
            .i64_const(4)
            .i64_shl();
        s.local_get(escaped_bit).i64_eqz();
        s.if_(BlockType::Result(ValType::I64));
        s.i64_const(plain);
        s.else_();
        list(s);
        s.i64_const(escaped);
        s.end();
        s.i64_or().i64_store(mem(0, 3));
        s.local_get(end)
            .local_get(off)
            .i32_sub()
            .i32_const(1)
            .i32_sub()
            .local_set(k);
        s.local_get(tw)
            .local_get(k)
            .i64_extend_i32_u()
            .i64_store(mem(8, 3));
    };

    // The direct reader's name, just written, among the names of its object
    // before it: the same one is not JSON. The scan is bounded: in an
    // object of more fields the tape reader looks, with its hash table.
    let among = |s: &mut InstructionSink<'_>| {
        let Some((_, ctx)) = direct else { return };
        let [ptr, at, _, _, _, _] = extra.unwrap();
        s.local_get(scr).i32_load(mem(0, 2)).local_set(at);
        s.local_get(tw)
            .local_get(at)
            .i32_sub()
            .i32_const(256 * 16)
            .i32_gt_u()
            .if_(BlockType::Empty);
        fail(s);
        s.end();
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(at)
            .i32_const(8)
            .i32_add()
            .local_get(tw)
            .i32_ge_u()
            .br_if(1);
        s.local_get(at)
            .i32_load(mem(BESIDE_TAG, 2))
            .local_get(ptr)
            .call(ctx.str_base + STR_EQ)
            .if_(BlockType::Empty);
        fail(s);
        s.end();
        s.local_get(at)
            .i32_const(16)
            .i32_add()
            .local_set(at)
            .br(0)
            .end()
            .end();
    };

    s.local_get(count)
        .i64_const(0)
        .i64_lt_s()
        .if_(BlockType::Empty);
    fail(&mut s);
    s.end();
    s.local_get(text)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_set(base);
    s.local_get(text).i32_load(mem(ARR_LEN, 2)).local_set(tlen);
    s.local_get(places)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_set(pp);
    // Charge 1.5 slots per place, plus 1.5 for a value without a
    // preceding separator. This bounds incomplete prefixes too. A scalar
    // takes at most three slots. A string or key has two quotes for its
    // three slots. Charge a marked object's extra list item to its opener
    // (two slots including the object itself). A colon or comma covers
    // the next value's extra 1.5. Only the first array item lacks one,
    // and the array opener costs just one slot. Round up and leave one
    // more slot for the list length.
    s.local_get(tape)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_tee(tbase)
        .local_tee(tw);
    if direct.is_some() {
        s.local_get(count)
            .i32_wrap_i64()
            .i32_const(3)
            .i32_shl()
            .i32_add()
            .local_set(sc);
    } else {
        s.local_get(count)
            .i32_wrap_i64()
            .local_get(count)
            .i32_wrap_i64()
            .i32_const(1)
            .i32_shr_u()
            .i32_add()
            .i32_const(3)
            .i32_add()
            .i32_const(3)
            .i32_shl()
            .i32_add()
            .local_tee(top)
            .local_tee(fx)
            .local_set(sc);
    }
    // Both ways back to the loop (opening a container or consuming
    // a comma) already have its frame in scr and the next byte in c.
    peek(&mut s, c);
    s.loop_(BlockType::Empty);
    s.local_get(need_name).if_(BlockType::Empty);
    {
        // A name, then a colon.
        s.local_get(c)
            .i32_const(b'"' as i32)
            .i32_ne()
            .if_(BlockType::Empty);
        fail(&mut s);
        s.end();
        string(&mut s, 6, 13);
        if direct.is_some() {
            s.local_get(tw).i32_const(8).i32_add().local_set(tw);
        }
        s.local_get(escaped_bit).i64_eqz().if_(BlockType::Empty);
        {
            s.local_get(scr)
                .i64_load(mem(24, 3))
                .i64_const(256)
                .i64_and()
                .i64_eqz();
            s.if_(BlockType::Empty);
            // Its bits of the filter, from a hash of its length and
            // its first and last 8 bytes (all of it, where it is shorter):
            // the name is listed where both were set already. (Of a
            // single filter of its length and two bytes, names such as
            // `min_t` and `max_t` were the same, and most objects of a tree
            // of them were checked again.)
            s.local_get(base)
                .local_get(off)
                .i32_add()
                .i64_load(mem(1, 0))
                .i64_const(-1)
                .i64_const(1)
                .local_get(k)
                .i64_extend_i32_u()
                .i64_const(3)
                .i64_shl()
                .i64_shl()
                .i64_const(1)
                .i64_sub()
                .local_get(k)
                .i32_const(8)
                .i32_ge_u()
                .select()
                .i64_and();
            s.local_get(base)
                .local_get(end)
                .i32_add()
                .i32_const(8)
                .i32_sub()
                .i64_load(mem(0, 0))
                .i64_const(0)
                .local_get(k)
                .i32_const(8)
                .i32_ge_u()
                .select()
                .i64_const(0x9E37_79B9_7F4A_7C15_u64 as i64)
                .i64_mul()
                .i64_xor()
                .local_get(k)
                .i64_extend_i32_u()
                .i64_xor()
                .i64_const(0xD6E8_FEB8_6659_FD93_u64 as i64)
                .i64_mul()
                .local_set(hh);
            // Two bits of one 64-bit word of a 512-bit filter (32 bytes
            // into `scr`), the word and the bits from the hash's top 15
            // bits: set, and the name listed where both were set already.
            s.local_get(hh)
                .i64_const(61)
                .i64_shr_u()
                .i32_wrap_i64()
                .i32_const(3)
                .i32_shl()
                .local_get(scr)
                .i32_add()
                .local_set(end);
            s.i64_const(1)
                .local_get(hh)
                .i64_const(55)
                .i64_shr_u()
                .i64_shl()
                .i64_const(1)
                .local_get(hh)
                .i64_const(49)
                .i64_shr_u()
                .i64_shl()
                .i64_or()
                .local_set(v);
            s.local_get(end).i64_load(mem(32, 3)).local_set(x);
            s.local_get(end)
                .local_get(x)
                .local_get(v)
                .i64_or()
                .i64_store(mem(32, 3));
            s.local_get(x)
                .local_get(v)
                .i64_and()
                .local_get(v)
                .i64_eq()
                .if_(BlockType::Empty);
            if direct.is_some() {
                among(&mut s);
            } else {
                // Both were set: the name listed, with one more than its
                // object's entry from bit 32, for std/json to look among the
                // names before it; past 128 names, the object, once.
                s.local_get(scr)
                    .i64_load(mem(24, 3))
                    .i64_const(128 << 16)
                    .i64_gt_u()
                    .if_(BlockType::Empty);
                mark(&mut s);
                s.else_();
                s.local_get(fx).i32_const(8).i32_sub().local_tee(fx);
                index(&mut s);
                s.local_get(scr)
                    .i64_load(mem(0, 3))
                    .i64_const(1)
                    .i64_add()
                    .i64_const(32)
                    .i64_shl()
                    .i64_or()
                    .i64_store(mem(0, 3));
                s.end();
            }
            s.end();
            s.end();
        }
        s.else_();
        if direct.is_some() {
            // A name with escapes has no bits in the filter, which is of
            // the bytes as written: it is looked for among the names
            // before it, and so is every name after it, the filter full.
            for word in 0..8 {
                s.local_get(scr)
                    .i64_const(-1)
                    .i64_store(mem(32 + 8 * word, 3));
            }
            among(&mut s);
        } else {
            mark(&mut s);
        }
        s.end();
        if direct.is_none() {
            s.local_get(tw).i32_const(16).i32_add().local_set(tw);
        }
        advance(&mut s);
        peek(&mut s, d);
        s.local_get(d)
            .i32_const(b':' as i32)
            .i32_ne()
            .if_(BlockType::Empty);
        fail(&mut s);
        s.end();
        advance(&mut s);
        peek(&mut s, c);
    }
    s.end();
    {
        // A value.
        s.local_get(c)
            .i32_const(b'{' as i32)
            .i32_eq()
            .local_get(c)
            .i32_const(b'[' as i32)
            .i32_eq()
            .i32_or()
            .if_(BlockType::Empty);
        {
            s.local_get(sp)
                .i32_const(200)
                .i32_ge_u()
                .if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            s.i32_const(9)
                .i32_const(8)
                .local_get(c)
                .i32_const(b'{' as i32)
                .i32_eq()
                .select()
                .local_set(kind);
            s.local_get(sc)
                .local_get(sp)
                .i32_const(7)
                .i32_shl()
                .i32_add()
                .local_tee(scr);
            if direct.is_some() {
                s.local_get(tw).i32_store(mem(0, 2));
            } else {
                index(&mut s);
                s.i64_store(mem(0, 3));
            }
            s.local_get(scr)
                .local_get(kind)
                .i64_extend_i32_u()
                .i64_store(mem(24, 3));
            s.local_get(sp).i32_const(1).i32_add().local_set(sp);
            if direct.is_none() {
                s.local_get(tw)
                    .local_get(kind)
                    .i64_extend_i32_u()
                    .i64_store(mem(0, 3));
                s.local_get(tw).i32_const(8).i32_add().local_set(tw);
            }
            advance(&mut s);
            peek(&mut s, c);
            s.local_get(c)
                .i32_const(b'}' as i32)
                .i32_const(b']' as i32)
                .local_get(kind)
                .i32_const(9)
                .i32_eq()
                .select()
                .i32_eq()
                .if_(BlockType::Empty);
            close(&mut s, true);
            advance(&mut s);
            s.else_();
            // Only a nonempty object needs a duplicate-name filter.
            s.local_get(kind)
                .i32_const(9)
                .i32_eq()
                .if_(BlockType::Empty);
            for at in [32, 48, 64, 80] {
                s.local_get(scr).v128_const(0).v128_store(mem(at, 0));
            }
            s.end();
            s.local_get(kind)
                .i32_const(9)
                .i32_eq()
                .local_set(need_name)
                .br(2);
            s.end();
        }
        s.else_();
        s.local_get(c)
            .i32_const(b'"' as i32)
            .i32_eq()
            .if_(BlockType::Empty);
        {
            string(&mut s, 5, 12);
            s.local_get(tw)
                .i32_const(if direct.is_some() { 8 } else { 16 })
                .i32_add()
                .local_set(tw);
            advance(&mut s);
        }
        s.else_();
        s.local_get(c)
            .i32_const(b'-' as i32)
            .i32_eq()
            .local_get(c)
            .i32_const(b'0' as i32)
            .i32_sub()
            .i32_const(9)
            .i32_le_u()
            .i32_or()
            .if_(BlockType::Empty);
        {
            // A number, checked as JSON's grammar has it. A whole one of
            // at most 18 digits is read here; one with a fraction or an
            // exponent is left to be read where it is asked for (15), and
            // one that may be out of range, or a whole one of more digits,
            // is listed for std/json, which says what is wrong with it.
            let digit = |s: &mut InstructionSink<'_>| {
                s.local_get(d)
                    .i32_const(b'0' as i32)
                    .i32_sub()
                    .i32_const(9)
                    .i32_le_u();
            };
            // `k` moved past the digits from it; `d` is the byte after. Eight
            // bytes at a time while eight are left: in `x`, the high bit of
            // each byte that is not a digit (a carry it makes changes only
            // those after it), and the first of them found by its zeros.
            let skip_digits = |s: &mut InstructionSink<'_>| {
                s.block(BlockType::Empty);
                s.block(BlockType::Empty).loop_(BlockType::Empty);
                s.local_get(k)
                    .i32_const(8)
                    .i32_add()
                    .local_get(tlen)
                    .i32_gt_u()
                    .br_if(1);
                s.local_get(base)
                    .local_get(k)
                    .i32_add()
                    .i64_load(mem(0, 0))
                    .i64_const(0x3030_3030_3030_3030)
                    .i64_xor()
                    .local_tee(x)
                    .i64_const(0x7676_7676_7676_7676)
                    .i64_add()
                    .local_get(x)
                    .i64_or()
                    .i64_const(0x8080_8080_8080_8080_u64 as i64)
                    .i64_and()
                    .i64_ctz()
                    .i32_wrap_i64()
                    .i32_const(3)
                    .i32_shr_u()
                    .local_tee(run)
                    .local_get(k)
                    .i32_add()
                    .local_set(k);
                // The word already found the first non-digit within the buffer.
                s.local_get(run).i32_const(8).i32_eq().br_if(0);
                s.local_get(base)
                    .local_get(k)
                    .i32_add()
                    .i32_load8_u(mem(0, 0))
                    .local_set(d);
                s.br(2);
                s.end().end();
                s.block(BlockType::Empty).loop_(BlockType::Empty);
                byte_at(s, k, d);
                digit(s);
                s.i32_eqz().br_if(1);
                s.local_get(k).i32_const(1).i32_add().local_set(k);
                s.br(0);
                s.end().end();
                s.end();
            };
            s.local_get(c)
                .i32_const(b'-' as i32)
                .i32_eq()
                .local_set(neg);
            s.local_get(off)
                .local_get(neg)
                .i32_add()
                .local_tee(q)
                .local_set(k);
            s.i32_const(0).local_set(fl);
            s.i64_const(0).local_set(v);
            byte_at(&mut s, q, d);
            digit(&mut s);
            s.i32_eqz().if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            s.local_get(d)
                .i32_const(b'0' as i32)
                .i32_eq()
                .if_(BlockType::Empty);
            s.local_get(q).i32_const(1).i32_add().local_set(k);
            s.else_();
            // Convert eight digits as fast_float and simdjson do (three
            // multiplies). The input bytes have already had '0' removed.
            let eight = |s: &mut InstructionSink<'_>| {
                s.i64_const(2561)
                    .i64_mul()
                    .i64_const(8)
                    .i64_shr_u()
                    .i64_const(0x00FF_00FF_00FF_00FF)
                    .i64_and()
                    .i64_const(6_553_601)
                    .i64_mul()
                    .i64_const(16)
                    .i64_shr_u()
                    .i64_const(0x0000_FFFF_0000_FFFF)
                    .i64_and()
                    .i64_const(42_949_672_960_001)
                    .i64_mul()
                    .i64_const(32)
                    .i64_shr_u();
            };
            s.block(BlockType::Empty);
            s.block(BlockType::Empty).loop_(BlockType::Empty);
            {
                s.local_get(k)
                    .i32_const(8)
                    .i32_add()
                    .local_get(tlen)
                    .i32_gt_u()
                    .br_if(1);
                s.local_get(k)
                    .local_get(q)
                    .i32_sub()
                    .i32_const(10)
                    .i32_gt_u()
                    .br_if(1);
                s.local_get(base)
                    .local_get(k)
                    .i32_add()
                    .i64_load(mem(0, 0))
                    .i64_const(0x3030_3030_3030_3030)
                    .i64_xor()
                    .local_tee(x)
                    .i64_const(0x7676_7676_7676_7676)
                    .i64_add()
                    .local_get(x)
                    .i64_or()
                    .i64_const(0x8080_8080_8080_8080_u64 as i64)
                    .i64_and()
                    .local_tee(hh)
                    .i64_eqz()
                    .i32_eqz()
                    .if_(BlockType::Empty);
                // A partial first word has 1..7 digits (the first is
                // checked above). The first non-digit sets bit 8*n + 7.
                // Shift left by 64 - 8*n to discard the suffix and pad
                // the decimal digits with zeroes on the left.
                s.local_get(k).local_get(q).i32_ne().br_if(2);
                s.local_get(hh)
                    .i64_ctz()
                    .local_tee(hh)
                    .i32_wrap_i64()
                    .i32_const(3)
                    .i32_shr_u()
                    .local_set(nd);
                s.local_get(x)
                    .i64_const(71)
                    .local_get(hh)
                    .i64_sub()
                    .i64_shl();
                eight(&mut s);
                s.local_set(v);
                s.local_get(k).local_get(nd).i32_add().local_set(k);
                s.br(3).end();
                s.local_get(v).i64_const(100_000_000).i64_mul().local_get(x);
                eight(&mut s);
                s.i64_add().local_set(v);
                s.local_get(k).i32_const(8).i32_add().local_set(k);
                s.br(0);
            }
            s.end().end();
            s.block(BlockType::Empty).loop_(BlockType::Empty);
            {
                s.local_get(k).local_get(tlen).i32_ge_u().br_if(1);
                s.local_get(base)
                    .local_get(k)
                    .i32_add()
                    .i32_load8_u(mem(0, 0))
                    .i32_const(b'0' as i32)
                    .i32_sub()
                    .local_tee(d)
                    .i32_const(9)
                    .i32_gt_u()
                    .br_if(1);
                s.local_get(k)
                    .local_get(q)
                    .i32_sub()
                    .i32_const(18)
                    .i32_lt_u()
                    .if_(BlockType::Empty);
                s.local_get(v)
                    .i64_const(10)
                    .i64_mul()
                    .local_get(d)
                    .i64_extend_i32_u()
                    .i64_add()
                    .local_set(v);
                s.end();
                s.local_get(k).i32_const(1).i32_add().local_set(k);
                s.br(0);
            }
            s.end().end();
            s.end();
            s.end();
            s.local_get(k).local_get(q).i32_sub().local_set(nd);
            byte_at(&mut s, k, d);
            s.local_get(d)
                .i32_const(b'.' as i32)
                .i32_eq()
                .if_(BlockType::Empty);
            {
                s.local_get(k).i32_const(1).i32_add().local_set(k);
                s.local_get(k).local_set(q);
                skip_digits(&mut s);
                s.local_get(k).local_get(q).i32_eq().if_(BlockType::Empty);
                fail(&mut s);
                s.end();
                s.local_get(fl).i32_const(1).i32_or().local_set(fl);
            }
            s.end();
            s.local_get(d)
                .i32_const(0x20)
                .i32_or()
                .i32_const(b'e' as i32)
                .i32_eq()
                .if_(BlockType::Empty);
            {
                s.local_get(k).i32_const(1).i32_add().local_set(k);
                byte_at(&mut s, k, d);
                s.local_get(d)
                    .i32_const(b'-' as i32)
                    .i32_eq()
                    .if_(BlockType::Empty);
                s.local_get(fl).i32_const(4).i32_or().local_set(fl);
                s.end();
                s.local_get(d)
                    .i32_const(b'-' as i32)
                    .i32_eq()
                    .local_get(d)
                    .i32_const(b'+' as i32)
                    .i32_eq()
                    .i32_or()
                    .if_(BlockType::Empty);
                s.local_get(k).i32_const(1).i32_add().local_set(k);
                s.end();
                byte_at(&mut s, k, d);
                digit(&mut s);
                s.i32_eqz().if_(BlockType::Empty);
                fail(&mut s);
                s.end();
                s.i32_const(0).local_set(ex);
                s.block(BlockType::Empty).loop_(BlockType::Empty);
                {
                    byte_at(&mut s, k, d);
                    digit(&mut s);
                    s.i32_eqz().br_if(1);
                    s.local_get(ex)
                        .i32_const(100_000)
                        .i32_lt_u()
                        .if_(BlockType::Empty);
                    s.local_get(ex)
                        .i32_const(10)
                        .i32_mul()
                        .local_get(d)
                        .i32_add()
                        .i32_const(b'0' as i32)
                        .i32_sub()
                        .local_set(ex);
                    s.end();
                    s.local_get(k).i32_const(1).i32_add().local_set(k);
                    s.br(0);
                }
                s.end().end();
                s.local_get(fl).i32_const(2).i32_or().local_set(fl);
            }
            s.end();
            ends(&mut s, d);
            s.i32_eqz().if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            if let Some((tree, _)) = direct {
                // Assemble the signed word just once. Other numbers need
                // the ordinary overflow and decimal conversion rules.
                s.local_get(fl)
                    .i32_eqz()
                    .local_get(nd)
                    .i32_const(18)
                    .i32_le_u()
                    .i32_and();
                s.i64_const(0)
                    .local_get(v)
                    .i64_sub()
                    .local_get(v)
                    .local_get(neg)
                    .select()
                    .local_tee(x);
                s.i64_const(13)
                    .i64_shl()
                    .i64_const(13)
                    .i64_shr_s()
                    .local_get(x)
                    .i64_eq()
                    .i32_and()
                    .if_(BlockType::Empty);
                s.local_get(tw)
                    .local_get(x)
                    .i64_const(WORD_INT)
                    .i64_or()
                    .i64_store(mem(0, 3));
                s.else_();
                s.local_get(text)
                    .local_get(off)
                    .i64_extend_i32_u()
                    .call(tree.number)
                    .local_tee(x)
                    .i64_const(tree.null)
                    .i64_eq()
                    .if_(BlockType::Empty);
                fail(&mut s);
                s.end();
                s.local_get(tw).local_get(x).i64_store(mem(0, 3)).end();
                s.local_get(tw).i32_const(8).i32_add().local_set(tw);
            } else {
                // Read here; listed; or left to be read.
                s.local_get(fl)
                    .i32_eqz()
                    .local_get(nd)
                    .i32_const(18)
                    .i32_le_u()
                    .i32_and()
                    .if_(BlockType::Empty);
                {
                    s.local_get(tw).i64_const(3).i64_store(mem(0, 3));
                    s.local_get(tw)
                        .i64_const(0)
                        .local_get(v)
                        .i64_sub()
                        .local_get(v)
                        .local_get(neg)
                        .select()
                        .i64_store(mem(8, 3));
                }
                s.else_();
                {
                    s.local_get(tw).i64_const(0).i64_store(mem(8, 3));
                    // Out of range it may be: a whole number of 19 digits or
                    // more, past 300 digits, or past 300 with its exponent.
                    s.local_get(fl)
                        .i32_eqz()
                        .local_get(nd)
                        .i32_const(300)
                        .i32_gt_u()
                        .i32_or()
                        .local_get(fl)
                        .i32_const(4)
                        .i32_and()
                        .i32_eqz()
                        .local_get(nd)
                        .local_get(ex)
                        .i32_add()
                        .i32_const(300)
                        .i32_gt_u()
                        .i32_and()
                        .i32_or()
                        .if_(BlockType::Empty);
                    s.local_get(tw)
                        .local_get(off)
                        .i64_extend_i32_u()
                        .i64_const(4)
                        .i64_shl()
                        .i64_const(14)
                        .i64_or()
                        .i64_store(mem(0, 3));
                    list(&mut s);
                    s.else_();
                    s.local_get(tw)
                        .local_get(off)
                        .i64_extend_i32_u()
                        .i64_const(4)
                        .i64_shl()
                        .i64_const(15)
                        .i64_or()
                        .i64_store(mem(0, 3));
                    s.end();
                }
                s.end();
                s.local_get(tw).i32_const(16).i32_add().local_set(tw);
            }
            advance(&mut s);
        }
        s.else_();
        {
            // true, false or null, and nothing else.
            s.i32_const(5)
                .i32_const(4)
                .local_get(c)
                .i32_const(b'f' as i32)
                .i32_eq()
                .select()
                .local_set(k);
            s.local_get(off)
                .local_get(k)
                .i32_add()
                .local_get(tlen)
                .i32_gt_u()
                .if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            let word = |w: &[u8; 4]| i32::from_le_bytes(*w);
            s.local_get(base)
                .local_get(off)
                .i32_add()
                .i32_load(mem(0, 0))
                .local_set(q);
            s.local_get(c).i32_const(b't' as i32).i32_eq();
            s.if_(BlockType::Result(ValType::I32));
            s.local_get(q).i32_const(word(b"true")).i32_eq();
            s.else_();
            s.local_get(c).i32_const(b'n' as i32).i32_eq();
            s.if_(BlockType::Result(ValType::I32));
            s.local_get(q).i32_const(word(b"null")).i32_eq();
            s.else_();
            s.local_get(c).i32_const(b'f' as i32).i32_eq();
            s.if_(BlockType::Result(ValType::I32));
            s.local_get(q)
                .i32_const(word(b"fals"))
                .i32_eq()
                .local_get(base)
                .local_get(off)
                .i32_add()
                .i32_load8_u(mem(4, 0))
                .i32_const(b'e' as i32)
                .i32_eq()
                .i32_and();
            s.else_();
            s.i32_const(0);
            s.end().end().end();
            s.i32_eqz().if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            s.local_get(off).local_get(k).i32_add().local_set(q);
            byte_at(&mut s, q, d);
            ends(&mut s, d);
            s.i32_eqz().if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            let (yes, no, null) =
                direct.map_or((1, 2, 0), |(tree, _)| (tree.yes, tree.no, tree.null));
            s.local_get(tw)
                .i64_const(yes)
                .i64_const(no)
                .i64_const(null)
                .local_get(c)
                .i32_const(b'f' as i32)
                .i32_eq()
                .select()
                .local_get(c)
                .i32_const(b't' as i32)
                .i32_eq()
                .select()
                .i64_store(mem(0, 3));
            s.local_get(tw).i32_const(8).i32_add().local_set(tw);
            advance(&mut s);
        }
        s.end().end().end();
    }
    s.loop_(BlockType::Empty);
    {
        // What follows a value: the end, or a comma or a closing bracket.
        s.local_get(sp).i32_eqz().if_(BlockType::Empty);
        {
            s.local_get(bits)
                .local_get(pp)
                .i64_load(mem(0, 3))
                .i64_or()
                .i64_eqz()
                .i32_eqz()
                .if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            if direct.is_some() {
                s.local_get(tbase).i64_load(mem(0, 3)).return_();
            } else {
                // The list moved down to just after the entries, and its length.
                s.local_get(tw)
                    .local_get(fx)
                    .local_get(top)
                    .local_get(fx)
                    .i32_sub()
                    .memory_copy(0, 0);
                s.local_get(tw)
                    .local_get(top)
                    .i32_add()
                    .local_get(fx)
                    .i32_sub()
                    .local_get(top)
                    .local_get(fx)
                    .i32_sub()
                    .i32_const(3)
                    .i32_shr_u()
                    .i64_extend_i32_u()
                    .i64_store(mem(0, 3));
                s.local_get(tw)
                    .local_get(tbase)
                    .i32_sub()
                    .local_get(top)
                    .i32_add()
                    .local_get(fx)
                    .i32_sub()
                    .i32_const(3)
                    .i32_shr_u()
                    .i32_const(1)
                    .i32_add()
                    .i64_extend_i32_u()
                    .return_();
            }
        }
        s.end();
        peek(&mut s, c);
        s.local_get(sc)
            .local_get(sp)
            .i32_const(1)
            .i32_sub()
            .i32_const(7)
            .i32_shl()
            .i32_add()
            .local_tee(scr)
            .i64_load(mem(24, 3))
            .i32_wrap_i64()
            .i32_const(255)
            .i32_and()
            .local_set(kind);
        s.local_get(c)
            .i32_const(b',' as i32)
            .i32_eq()
            .if_(BlockType::Empty);
        s.local_get(scr)
            .local_get(scr)
            .i64_load(mem(24, 3))
            .i64_const(1 << 16)
            .i64_add()
            .i64_store(mem(24, 3));
        advance(&mut s);
        peek(&mut s, c);
        s.local_get(kind)
            .i32_const(9)
            .i32_eq()
            .local_set(need_name)
            .br(2);
        s.else_();
        s.local_get(c)
            .i32_const(b'}' as i32)
            .i32_const(b']' as i32)
            .local_get(kind)
            .i32_const(9)
            .i32_eq()
            .select()
            .i32_eq()
            .if_(BlockType::Empty);
        close(&mut s, false);
        advance(&mut s);
        s.else_();
        fail(&mut s);
        s.end().end();
    }
    s.br(0);
    s.end().end();
    s.i64_const(-1);
    s.end();
    f
}

/// How many functions a module with arrays has for them, from
/// `ayu.array_alloc` on (those it does not call are left out at the end).
const ARRAY_FUNCTIONS: u32 = 10;

/// `ayu.bytes_json_unescape(bytes, from, to, text) -> len`: what the bytes
/// from `from` to `to` of a JSON string stand for, its escapes read, written
/// into the new string `text` (room for `to - from + 16` bytes: 16 are
/// copied at a time, and what an escape stands for is never longer than
/// it). It gives how many bytes that is, or `to - from` where an escape is
/// not one JSON has or is half a surrogate pair (a string with an escape is
/// always shorter). The bytes are UTF-8 already, and have no quote or byte
/// below a space but in an escape: the first pass saw to that.
fn bytes_json_unescape_function() -> Function {
    let ([bytes, from, to, text], mut l) = Locals::params();
    let [src, end, dst, start, m, c, h, low] = [(); 8].map(|()| l.i32());
    let [v, backslash] = [(); 2].map(|()| l.add(ValType::V128));
    let mut f = l.function();
    let mut s = f.instructions();
    let fail = |s: &mut InstructionSink<'_>| {
        s.local_get(to).local_get(from).i64_sub().return_();
    };
    // `src + n > end`, unsigned.
    let past = |s: &mut InstructionSink<'_>, n: i32| {
        s.local_get(src)
            .i32_const(n)
            .i32_add()
            .local_get(end)
            .i32_gt_u();
    };
    // The four hexadecimal digits at `src + at` into `into`, or fail.
    let hex4 = |s: &mut InstructionSink<'_>, at: u32, into: u32| {
        s.i32_const(0).local_set(into);
        for k in 0..4 {
            s.local_get(src).i32_load8_u(mem(at + k, 0)).local_tee(c);
            s.i32_const(48).i32_sub().local_tee(m);
            s.i32_const(10).i32_ge_u().if_(BlockType::Empty);
            {
                // A letter, either case: `c | 32` is the small one.
                s.local_get(c)
                    .i32_const(32)
                    .i32_or()
                    .i32_const(97)
                    .i32_sub()
                    .local_tee(m);
                s.i32_const(6).i32_ge_u().if_(BlockType::Empty);
                fail(s);
                s.end();
                s.local_get(m).i32_const(10).i32_add().local_set(m);
            }
            s.end();
            s.local_get(into)
                .i32_const(4)
                .i32_shl()
                .local_get(m)
                .i32_or()
                .local_set(into);
        }
    };
    // Stores `value` at `dst + at`.
    let put = |s: &mut InstructionSink<'_>, at: u32, value: &dyn Fn(&mut InstructionSink<'_>)| {
        s.local_get(dst);
        value(s);
        s.i32_store8(mem(at, 0));
    };
    s.local_get(bytes)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_tee(src)
        .local_get(to)
        .i32_wrap_i64()
        .i32_add()
        .local_set(end);
    s.local_get(src)
        .local_get(from)
        .i32_wrap_i64()
        .i32_add()
        .local_set(src);
    s.local_get(text)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_tee(dst)
        .local_set(start);
    s.i32_const(92).i8x16_splat().local_set(backslash);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    {
        // 16 bytes at a time, copied as they are up to a backslash.
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        {
            past(&mut s, 16);
            s.br_if(1);
            s.local_get(dst)
                .local_get(src)
                .v128_load(mem(0, 0))
                .local_tee(v)
                .v128_store(mem(0, 0));
            s.local_get(v)
                .local_get(backslash)
                .i8x16_eq()
                .i8x16_bitmask()
                .local_tee(m);
            s.i32_eqz().if_(BlockType::Empty);
            {
                s.local_get(src).i32_const(16).i32_add().local_set(src);
                s.local_get(dst).i32_const(16).i32_add().local_set(dst);
                s.br(1);
            }
            s.end();
            s.local_get(m).i32_ctz().local_set(m);
            s.local_get(src).local_get(m).i32_add().local_set(src);
            s.local_get(dst).local_get(m).i32_add().local_set(dst);
        }
        s.end().end();
        // At a backslash, or fewer than 16 bytes from the end.
        s.local_get(src).local_get(end).i32_ge_u().br_if(1);
        s.local_get(src).i32_load8_u(mem(0, 0)).local_tee(c);
        s.i32_const(92).i32_ne().if_(BlockType::Empty);
        {
            put(&mut s, 0, &|s| {
                s.local_get(c);
            });
            s.local_get(src).i32_const(1).i32_add().local_set(src);
            s.local_get(dst).i32_const(1).i32_add().local_set(dst);
            s.br(1);
        }
        s.end();
        past(&mut s, 2);
        s.if_(BlockType::Empty);
        fail(&mut s);
        s.end();
        s.local_get(src).i32_load8_u(mem(1, 0)).local_tee(c);
        s.i32_const(117).i32_eq().if_(BlockType::Empty);
        {
            past(&mut s, 6);
            s.if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            hex4(&mut s, 2, h);
            // Half a surrogate pair: the first half, and then the second.
            s.local_get(h)
                .i32_const(0xD800)
                .i32_sub()
                .i32_const(0x800)
                .i32_lt_u()
                .if_(BlockType::Empty);
            {
                s.local_get(h).i32_const(0xDC00).i32_ge_u();
                past(&mut s, 12);
                s.i32_or();
                s.local_get(src)
                    .i32_load8_u(mem(6, 0))
                    .i32_const(92)
                    .i32_ne()
                    .i32_or();
                s.local_get(src)
                    .i32_load8_u(mem(7, 0))
                    .i32_const(117)
                    .i32_ne()
                    .i32_or();
                s.if_(BlockType::Empty);
                fail(&mut s);
                s.end();
                hex4(&mut s, 8, low);
                s.local_get(low)
                    .i32_const(0xDC00)
                    .i32_sub()
                    .local_tee(low)
                    .i32_const(0x400)
                    .i32_ge_u()
                    .if_(BlockType::Empty);
                fail(&mut s);
                s.end();
                s.local_get(h)
                    .i32_const(0xD800)
                    .i32_sub()
                    .i32_const(10)
                    .i32_shl()
                    .local_get(low)
                    .i32_add()
                    .i32_const(0x10000)
                    .i32_add()
                    .local_set(h);
                s.local_get(src).i32_const(12).i32_add().local_set(src);
            }
            s.else_();
            s.local_get(src).i32_const(6).i32_add().local_set(src);
            s.end();
            // The character `h` in UTF-8.
            let cont = |shift: i32| {
                move |s: &mut InstructionSink<'_>| {
                    s.local_get(h);
                    if shift > 0 {
                        s.i32_const(shift).i32_shr_u();
                    }
                    s.i32_const(63).i32_and().i32_const(128).i32_or();
                }
            };
            s.local_get(h)
                .i32_const(0x80)
                .i32_lt_u()
                .if_(BlockType::Empty);
            {
                put(&mut s, 0, &|s| {
                    s.local_get(h);
                });
                s.local_get(dst).i32_const(1).i32_add().local_set(dst);
            }
            s.else_();
            s.local_get(h)
                .i32_const(0x800)
                .i32_lt_u()
                .if_(BlockType::Empty);
            {
                put(&mut s, 0, &|s| {
                    s.local_get(h)
                        .i32_const(6)
                        .i32_shr_u()
                        .i32_const(0xC0)
                        .i32_or();
                });
                put(&mut s, 1, &cont(0));
                s.local_get(dst).i32_const(2).i32_add().local_set(dst);
            }
            s.else_();
            s.local_get(h)
                .i32_const(0x10000)
                .i32_lt_u()
                .if_(BlockType::Empty);
            {
                put(&mut s, 0, &|s| {
                    s.local_get(h)
                        .i32_const(12)
                        .i32_shr_u()
                        .i32_const(0xE0)
                        .i32_or();
                });
                put(&mut s, 1, &cont(6));
                put(&mut s, 2, &cont(0));
                s.local_get(dst).i32_const(3).i32_add().local_set(dst);
            }
            s.else_();
            {
                put(&mut s, 0, &|s| {
                    s.local_get(h)
                        .i32_const(18)
                        .i32_shr_u()
                        .i32_const(0xF0)
                        .i32_or();
                });
                put(&mut s, 1, &cont(12));
                put(&mut s, 2, &cont(6));
                put(&mut s, 3, &cont(0));
                s.local_get(dst).i32_const(4).i32_add().local_set(dst);
            }
            s.end().end().end();
        }
        s.else_();
        {
            // One letter: what it stands for into `h`, or fail.
            s.i32_const(-1).local_set(h);
            for (letter, byte) in [(98, 8), (102, 12), (110, 10), (114, 13), (116, 9)] {
                s.local_get(c)
                    .i32_const(letter)
                    .i32_eq()
                    .if_(BlockType::Empty);
                s.i32_const(byte).local_set(h);
                s.end();
            }
            s.local_get(c).i32_const(34).i32_eq();
            s.local_get(c).i32_const(92).i32_eq().i32_or();
            s.local_get(c).i32_const(47).i32_eq().i32_or();
            s.if_(BlockType::Empty);
            s.local_get(c).local_set(h);
            s.end();
            s.local_get(h).i32_const(0).i32_lt_s().if_(BlockType::Empty);
            fail(&mut s);
            s.end();
            put(&mut s, 0, &|s| {
                s.local_get(h);
            });
            s.local_get(dst).i32_const(1).i32_add().local_set(dst);
            s.local_get(src).i32_const(2).i32_add().local_set(src);
        }
        s.end();
        s.br(0);
    }
    s.end().end();
    s.local_get(dst)
        .local_get(start)
        .i32_sub()
        .i64_extend_i32_u();
    s.end();
    f
}

/// What ends a run of plain bytes in a JSON text: a quote, a backslash, and
/// a byte below a space.
const TEXT_ENDS: [i64; 3] = [34, 92, 32];

/// `ayu.bytes_scan(bytes, from, x, y, lo, hi) -> index`: the first byte at
/// or after `from` that is `x` or `y`, or below `lo`, or `hi` or above; the
/// length where there is none (and for a `from` past the end; a negative
/// one starts at 0).
///
/// With `text`, `ayu.bytes_scan_text(bytes, from, hi)`: the same for what ends
/// a run of plain bytes in a JSON text, `TEXT_ENDS` as `x`, `y` and `lo`, and
/// an `hi` above `lo`, to 256. It is called for each string, most of them
/// short, and has nothing to ask of its bounds first.
fn bytes_scan_function(text: bool) -> Function {
    let (bytes, from, [x, y, lo], hi, mut l) = if text {
        let ([bytes, from, hi], mut l) = Locals::params();
        (bytes, from, [(); 3].map(|()| l.i64()), hi, l)
    } else {
        let ([bytes, from, x, y, lo, hi], l) = Locals::params();
        (bytes, from, [x, y, lo], hi, l)
    };
    let i = l.i32();
    let len = l.i32();
    let c = l.i32();
    let [vx, vy, vlo, vhi, block, found, next] = [(); 7].map(|()| l.add(ValType::V128));
    let mut f = l.function();
    let mut s = f.instructions();
    let is_byte = |s: &mut InstructionSink<'_>, v: u32| {
        s.local_get(v).i64_const(256).i64_lt_u();
    };
    if text {
        for (v, known) in [x, y, lo].into_iter().zip(TEXT_ENDS) {
            s.i64_const(known).local_set(v);
        }
    }
    s.local_get(bytes).i32_load(mem(ARR_LEN, 2)).local_set(len);
    // i = from, kept within 0..=len
    s.local_get(from).i64_const(0).i64_lt_s();
    s.if_(BlockType::Empty);
    s.i64_const(0).local_set(from);
    s.end();
    s.local_get(from)
        .local_get(len)
        .i64_extend_i32_u()
        .i64_ge_s();
    s.if_(BlockType::Empty);
    s.local_get(len).i64_extend_i32_u().return_();
    s.end();
    s.local_get(from).i32_wrap_i64().local_set(i);
    if !text {
        // The bounds as far as a byte can tell them apart: lo in 0..=256 and
        // hi in 0..=256.
        for (v, bound, below) in [
            (lo, 0, true),
            (lo, 256, false),
            (hi, 0, true),
            (hi, 256, false),
        ] {
            s.local_get(v).i64_const(bound);
            if below {
                s.i64_lt_s();
            } else {
                s.i64_gt_s();
            }
            s.if_(BlockType::Empty);
            s.i64_const(bound).local_set(v);
            s.end();
        }
    }
    // 16 bytes at a time, where the bounds leave a byte that is neither
    // below `lo` nor `hi` or above (if none is, the first byte is found).
    if text {
        s.block(BlockType::Empty);
    } else {
        s.local_get(lo).i64_const(255).i64_le_s();
        s.local_get(hi).i64_const(1).i64_ge_s().i32_and();
        s.if_(BlockType::Empty);
    }
    {
        if !text {
            // An `x` or a `y` that no byte is takes the other's place; if
            // neither is a byte, a byte the bounds find anyway does, and if
            // there is none of those either, nothing is found.
            is_byte(&mut s, x);
            s.i32_eqz();
            s.if_(BlockType::Empty);
            s.local_get(y).local_set(x);
            is_byte(&mut s, x);
            s.i32_eqz();
            s.if_(BlockType::Empty);
            s.local_get(hi).i64_const(255).i64_le_s();
            s.if_(BlockType::Empty);
            s.i64_const(255).local_set(x);
            s.else_();
            s.local_get(lo).i64_const(1).i64_ge_s();
            s.if_(BlockType::Empty);
            s.i64_const(0).local_set(x);
            s.else_();
            s.local_get(len).i64_extend_i32_u().return_();
            s.end();
            s.end();
            s.end();
            s.end();
            is_byte(&mut s, y);
            s.i32_eqz();
            s.if_(BlockType::Empty);
            s.local_get(x).local_set(y);
            s.end();
        }
        // With `text`, `lo` is taken off a byte before it is compared: one
        // below `lo` wraps round to above any `hi`, so one comparison does
        // for both bounds.
        let top = if text { 1 + TEXT_ENDS[2] as i32 } else { 1 };
        for (v, from, less) in [(vx, x, 0), (vy, y, 0), (vlo, lo, 0), (vhi, hi, top)] {
            s.local_get(from)
                .i32_wrap_i64()
                .i32_const(less)
                .i32_sub()
                .i8x16_splat()
                .local_set(v);
        }
        // Which of the 16 bytes at `i + at` are looked for: against x and y,
        // then against the bounds.
        let looked_for = |s: &mut InstructionSink<'_>, at: u32| {
            s.local_get(bytes)
                .local_get(i)
                .i32_add()
                .v128_load(mem(ARR_SLOTS + at, 0))
                .local_set(block);
            s.local_get(block).local_get(vx).i8x16_eq();
            s.local_get(block).local_get(vy).i8x16_eq().v128_or();
            if text {
                s.local_get(block).local_get(vlo).i8x16_sub();
            } else {
                s.local_get(block).local_get(vlo).i8x16_lt_u().v128_or();
                s.local_get(block);
            }
            s.local_get(vhi).i8x16_gt_u().v128_or();
        };
        // Whether there is one is asked first: that takes fewer instructions
        // than where it is, which only the last block has to say.
        let return_first = |s: &mut InstructionSink<'_>, found: u32, at: i32| {
            s.local_get(i)
                .local_get(found)
                .i8x16_bitmask()
                .i32_ctz()
                .i32_add();
            if at > 0 {
                s.i32_const(at).i32_add();
            }
            s.i64_extend_i32_u().return_();
        };
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(i)
            .i32_const(16)
            .i32_add()
            .local_get(len)
            .i32_gt_u()
            .br_if(1);
        looked_for(&mut s, 0);
        s.local_tee(found).v128_any_true();
        s.if_(BlockType::Empty);
        return_first(&mut s, found, 0);
        s.end();
        s.local_get(i).i32_const(16).i32_add().local_set(i);
        // Two blocks at a time after the first: most strings end in it.
        s.loop_(BlockType::Empty);
        s.local_get(i)
            .i32_const(32)
            .i32_add()
            .local_get(len)
            .i32_le_u();
        s.if_(BlockType::Empty);
        looked_for(&mut s, 0);
        s.local_set(found);
        looked_for(&mut s, 16);
        s.local_tee(next).local_get(found).v128_or().v128_any_true();
        s.if_(BlockType::Empty);
        s.local_get(found).v128_any_true();
        s.if_(BlockType::Empty);
        return_first(&mut s, found, 0);
        s.end();
        return_first(&mut s, next, 16);
        s.end();
        s.local_get(i).i32_const(32).i32_add().local_set(i);
        s.br(1).end().end();
        s.br(0).end().end();
    }
    s.end();
    // The bytes that are left, one at a time.
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(i).local_get(len).i32_ge_u().br_if(1);
    s.local_get(bytes)
        .local_get(i)
        .i32_add()
        .i32_load8_u(mem(ARR_SLOTS, 0))
        .local_set(c);
    for v in [x, y] {
        s.local_get(c)
            .i64_extend_i32_u()
            .local_get(v)
            .i64_eq()
            .br_if(1);
    }
    s.local_get(c)
        .i64_extend_i32_u()
        .local_get(lo)
        .i64_lt_s()
        .br_if(1);
    s.local_get(c)
        .i64_extend_i32_u()
        .local_get(hi)
        .i64_ge_s()
        .br_if(1);
    s.local_get(i).i32_const(1).i32_add().local_set(i);
    s.br(0).end().end();
    s.local_get(i).i64_extend_i32_u();
    s.end();
    f
}

/// The bytes that JSON and most text formats take as space between tokens:
/// a space, a tab, a line feed and a carriage return.
const SPACE_BYTES: [i32; 4] = [32, 9, 10, 13];

/// `ayu.bytes_mask(bytes, at, lo, hi) -> bits`: bit `k` is set where the byte
/// at `at + k` is `lo` to `hi`, for the 64 bytes from `at`; a place past the
/// end is not set, and an `at` outside the bytes gives 0. Where all 64 are
/// there, 16 at a time with vector instructions: a byte less `lo` (wrapping) is at most `hi - lo`
/// where it is between them, so one comparison does for both bounds. (`lo`
/// and `hi` are 0 to 255: of `hi - lo` only the low eight bits are kept.)
fn bytes_mask_function() -> Function {
    let ([bytes, at, lo, hi], mut l) = Locals::params();
    let [i, len, k, first, span] = [(); 5].map(|()| l.i32());
    let bits = l.i64();
    let [vfirst, vspan, weights] = [(); 3].map(|()| l.add(ValType::V128));
    let m = [(); 4].map(|()| l.add(ValType::V128));
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(bytes).i32_load(mem(ARR_LEN, 2)).local_set(len);
    // Outside the bytes (unsigned, so a negative `at` too), or no byte is
    // `lo` to `hi`.
    s.local_get(at)
        .local_get(len)
        .i64_extend_i32_u()
        .i64_ge_u()
        .local_get(lo)
        .local_get(hi)
        .i64_gt_s()
        .i32_or();
    s.if_(BlockType::Empty);
    s.i64_const(0).return_();
    s.end();
    s.local_get(at).i32_wrap_i64().local_set(i);
    s.local_get(lo)
        .i32_wrap_i64()
        .i32_const(255)
        .i32_and()
        .local_set(first);
    s.local_get(hi)
        .local_get(lo)
        .i64_sub()
        .i32_wrap_i64()
        .i32_const(255)
        .i32_and()
        .local_set(span);
    s.local_get(len)
        .local_get(i)
        .i32_sub()
        .i32_const(64)
        .i32_ge_u();
    s.if_(BlockType::Empty);
    s.local_get(first).i8x16_splat().local_set(vfirst);
    s.local_get(span).i8x16_splat().local_set(vspan);
    // Each lane that is in the range keeps its bit of `weights`, and the
    // lanes are added in pairs three times over, which leaves the 64 bits
    // in the low half (simdjson's `to_bitmask` on ARM, as
    // `bytes_json_places_function` has it): a bitmask of each 16 is twelve
    // instructions there.
    s.v128_const(i128::from_le_bytes(std::array::from_fn(|k| 1u8 << (k % 8))))
        .local_set(weights);
    for (part, &into) in m.iter().enumerate() {
        s.local_get(bytes)
            .local_get(i)
            .i32_add()
            .v128_load(mem(ARR_SLOTS + 16 * part as u32, 0))
            .local_get(vfirst)
            .i8x16_sub()
            .local_get(vspan)
            .i8x16_le_u()
            .local_get(weights)
            .v128_and()
            .local_set(into);
    }
    // The bytes of each lane pair of `a` then of `b`, added.
    let pairs = |s: &mut InstructionSink<'_>, a: u32, b: u32| {
        s.local_get(a)
            .local_get(b)
            .i8x16_shuffle(std::array::from_fn(|k| 2 * k as u8));
        s.local_get(a)
            .local_get(b)
            .i8x16_shuffle(std::array::from_fn(|k| 2 * k as u8 + 1));
        s.i8x16_add();
    };
    pairs(&mut s, m[0], m[1]);
    s.local_set(m[0]);
    pairs(&mut s, m[2], m[3]);
    s.local_set(m[2]);
    pairs(&mut s, m[0], m[2]);
    s.local_set(m[0]);
    pairs(&mut s, m[0], m[0]);
    s.i64x2_extract_lane(0).return_();
    s.end();
    // Fewer than 64 are left: one at a time.
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(i)
        .local_get(k)
        .i32_add()
        .local_get(len)
        .i32_ge_u()
        .br_if(1);
    s.local_get(bits);
    s.local_get(bytes)
        .local_get(i)
        .i32_add()
        .local_get(k)
        .i32_add()
        .i32_load8_u(mem(ARR_SLOTS, 0))
        .local_get(first)
        .i32_sub()
        .i32_const(255)
        .i32_and()
        .local_get(span)
        .i32_le_u()
        .i64_extend_i32_u()
        .local_get(k)
        .i64_extend_i32_u()
        .i64_shl()
        .i64_or()
        .local_set(bits);
    s.local_get(k).i32_const(1).i32_add().local_set(k);
    s.br(0).end().end();
    s.local_get(bits);
    s.end();
    f
}

/// `ayu.bytes_skip_space(bytes, from) -> index`: the first byte at or after
/// `from` that is not one of [`SPACE_BYTES`]; the length where there is none
/// (and for a `from` past the end; a negative one starts at 0). Sixteen bytes
/// at a time, as `ayu.bytes_scan` goes, then the last ones one at a time.
fn bytes_skip_space_function() -> Function {
    let ([bytes, from], mut l) = Locals::params();
    let i = l.i32();
    let len = l.i32();
    let c = l.i32();
    let bits = l.i32();
    let table = l.add(ValType::V128);
    let low = l.add(ValType::V128);
    let block = l.add(ValType::V128);
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(bytes).i32_load(mem(ARR_LEN, 2)).local_set(len);
    s.local_get(from).i64_const(0).i64_lt_s();
    s.if_(BlockType::Empty);
    s.i64_const(0).local_set(from);
    s.end();
    s.local_get(from)
        .local_get(len)
        .i64_extend_i32_u()
        .i64_ge_s();
    s.if_(BlockType::Empty);
    s.local_get(len).i64_extend_i32_u().return_();
    s.end();
    s.local_get(from).i32_wrap_i64().local_set(i);
    // Each of the four has a low half byte of its own, so one comparison
    // tells them all: a byte is a space where it is what the table has for
    // its low half. (The other places hold 0, which is the low half of no
    // place but the first.) The way is simdjson's (Geoff Langdale and Daniel
    // Lemire, github.com/simdjson/simdjson, Apache 2.0 or MIT); no code of
    // it is copied.
    let mut places = [0u8; 16];
    for byte in SPACE_BYTES {
        places[(byte & 15) as usize] = byte as u8;
    }
    s.v128_const(i128::from_le_bytes(places)).local_set(table);
    s.i32_const(15).i8x16_splat().local_set(low);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(i)
        .i32_const(16)
        .i32_add()
        .local_get(len)
        .i32_gt_u()
        .br_if(1);
    // A lane is set where its byte is a space; the first unset one is the
    // byte found.
    s.local_get(table);
    s.local_get(bytes)
        .local_get(i)
        .i32_add()
        .v128_load(mem(ARR_SLOTS, 0))
        .local_tee(block)
        .local_get(low)
        .v128_and()
        .i8x16_swizzle()
        .local_get(block)
        .i8x16_eq();
    s.i8x16_bitmask()
        .i32_const(0xffff)
        .i32_xor()
        .local_tee(bits);
    s.if_(BlockType::Empty);
    s.local_get(i)
        .local_get(bits)
        .i32_ctz()
        .i32_add()
        .i64_extend_i32_u()
        .return_();
    s.end();
    s.local_get(i).i32_const(16).i32_add().local_set(i);
    s.br(0).end().end();
    // The bytes that are left, one at a time.
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(i).local_get(len).i32_ge_u().br_if(1);
    s.local_get(bytes)
        .local_get(i)
        .i32_add()
        .i32_load8_u(mem(ARR_SLOTS, 0))
        .local_set(c);
    // Not a space: found.
    for (n, byte) in SPACE_BYTES.into_iter().enumerate() {
        s.local_get(c).i32_const(byte).i32_eq();
        if n > 0 {
            s.i32_or();
        }
    }
    s.i32_eqz().br_if(1);
    s.local_get(i).i32_const(1).i32_add().local_set(i);
    s.br(0).end().end();
    s.local_get(i).i64_extend_i32_u();
    s.end();
    f
}

/// What two bytes in a row can have wrong in UTF-8, a bit each: the tables
/// of Keiser and Lemire's algorithm (see `bytes_utf8_function`).
mod utf8_wrong {
    /// A first byte, and no byte to follow it.
    const SHORT: u8 = 1;
    /// ASCII, and a byte that only follows one.
    const LONG: u8 = 1 << 1;
    /// Three bytes for what two hold.
    const OVERLONG_3: u8 = 1 << 2;
    /// Beyond U+10FFFF: F4 and 90 or above, or F5 and above.
    const LARGE: u8 = 1 << 3;
    const SURROGATE: u8 = 1 << 4;
    /// Two bytes for what one holds.
    const OVERLONG_2: u8 = 1 << 5;
    /// Beyond U+10FFFF (F5 and above, with 80 to 8F), or four bytes for what
    /// three hold.
    const LARGE_OR_OVERLONG_4: u8 = 1 << 6;
    /// Two bytes that only follow: wrong, unless they are the third or the
    /// fourth of a character, which the bytes before tell.
    const FOLLOW: u8 = 1 << 7;
    /// What the low half of the first byte says nothing of.
    const ANY: u8 = SHORT | LONG | FOLLOW;
    const BIG: u8 = ANY | LARGE | LARGE_OR_OVERLONG_4;

    /// By the high half of the first byte of the two.
    pub const FIRST_HIGH: [u8; 16] = [
        LONG,
        LONG,
        LONG,
        LONG,
        LONG,
        LONG,
        LONG,
        LONG,
        FOLLOW,
        FOLLOW,
        FOLLOW,
        FOLLOW,
        SHORT | OVERLONG_2,
        SHORT,
        SHORT | OVERLONG_3 | SURROGATE,
        SHORT | LARGE | LARGE_OR_OVERLONG_4,
    ];
    /// By its low half.
    pub const FIRST_LOW: [u8; 16] = [
        ANY | OVERLONG_3 | OVERLONG_2 | LARGE_OR_OVERLONG_4,
        ANY | OVERLONG_2,
        ANY,
        ANY,
        ANY | LARGE,
        BIG,
        BIG,
        BIG,
        BIG,
        BIG,
        BIG,
        BIG,
        BIG,
        BIG | SURROGATE,
        BIG,
        BIG,
    ];
    /// By the high half of the second.
    pub const SECOND_HIGH: [u8; 16] = [
        SHORT,
        SHORT,
        SHORT,
        SHORT,
        SHORT,
        SHORT,
        SHORT,
        SHORT,
        LONG | OVERLONG_2 | FOLLOW | OVERLONG_3 | LARGE_OR_OVERLONG_4,
        LONG | OVERLONG_2 | FOLLOW | OVERLONG_3 | LARGE,
        LONG | OVERLONG_2 | FOLLOW | SURROGATE | LARGE,
        LONG | OVERLONG_2 | FOLLOW | SURROGATE | LARGE,
        SHORT,
        SHORT,
        SHORT,
        SHORT,
    ];
}

/// `ayu.bytes_utf8(bytes, from, to) -> bool`: whether bytes `from` to `to`
/// (not included) are UTF-8 by themselves; false unless
/// `0 <= from <= to <= len`.
///
/// Sixteen bytes at a time, by the algorithm of John Keiser and Daniel
/// Lemire, "Validating UTF-8 In Less Than One Instruction Per Byte" (2020,
/// <https://arxiv.org/abs/2010.03090>). The algorithm and its tables are
/// theirs, as in simdjson (github.com/simdjson/simdjson, Apache 2.0 or MIT);
/// no code of it is copied. Each byte and the one before it index
/// three tables ([`utf8_wrong`]), and what all three agree on is wrong; a
/// byte that must be the third or the fourth of a character is known by the
/// bytes two and three before it.
fn bytes_utf8_function() -> Function {
    let ([bytes, from, to], mut l) = Locals::params();
    // Addresses: the next byte to look at, and the end.
    let i = l.i32();
    let end = l.i32();
    let last = l.i32();
    let [v, prev, before, wrong] = [(); 4].map(|()| l.add(ValType::V128));
    let mut f = l.function();
    let mut s = f.instructions();
    let table = |s: &mut InstructionSink<'_>, t: [u8; 16]| {
        s.v128_const(i128::from_le_bytes(t));
    };
    // The bytes `n` before each of `v`'s.
    let back = |s: &mut InstructionSink<'_>, n: u8| {
        s.local_get(prev)
            .local_get(v)
            .i8x16_shuffle(std::array::from_fn(|k| 16 - n + k as u8));
    };
    s.local_get(from).i64_const(0).i64_lt_s();
    s.local_get(from).local_get(to).i64_gt_s().i32_or();
    s.local_get(to)
        .local_get(bytes)
        .i64_load32_u(mem(ARR_LEN, 2))
        .i64_gt_s()
        .i32_or();
    s.if_(BlockType::Empty);
    s.i32_const(0).return_();
    s.end();
    for (at, index) in [(i, from), (end, to)] {
        s.local_get(bytes)
            .i32_const(ARR_SLOTS as i32)
            .i32_add()
            .local_get(index)
            .i32_wrap_i64()
            .i32_add()
            .local_set(at);
    }
    // The checks of the 16 bytes in `v` after the 16 in `prev`. Nothing
    // is wrong in 16 bytes of ASCII after 16 of ASCII (a top bit tells).
    let check = |s: &mut InstructionSink<'_>| {
        s.local_get(v).local_get(prev).v128_or();
        table(s, [0x80; 16]);
        s.v128_and().v128_any_true();
        s.if_(BlockType::Empty);
        {
            back(s, 1);
            s.local_set(before);
            table(s, utf8_wrong::FIRST_HIGH);
            s.local_get(before)
                .i32_const(4)
                .i8x16_shr_u()
                .i8x16_swizzle();
            table(s, utf8_wrong::FIRST_LOW);
            s.local_get(before);
            table(s, [15; 16]);
            s.v128_and().i8x16_swizzle().v128_and();
            table(s, utf8_wrong::SECOND_HIGH);
            s.local_get(v).i32_const(4).i8x16_shr_u().i8x16_swizzle();
            s.v128_and();
            // The top bit where the byte two before is E0 or above, or the one
            // three before F0 or above: there, and only there, two bytes in a
            // row that only follow are right.
            back(s, 2);
            table(s, [0xe0 - 0x80; 16]);
            s.i8x16_sub_sat_u();
            back(s, 3);
            table(s, [0xf0 - 0x80; 16]);
            s.i8x16_sub_sat_u().v128_or();
            table(s, [0x80; 16]);
            s.v128_and().v128_xor();
            s.local_get(wrong).v128_or().local_set(wrong);
        }
        s.end();
        s.local_get(v).local_set(prev);
    };
    s.loop_(BlockType::Empty);
    // 64 bytes at a time while there are 64, all skipped where they are
    // ASCII after ASCII.
    s.block(BlockType::Empty);
    {
        s.local_get(end)
            .local_get(i)
            .i32_sub()
            .i32_const(64)
            .i32_lt_u()
            .br_if(0);
        s.local_get(prev);
        for k in 0..4 {
            s.local_get(i).v128_load(mem(16 * k, 0)).v128_or();
        }
        table(&mut s, [0x80; 16]);
        s.v128_and().v128_any_true();
        s.if_(BlockType::Empty);
        for k in 0..4 {
            s.local_get(i).v128_load(mem(16 * k, 0)).local_set(v);
            check(&mut s);
        }
        s.else_();
        s.local_get(i).v128_load(mem(48, 0)).local_set(prev);
        s.end();
        s.local_get(i).i32_const(64).i32_add().local_set(i);
        s.br(1);
    }
    s.end();
    s.local_get(end)
        .local_get(i)
        .i32_sub()
        .i32_const(16)
        .i32_lt_u()
        .local_tee(last);
    s.if_(BlockType::Result(ValType::V128));
    // The bytes that are left, 0 to 15 of them, then zeros, which a
    // character cut short does not go on with. They are taken from the 16
    // that end with them, which are in memory whatever is left: an index
    // past the 16 gives a zero.
    s.local_get(end)
        .i32_const(16)
        .i32_sub()
        .v128_load(mem(0, 0));
    table(&mut s, std::array::from_fn(|k| k as u8));
    s.i32_const(16)
        .local_get(end)
        .local_get(i)
        .i32_sub()
        .i32_sub()
        .i8x16_splat()
        .i8x16_add()
        .i8x16_swizzle();
    s.else_();
    s.local_get(i).v128_load(mem(0, 0));
    s.end();
    s.local_set(v);
    check(&mut s);
    s.local_get(i).i32_const(16).i32_add().local_set(i);
    s.local_get(last).i32_eqz().br_if(0);
    s.end();
    s.local_get(wrong).v128_any_true().i32_eqz();
    s.end();
    f
}

/// `ayu.bytes_json_places(text, out, packed) -> count`: simdjson's first pass, 64
/// bytes a round. It writes into the room of the bytes `out` the places of
/// the JSON text `text`, four bytes each, lowest first: each structural
/// byte (`{ } [ ] : ,`) and quote outside a string, each closing quote, and
/// the first byte of each number or word. Each is the offset in the low 31
/// bits, and bit 31 is set on a closing quote whose string has a backslash.
/// It gives how many there are, or -1 where a string has a byte below a
/// space or a backslash before what is no escape of JSON's (a surrogate
/// without its other half too). `out` has room for `4 * len + 268` bytes (it writes up to seven
/// places past the last).
///
/// In packed mode each nonempty block stores two 64-bit masks and a byte
/// offset at a stride of 24 bytes. A zero mask ends the stream. Reserve
/// space for all blocks and a terminator. The count still counts places.
///
/// The algorithm is Geoff Langdale and Daniel Lemire's, "Parsing Gigabytes
/// of JSON per Second" (2019, <https://arxiv.org/abs/1902.08318>), as in
/// simdjson (github.com/simdjson/simdjson, Apache 2.0 or MIT); no code of it
/// is copied. Which strings have a backslash is found by a segmented OR of
/// its own, without a loop over the quotes.
fn bytes_json_places_function() -> Function {
    let ([text, out, packed], mut l) = Locals::params();
    let [base, end, p, w, start, block_w, start_p] = [(); 7].map(|()| l.i32());
    let [quote, bs, structural, notother, ctrl] = [(); 5].map(|()| l.i64());
    let [prev_escaped, prev_in, prev_other, carry_bs] = [(); 4].map(|()| l.i64());
    let [x, y, inside, all, flagged, links, bs_all] = [(); 7].map(|()| l.i64());
    let vs = [(); 4].map(|()| l.add(ValType::V128));
    let sv = [(); 4].map(|()| l.add(ValType::V128));
    let qv = [(); 4].map(|()| l.add(ValType::V128));
    let nv = [(); 4].map(|()| l.add(ValType::V128));
    let weights = l.add(ValType::V128);
    let total = l.i64();
    let esc = l.i64();
    let [at, c, hv, paired] = [(); 4].map(|()| l.i32());
    let mut f = l.function();
    let mut s = f.instructions();
    let splat = |s: &mut InstructionSink<'_>, b: u8| {
        s.v128_const(i128::from_le_bytes([b; 16]));
    };
    // The text is not JSON where `cond` leaves a true.
    let fail_if = |s: &mut InstructionSink<'_>, cond: &dyn Fn(&mut InstructionSink<'_>)| {
        cond(s);
        s.if_(BlockType::Empty).i64_const(-1).return_().end();
    };
    // The four hex digits from `from + skip` as a number in `into`; the
    // text is not JSON where they are not all there.
    let hex4 = |s: &mut InstructionSink<'_>, from: u32, skip: u32, into: u32| {
        s.local_get(end)
            .local_get(from)
            .i32_sub()
            .i32_const(skip as i32 + 4)
            .i32_lt_s()
            .if_(BlockType::Empty)
            .i64_const(-1)
            .return_()
            .end();
        s.i32_const(0).local_set(into);
        for k in 0..4 {
            // A digit; or a letter, made small, from `a` to `f`.
            s.local_get(from)
                .i32_load8_u(mem(skip + k, 0))
                .local_tee(c)
                .i32_const(i32::from(b'0'))
                .i32_sub()
                .i32_const(10)
                .i32_lt_u()
                .if_(BlockType::Result(ValType::I32));
            s.local_get(c).i32_const(i32::from(b'0')).i32_sub();
            s.else_();
            s.local_get(c)
                .i32_const(32)
                .i32_or()
                .i32_const(i32::from(b'a'))
                .i32_sub()
                .local_tee(c)
                .i32_const(6)
                .i32_ge_u()
                .if_(BlockType::Empty)
                .i64_const(-1)
                .return_()
                .end();
            s.local_get(c).i32_const(10).i32_add();
            s.end();
            s.local_get(into)
                .i32_const(4)
                .i32_shl()
                .i32_or()
                .local_set(into);
        }
    };
    s.local_get(text)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_tee(base)
        .local_tee(p)
        .local_get(text)
        .i32_load(mem(ARR_LEN, 2))
        .i32_add()
        .local_set(end);
    s.local_get(out)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_tee(w)
        .local_set(start);
    // Each lane's bit in its byte of a mask: masks of four vectors, each
    // and-ed with it, are added in pairs three times over (simdjson's
    // `to_bitmask` on ARM), in place of a bitmask of each, which is twelve
    // instructions there.
    s.v128_const(i128::from_le_bytes(std::array::from_fn(|k| 1u8 << (k % 8))))
        .local_set(weights);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(p).local_get(end).i32_ge_u().br_if(1);
    // A whole block, or the last bytes and then spaces.
    s.local_get(end)
        .local_get(p)
        .i32_sub()
        .i32_const(64)
        .i32_ge_s()
        .if_(BlockType::Empty);
    for (k, &v) in vs.iter().enumerate() {
        s.local_get(p)
            .v128_load(mem(16 * k as u64 as u32, 0))
            .local_set(v);
    }
    s.else_();
    for (k, &v) in vs.iter().enumerate() {
        let at = 16 * k as i32;
        // 16 bytes, or those that are left and then spaces.
        s.local_get(end)
            .local_get(p)
            .i32_sub()
            .i32_const(at + 16)
            .i32_ge_s();
        s.if_(BlockType::Result(ValType::V128));
        s.local_get(p).v128_load(mem(at as u32, 0));
        s.else_();
        s.local_get(end)
            .local_get(p)
            .i32_sub()
            .i32_const(at)
            .i32_gt_s();
        s.if_(BlockType::Result(ValType::V128));
        {
            // The last 16 bytes of the text, moved down so that those from
            // `p + at` come first, then the bytes past the end as spaces.
            s.local_get(end)
                .i32_const(16)
                .i32_sub()
                .v128_load(mem(0, 0));
            s.v128_const(i128::from_le_bytes(std::array::from_fn(|k| k as u8)));
            s.i32_const(16 + at)
                .local_get(end)
                .local_get(p)
                .i32_sub()
                .i32_sub()
                .i8x16_splat()
                .i8x16_add()
                .i8x16_swizzle();
            s.local_tee(v);
            splat(&mut s, b' ');
            s.v128_const(i128::from_le_bytes(std::array::from_fn(|k| k as u8)));
            s.local_get(end)
                .local_get(p)
                .i32_sub()
                .i32_const(at)
                .i32_sub()
                .i8x16_splat()
                .i8x16_lt_u();
            // v where the lane is before the end, else a space
            s.v128_bitselect();
        }
        s.else_();
        splat(&mut s, b' ');
        s.end();
        s.end();
        s.local_set(v);
    }
    s.end();
    // Each byte's class (simdjson's `classify` on ARM, made again): a
    // structural byte is the one entry of `OPS` that `(v + 3) >> 4` picks
    // which equals it, and a space is ' ' or the one of tab, line feed and
    // return `SPACES` has at its own value (a lookup past 15 gives 0).
    // `notother` gets the structural bytes and the quotes after the masks
    // are made (below).
    const OPS: [u8; 16] = [
        128, 0, b',', b':', 0, b'[', b']', b'{', b'}', 0, 0, 0, 0, 0, 0, 0,
    ];
    const SPACES: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 255, 0, 0];
    for (k, &v) in vs.iter().enumerate() {
        s.local_get(v);
        s.v128_const(i128::from_le_bytes(OPS)).local_get(v);
        splat(&mut s, 3);
        s.i8x16_add().i32_const(4).i8x16_shr_u().i8x16_swizzle();
        s.i8x16_eq().local_get(weights).v128_and().local_set(sv[k]);
        s.local_get(v);
        splat(&mut s, b'"');
        s.i8x16_eq().local_get(weights).v128_and().local_set(qv[k]);
        s.local_get(v);
        splat(&mut s, b' ');
        s.i8x16_eq();
        s.v128_const(i128::from_le_bytes(SPACES))
            .local_get(v)
            .i8x16_swizzle()
            .v128_or()
            .local_get(weights)
            .v128_and()
            .local_set(nv[k]);
    }
    // The bytes of each lane pair of `a` then of `b`, added.
    let pairs = |s: &mut InstructionSink<'_>, a: u32, b: u32| {
        s.local_get(a)
            .local_get(b)
            .i8x16_shuffle(std::array::from_fn(|k| 2 * k as u8));
        s.local_get(a)
            .local_get(b)
            .i8x16_shuffle(std::array::from_fn(|k| 2 * k as u8 + 1));
        s.i8x16_add();
    };
    for (m, into) in [(sv, structural), (qv, quote), (nv, notother)] {
        pairs(&mut s, m[0], m[1]);
        s.local_set(m[0]);
        pairs(&mut s, m[2], m[3]);
        s.local_set(m[2]);
        pairs(&mut s, m[0], m[2]);
        s.local_set(m[0]);
        pairs(&mut s, m[0], m[0]);
        s.i64x2_extract_lane(0).local_set(into);
    }
    s.local_get(notother)
        .local_get(structural)
        .i64_or()
        .local_get(quote)
        .i64_or()
        .local_set(notother);
    // Backslashes, and bytes below a space (line ends and tabs, in most
    // texts), the same way.
    for (byte, into) in [(b'\\', bs), (b' ', ctrl)] {
        for (k, &v) in vs.iter().enumerate() {
            s.local_get(v);
            splat(&mut s, byte);
            if byte == b' ' {
                s.i8x16_lt_u();
            } else {
                s.i8x16_eq();
            }
            s.local_get(weights).v128_and().local_set(sv[k]);
        }
        pairs(&mut s, sv[0], sv[1]);
        s.local_set(sv[0]);
        pairs(&mut s, sv[2], sv[3]);
        s.local_set(sv[2]);
        pairs(&mut s, sv[0], sv[2]);
        s.local_set(sv[0]);
        pairs(&mut s, sv[0], sv[0]);
        s.i64x2_extract_lane(0).local_set(into);
    }
    s.local_get(bs).local_set(bs_all);
    // The quotes a backslash escapes are not quotes (simdjson's
    // `find_escaped`): an odd run of backslashes escapes the byte after it.
    const EVEN: i64 = 0x5555_5555_5555_5555;
    s.local_get(bs)
        .local_get(prev_escaped)
        .i64_or()
        .i64_eqz()
        .i32_eqz();
    s.if_(BlockType::Empty);
    {
        // bs = backslashes not themselves escaped
        s.local_get(bs)
            .local_get(prev_escaped)
            .i64_const(-1)
            .i64_xor()
            .i64_and()
            .local_set(bs);
        // follows = (bs << 1) | prev_escaped
        s.local_get(bs)
            .i64_const(1)
            .i64_shl()
            .local_get(prev_escaped)
            .i64_or()
            .local_set(y);
        // odd_starts = bs & !EVEN & !follows; seq = odd_starts + bs
        s.local_get(bs)
            .i64_const(!EVEN)
            .i64_and()
            .local_get(y)
            .i64_const(-1)
            .i64_xor()
            .i64_and()
            .local_tee(x)
            .local_get(bs)
            .i64_add()
            .local_tee(inside);
        // the carry out of the sum
        s.local_get(x)
            .i64_lt_u()
            .i64_extend_i32_u()
            .local_set(prev_escaped);
        // escaped = (EVEN ^ (seq << 1)) & follows; quote &= !escaped
        s.local_get(quote)
            .i64_const(EVEN)
            .local_get(inside)
            .i64_const(1)
            .i64_shl()
            .i64_xor()
            .local_get(y)
            .i64_and()
            .local_tee(esc)
            .i64_const(-1)
            .i64_xor()
            .i64_and()
            .local_set(quote);
        // Each escaped byte is one JSON has (`" \ / b f n r t`), or a `u`
        // with four hex digits after it; and of surrogates, a high one has
        // a low one's escape right after it, and a low one is there only
        // so. (A backslash outside a string is refused later, as any byte
        // that starts no value is.)
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(esc).i64_eqz().br_if(1);
        s.local_get(p)
            .local_get(esc)
            .i64_ctz()
            .i32_wrap_i64()
            .i32_add()
            .local_set(at);
        s.local_get(esc)
            .local_get(esc)
            .i64_const(1)
            .i64_sub()
            .i64_and()
            .local_set(esc);
        fail_if(&mut s, &|s| {
            s.local_get(at).local_get(end).i32_ge_u();
        });
        s.local_get(at).i32_load8_u(mem(0, 0)).local_tee(c);
        s.i32_const(i32::from(b'u')).i32_eq().if_(BlockType::Empty);
        {
            hex4(&mut s, at, 1, hv);
            // A surrogate: 0xD800 to 0xDFFF.
            s.local_get(hv)
                .i32_const(0xF800)
                .i32_and()
                .i32_const(0xD800)
                .i32_eq()
                .if_(BlockType::Empty);
            s.local_get(hv)
                .i32_const(0x400)
                .i32_and()
                .if_(BlockType::Empty);
            fail_if(&mut s, &|s| {
                s.local_get(at).local_get(paired).i32_ne();
            });
            s.else_();
            // `\uXXXX` of a low one after the high one's four digits.
            fail_if(&mut s, &|s| {
                s.local_get(end)
                    .local_get(at)
                    .i32_sub()
                    .i32_const(11)
                    .i32_lt_s();
            });
            fail_if(&mut s, &|s| {
                s.local_get(at)
                    .i32_load16_u(mem(5, 0))
                    .i32_const(i32::from(u16::from_le_bytes(*b"\\u")))
                    .i32_ne();
            });
            hex4(&mut s, at, 7, hv);
            fail_if(&mut s, &|s| {
                s.local_get(hv)
                    .i32_const(0xFC00)
                    .i32_and()
                    .i32_const(0xDC00)
                    .i32_ne();
            });
            s.local_get(at).i32_const(6).i32_add().local_set(paired);
            s.end();
            s.end();
        }
        s.else_();
        {
            // `b f n r t`, by their bits from `b`; or `" / \`.
            fail_if(&mut s, &|s| {
                s.i32_const(0x51011)
                    .local_get(c)
                    .i32_const(i32::from(b'b'))
                    .i32_sub()
                    .i32_shr_u()
                    .i32_const(1)
                    .i32_and()
                    .local_get(c)
                    .i32_const(i32::from(b'b'))
                    .i32_sub()
                    .i32_const(19)
                    .i32_lt_u()
                    .i32_and();
                for b in *b"\"/\\" {
                    s.local_get(c).i32_const(i32::from(b)).i32_eq().i32_or();
                }
                s.i32_eqz();
            });
        }
        s.end();
        s.br(0);
        s.end().end();
        // The backslashes of the block, escaped or not, for the flags.
        s.local_get(bs_all).local_set(bs);
    }
    s.end();
    // Inside a string: the prefix XOR of the quotes, from the opening quote
    // up to and without the closing one.
    s.local_get(quote).local_set(x);
    for k in [1, 2, 4, 8, 16, 32] {
        s.local_get(x)
            .local_get(x)
            .i64_const(k)
            .i64_shl()
            .i64_xor()
            .local_set(x);
    }
    s.local_get(x)
        .local_get(prev_in)
        .i64_xor()
        .local_tee(inside)
        .i64_const(63)
        .i64_shr_s()
        .local_set(prev_in);
    // A byte below a space in a string.
    s.local_get(ctrl)
        .local_get(inside)
        .i64_and()
        .local_get(quote)
        .i64_const(-1)
        .i64_xor()
        .i64_and()
        .i64_eqz()
        .i32_eqz();
    s.if_(BlockType::Empty);
    s.i64_const(-1).return_();
    s.end();
    // all = structural outside strings, quotes, and the starts of numbers
    // and words (other bytes outside strings after one that is not).
    s.local_get(notother)
        .local_get(inside)
        .i64_or()
        .i64_const(-1)
        .i64_xor()
        .local_tee(x);
    s.local_get(x)
        .i64_const(1)
        .i64_shl()
        .local_get(prev_other)
        .i64_or()
        .i64_const(-1)
        .i64_xor()
        .i64_and();
    s.local_get(x)
        .i64_const(63)
        .i64_shr_u()
        .local_set(prev_other);
    s.local_get(structural)
        .local_get(inside)
        .i64_const(-1)
        .i64_xor()
        .i64_and()
        .i64_or()
        .local_get(quote)
        .i64_or()
        .local_set(all);
    // The closing quotes of strings with a backslash: a backslash in a
    // string, or one carried from the block before, or-ed up its string
    // to the closing quote, 1, 2, 4, ... 32 bytes at a step.
    s.i64_const(0).local_set(flagged);
    s.local_get(bs)
        .local_get(carry_bs)
        .i64_or()
        .i64_eqz()
        .i32_eqz();
    s.if_(BlockType::Empty);
    {
        // x = the string bytes and their closing quotes
        s.local_get(inside)
            .local_get(quote)
            .local_get(inside)
            .i64_const(-1)
            .i64_xor()
            .i64_and()
            .i64_or()
            .local_tee(x);
        // links: bit i where bytes i - 1 and i are both in x
        s.local_get(x)
            .i64_const(1)
            .i64_shl()
            .i64_and()
            .local_set(links);
        // y = backslashes in strings, and one carried to the first byte
        // where it is in a string or closes one
        s.local_get(bs)
            .local_get(inside)
            .i64_and()
            .local_get(carry_bs)
            .local_get(x)
            .i64_and()
            .i64_or()
            .local_set(y);
        for k in [1, 2, 4, 8, 16, 32] {
            s.local_get(y)
                .local_get(y)
                .i64_const(k)
                .i64_shl()
                .local_get(links)
                .i64_and()
                .i64_or()
                .local_set(y);
            if k < 32 {
                s.local_get(links)
                    .local_get(links)
                    .i64_const(k)
                    .i64_shl()
                    .i64_and()
                    .local_set(links);
            }
        }
        s.local_get(y)
            .local_get(quote)
            .i64_and()
            .local_get(inside)
            .i64_const(-1)
            .i64_xor()
            .i64_and()
            .local_set(flagged);
        // Carried on where the block ends in a string that has one.
        s.local_get(y)
            .local_get(inside)
            .i64_and()
            .i64_const(63)
            .i64_shr_u()
            .local_set(carry_bs);
    }
    s.end();
    // The tape reader consumes the masks directly. Keep the block offset
    // because blocks inside a long string can be skipped entirely.
    s.block(BlockType::Empty);
    s.local_get(all).i64_eqz().br_if(0);
    s.local_get(all).i64_popcnt().local_set(x);
    s.local_get(packed).if_(BlockType::Empty);
    s.local_get(w).local_get(all).i64_store(mem(0, 3));
    s.local_get(w).local_get(flagged).i64_store(mem(8, 3));
    s.local_get(w)
        .local_get(p)
        .local_get(base)
        .i32_sub()
        .i32_store(mem(16, 2));
    s.local_get(w).i32_const(24).i32_add().local_set(w);
    s.local_get(total).local_get(x).i64_add().local_set(total);
    s.else_();
    // The random-access reader needs individual offsets, eight per round.
    s.local_get(all).local_set(links);
    s.local_get(w).local_set(block_w);
    s.local_get(p).local_get(base).i32_sub().local_set(start_p);
    s.loop_(BlockType::Empty);
    for k in 0..8 {
        s.local_get(w);
        s.local_get(all)
            .i64_ctz()
            .i32_wrap_i64()
            .local_get(start_p)
            .i32_add()
            .i32_store(mem(4 * k, 2));
        s.local_get(all)
            .local_get(all)
            .i64_const(1)
            .i64_sub()
            .i64_and()
            .local_set(all);
    }
    s.local_get(w).i32_const(32).i32_add().local_set(w);
    s.local_get(all).i64_eqz().i32_eqz().br_if(0);
    s.end();
    // Bit 31 of the closing quotes of strings with a backslash, which are
    // few: each is the place after as many as `all` has below it.
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(flagged).i64_eqz().br_if(1);
    s.local_get(block_w)
        .local_get(links)
        .i64_const(1)
        .local_get(flagged)
        .i64_ctz()
        .i64_shl()
        .i64_const(1)
        .i64_sub()
        .i64_and()
        .i64_popcnt()
        .i32_wrap_i64()
        .i32_const(2)
        .i32_shl()
        .i32_add()
        .local_tee(start_p);
    s.local_get(start_p)
        .i32_load(mem(0, 2))
        .i32_const(i32::MIN)
        .i32_or()
        .i32_store(mem(0, 2));
    s.local_get(flagged)
        .local_get(flagged)
        .i64_const(1)
        .i64_sub()
        .i64_and()
        .local_set(flagged);
    s.br(0);
    s.end().end();
    s.local_get(block_w)
        .local_get(x)
        .i32_wrap_i64()
        .i32_const(4)
        .i32_mul()
        .i32_add()
        .local_set(w);
    s.end();
    s.local_get(p).i32_const(64).i32_add().local_set(p);
    s.br(1);
    s.end();
    // A block entirely inside a string has no places. Skip further
    // plain blocks while the string continues. A backslash at the end
    // of this block needs the usual escape processing in the next one.
    s.local_get(p).i32_const(64).i32_add().local_set(p);
    s.local_get(prev_in).i64_eqz().br_if(0);
    s.local_get(prev_escaped).i64_eqz().i32_eqz().br_if(0);
    s.loop_(BlockType::Empty);
    s.local_get(end)
        .local_get(p)
        .i32_sub()
        .i32_const(64)
        .i32_lt_s()
        .br_if(1);
    for (k, &v) in vs.iter().enumerate() {
        s.local_get(p).v128_load(mem(16 * k as u32, 0)).local_tee(v);
        splat(&mut s, b' ');
        s.i8x16_lt_u().local_get(v);
        splat(&mut s, b'"');
        s.i8x16_eq().v128_or().local_get(v);
        splat(&mut s, b'\\');
        s.i8x16_eq().v128_or();
        if k != 0 {
            s.v128_or();
        }
    }
    s.v128_any_true().br_if(1);
    s.local_get(p).i32_const(64).i32_add().local_set(p);
    s.br(0);
    s.end();
    s.end().end();
    s.local_get(packed).if_(BlockType::Empty);
    s.local_get(w).i64_const(0).i64_store(mem(0, 3));
    s.local_get(total).return_().end();
    s.local_get(w)
        .local_get(start)
        .i32_sub()
        .i32_const(2)
        .i32_shr_u()
        .i64_extend_i32_u();
    s.end();
    f
}

/// `ayu.array_alloc(capacity: i64, shift: i32) -> array`: an empty array
/// with `1 << shift` bytes a slot. A negative
/// capacity is 0; one beyond [`ARR_MAX`] traps.
fn array_alloc_function(alloc_index: u32, pages: bool) -> Function {
    let ([capacity, shift], mut l) = Locals::params();
    let array = l.i32();
    let [size, slot, page] = [(); 3].map(|_| l.i32());
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(capacity)
        .i64_const(0)
        .i64_lt_s()
        .if_(BlockType::Empty)
        .i64_const(0)
        .local_set(capacity)
        .end();
    s.local_get(capacity)
        .i64_const(ARR_MAX)
        .i64_gt_s()
        .if_(BlockType::Empty)
        .unreachable()
        .end();
    s.local_get(capacity)
        .i32_wrap_i64()
        .local_get(shift)
        .i32_shl()
        .i32_const(ARR_SLOTS as i32)
        .i32_add();
    if pages {
        // Every array includes ARR_SLOTS bytes, so rounding up gives at least
        // one size class. Leave reuse and page changes to the allocator.
        s.i32_const(7)
            .i32_add()
            .i32_const(-8)
            .i32_and()
            .local_set(size);
        s.block(BlockType::Result(ValType::I32))
            .block(BlockType::Empty);
        s.local_get(size).i32_const(PAGED_MAX).i32_gt_u().br_if(0);
        s.local_get(size)
            .i32_const(1)
            .i32_shr_u()
            .local_tee(slot)
            .i32_load(mem(FREE_LISTS, 2))
            .br_if(0);
        s.local_get(slot)
            .i32_load(mem(PAGES, 2))
            .local_tee(page)
            .i32_eqz()
            .br_if(0);
        take_unused(&mut s, page, size, array, |s| {
            s.br(2);
        });
        s.end().local_get(size).call(alloc_index).end();
    } else {
        s.call(alloc_index);
    }
    s.local_tee(array).i32_const(0).i32_store(mem(ARR_LEN, 2));
    s.local_get(array)
        .local_get(capacity)
        .i32_wrap_i64()
        .i32_store(mem(ARR_CAP, 2));
    s.local_get(array).end();
    f
}

/// `ayu.array_own(array, capacity, managed, shift) -> array`: takes a reference to
/// the array and returns one to an array with the same elements that the
/// caller owns alone, with room for `capacity` elements. That is the array
/// itself when it is uniquely owned and has the room (an update in place);
/// otherwise a copy, with the capacity doubled if it must grow (when the
/// array was shared, its elements are counted in the global `copied`, if
/// there is one). A uniquely
/// owned array is freed after its elements move to the copy; a shared one
/// keeps them, so each gets a reference more (when `managed`, the elements
/// are reference counted).
fn array_own_function(
    rc: &RcPlan,
    atomic: bool,
    copied: Option<u32>,
    bench: Option<BenchGen>,
) -> Function {
    let ([array, capacity, managed, shift], mut l) = Locals::params();
    let copy = l.i32();
    let unique = l.i32();
    let new_cap = l.i32();
    let index = l.i32();
    let len = l.i32();
    let elem = l.i32();
    let cell = l.i32();
    let size = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    let rc_cell = |s: &mut InstructionSink<'_>, local: u32| {
        s.local_get(local).i32_const(HEADER as i32).i32_sub();
    };
    // For each element of the array in `arr`, with the element in `elem`.
    let each = |s: &mut InstructionSink<'_>, arr: u32, body: &dyn Fn(&mut InstructionSink<'_>)| {
        s.i32_const(0).local_set(index);
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(index).local_get(len).i32_ge_u().br_if(1);
        s.local_get(arr)
            .local_get(index)
            .i32_const(3)
            .i32_shl()
            .i32_add()
            .i32_load(mem(ARR_SLOTS, 2))
            .local_set(elem);
        if !rc.types.any_word() {
            body(s);
            s.local_get(index).i32_const(1).i32_add().local_set(index);
            s.br(0).end().end();
            return;
        }
        // A word from 2^49 on holds a number, not an object.
        s.block(BlockType::Empty);
        s.local_get(managed).i32_const(1).i32_shr_u();
        s.local_get(arr)
            .local_get(index)
            .i32_const(3)
            .i32_shl()
            .i32_add()
            .i32_load(mem(ARR_SLOTS + 4, 2))
            .i32_const((WORD_FLOAT >> 32) as i32)
            .i32_ge_u()
            .i32_and()
            .br_if(0);
        body(s);
        s.end();
        s.local_get(index).i32_const(1).i32_add().local_set(index);
        s.br(0).end().end();
    };
    rc_cell(&mut s, array);
    if atomic {
        s.i32_atomic_load(mem(HDR_RC, 2));
    } else {
        s.i32_load(mem(HDR_RC, 2));
    }
    s.i32_const(1).i32_eq().local_tee(unique);
    s.if_(BlockType::Empty)
        .local_get(capacity)
        .local_get(array)
        .i32_load(mem(ARR_CAP, 2))
        .i32_le_u()
        .if_(BlockType::Empty)
        .local_get(array)
        .return_()
        .end()
        .end();
    // The new capacity: the old one, or max(capacity, 2 * old, 4) to grow.
    s.local_get(array)
        .i32_load(mem(ARR_CAP, 2))
        .local_set(new_cap);
    s.local_get(capacity)
        .local_get(new_cap)
        .i32_gt_u()
        .if_(BlockType::Empty);
    s.local_get(new_cap)
        .i32_const(1)
        .i32_shl()
        .local_set(new_cap);
    s.local_get(capacity)
        .local_get(new_cap)
        .local_get(capacity)
        .local_get(new_cap)
        .i32_gt_u()
        .select()
        .local_set(new_cap);
    s.local_get(new_cap)
        .i32_const(4)
        .local_get(new_cap)
        .i32_const(4)
        .i32_gt_u()
        .select()
        .local_set(new_cap);
    s.end();
    room_to_grow(
        &mut s,
        atomic,
        array,
        unique,
        capacity,
        new_cap,
        shift,
        copy,
        cell,
        size,
        rc.wipes(),
        bench,
    );
    s.local_get(copy).i32_eqz().if_(BlockType::Empty);
    if !atomic {
        let wipes = rc.wipes();
        grow_at_heap_end(&mut s, array, unique, capacity, new_cap, shift, copy, wipes);
    }
    s.local_get(new_cap)
        .i64_extend_i32_u()
        .local_get(shift)
        .call(rc.array_alloc_index())
        .local_set(copy);
    s.end();
    if rc.wipes() {
        carry_mark(&mut s, array, copy);
    }
    s.local_get(array).i32_load(mem(ARR_LEN, 2)).local_set(len);
    s.local_get(copy).local_get(len).i32_store(mem(ARR_LEN, 2));
    s.local_get(copy)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_get(array)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_get(len)
        .local_get(shift)
        .i32_shl()
        .memory_copy(0, 0);
    s.local_get(unique).if_(BlockType::Empty);
    // The elements moved: free the old array without dropping them.
    s.local_get(array).call(rc.free_index());
    s.else_();
    if let Some(g) = copied {
        s.global_get(g).local_get(len).i32_add().global_set(g);
    }
    s.local_get(managed).if_(BlockType::Empty);
    each(&mut s, copy, &|s| {
        s.local_get(elem).call(rc.dup_index()).drop();
    });
    s.end();
    if atomic {
        // Other threads may have dropped theirs meanwhile: if this was the
        // last reference, the copy holds every element, so each loses one
        // reference without reaching zero, and the old array is freed. The
        // count of a static one is left alone.
        rc_cell(&mut s, array);
        s.i32_atomic_load(mem(HDR_RC, 2));
        s.i32_const(0).i32_gt_s().if_(BlockType::Empty);
        rc_cell(&mut s, array);
        s.i32_const(1)
            .i32_atomic_rmw_sub(mem(HDR_RC, 2))
            .i32_const(1)
            .i32_eq()
            .if_(BlockType::Empty);
        s.local_get(managed).if_(BlockType::Empty);
        each(&mut s, array, &|s| {
            s.local_get(elem).if_(BlockType::Empty);
            rc_cell(s, elem);
            s.i32_atomic_load(mem(HDR_RC, 2))
                .i32_const(0)
                .i32_gt_s()
                .if_(BlockType::Empty);
            rc_cell(s, elem);
            s.i32_const(1)
                .i32_atomic_rmw_sub(mem(HDR_RC, 2))
                .drop()
                .end()
                .end();
        });
        s.end();
        s.local_get(array).call(rc.free_index());
        s.end();
        s.end();
    } else {
        // Shared: the count is at least 2, or negative and stays.
        rc_cell(&mut s, array);
        s.i32_load(mem(HDR_RC, 2)).local_tee(unique);
        s.i32_const(0).i32_gt_s().if_(BlockType::Empty);
        rc_cell(&mut s, array);
        s.local_get(unique)
            .i32_const(1)
            .i32_sub()
            .i32_store(mem(HDR_RC, 2));
        s.end();
    }
    s.end();
    s.local_get(copy).end();
    f
}

/// In [`array_own_function`], for an array held alone that must grow (in
/// a module without threads, whose heap end is the global [`HEAP_PTR`]):
///
/// - When its object has room for `capacity` elements already, that room is
///   its capacity. A large object is taken from the free list whole, so an
///   array may be given more than it asked for (see [`room_to_grow`]).
/// - A large array (more than [`SMALL_MAX`] bytes, whose object goes on the
///   list of large objects when freed) that is the last object of the heap
///   grows where it is: the heap's end moves past the new capacity, with no
///   copy and no new object. So `xs = xs.push(x)` in a loop that builds a
///   large array copies nothing while nothing is allocated after it, where
///   doubling would copy each element about once more. A smaller one does
///   not: its size has a list of its own, which an object grown out of it
///   would never come back to. The memory grows as `ayu.alloc` grows it,
///   and a capacity beyond [`ARR_MAX`] is left to `ayu.array_alloc`, which
///   traps.
///
/// Returns from the function when it grew; `size` is a scratch local. With
/// `wipes`, the object may be marked [`WIPE`], and stays so.
#[allow(clippy::too_many_arguments)]
fn grow_at_heap_end(
    s: &mut InstructionSink<'_>,
    array: u32,
    unique: u32,
    capacity: u32,
    new_cap: u32,
    shift: u32,
    size: u32,
    wipes: bool,
) {
    s.local_get(unique);
    s.if_(BlockType::Empty);
    s.local_get(array)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_SIZE, 2));
    unmarked(s, wipes);
    s.local_tee(size)
        .i32_const(ARR_SLOTS as i32)
        .i32_sub()
        .local_get(shift)
        .i32_shr_u()
        .local_get(capacity)
        .i32_ge_u();
    s.if_(BlockType::Empty);
    s.local_get(array)
        .local_get(size)
        .i32_const(ARR_SLOTS as i32)
        .i32_sub()
        .local_get(shift)
        .i32_shr_u()
        .i32_store(mem(ARR_CAP, 2));
    s.local_get(array).return_();
    s.end();
    s.local_get(size).i32_const(SMALL_MAX).i32_gt_u();
    s.local_get(array)
        .local_get(size)
        .i32_add()
        .global_get(HEAP_PTR)
        .i32_eq()
        .i32_and();
    s.local_get(new_cap)
        .i64_extend_i32_u()
        .i64_const(ARR_MAX)
        .i64_le_u()
        .i32_and();
    s.if_(BlockType::Empty);
    // The new size, a multiple of 8 as `ayu.alloc` makes it: at most
    // 2^31 + 15, so it fits.
    s.local_get(new_cap)
        .local_get(shift)
        .i32_shl()
        .i32_const(ARR_SLOTS as i32 + 7)
        .i32_add()
        .i32_const(-8)
        .i32_and()
        .local_set(size);
    // The new end, in 64 bits: past 2^32 - 1 there is no such memory.
    s.local_get(array)
        .i64_extend_i32_u()
        .local_get(size)
        .i64_extend_i32_u()
        .i64_add()
        .i64_const(u32::MAX as i64)
        .i64_gt_u()
        .if_(BlockType::Empty)
        .unreachable()
        .end();
    s.local_get(array)
        .local_get(size)
        .i32_add()
        .memory_size(0)
        .i32_const(16)
        .i32_shl()
        .i32_gt_u();
    s.if_(BlockType::Empty);
    s.local_get(array)
        .local_get(size)
        .i32_add()
        .memory_size(0)
        .i32_const(16)
        .i32_shl()
        .i32_sub()
        .i32_const(16)
        .i32_shr_u()
        .i32_const(1)
        .i32_add();
    s.memory_grow(0).i32_const(-1).i32_eq();
    s.if_(BlockType::Empty).unreachable().end();
    s.end();
    s.local_get(array)
        .local_get(size)
        .i32_add()
        .global_set(HEAP_PTR);
    s.local_get(array)
        .i32_const(HEADER as i32)
        .i32_sub()
        .local_get(size);
    if wipes {
        header_of(s, array);
        s.i32_load(mem(HDR_SIZE, 2))
            .i32_const(WIPE)
            .i32_and()
            .i32_or();
    }
    s.i32_store(mem(HDR_SIZE, 2));
    s.local_get(array)
        .local_get(new_cap)
        .i32_store(mem(ARR_CAP, 2));
    s.local_get(array).return_();
    s.end();
    s.end();
}

/// Pushes the address of the header of the object in local `object`.
fn header_of(s: &mut InstructionSink<'_>, object: u32) {
    s.local_get(object).i32_const(HEADER as i32).i32_sub();
}

/// Writes the count of the object in local `object`, which is in `count`, less
/// one.
fn one_less(s: &mut InstructionSink<'_>, object: u32, count: u32) {
    header_of(s, object);
    s.local_get(count)
        .i32_const(1)
        .i32_sub()
        .i32_store(mem(HDR_RC, 2));
}

/// Takes the mark [`WIPE`] off the size on the stack, in a module that marks
/// (`wipes`): for reading the size of an object that is in use.
fn unmarked(s: &mut InstructionSink<'_>, wipes: bool) {
    if wipes {
        s.i32_const(!WIPE).i32_and();
    }
}

/// If the object in local `object` is marked [`WIPE`], fills it with zeros and
/// takes the mark off. The caller holds it alone and is about to free it, or
/// to write another value over it. It comes before anything else a free does:
/// the size is read as it is there, and an object taken from a free list keeps
/// the size it has.
fn wipe_marked(s: &mut InstructionSink<'_>, object: u32) {
    let size = |s: &mut InstructionSink<'_>| {
        header_of(s, object);
        s.i32_load(mem(HDR_SIZE, 2));
    };
    size(s);
    s.i32_const(WIPE).i32_and();
    s.if_(BlockType::Empty);
    s.local_get(object).i32_const(0);
    size(s);
    s.i32_const(!WIPE).i32_and().memory_fill(0);
    header_of(s, object);
    size(s);
    s.i32_const(!WIPE).i32_and().i32_store(mem(HDR_SIZE, 2));
    s.end();
}

/// Marks the object in local `object` [`WIPE`], which is not a static one.
fn mark_object(s: &mut InstructionSink<'_>, object: u32) {
    header_of(s, object);
    header_of(s, object);
    s.i32_load(mem(HDR_SIZE, 2))
        .i32_const(WIPE)
        .i32_or()
        .i32_store(mem(HDR_SIZE, 2));
}

/// Marks the object in local `to`, which the caller holds alone, if the one in
/// `from` is marked: a copy of a marked object's bytes is wiped as it is.
fn carry_mark(s: &mut InstructionSink<'_>, from: u32, to: u32) {
    header_of(s, to);
    header_of(s, to);
    s.i32_load(mem(HDR_SIZE, 2));
    header_of(s, from);
    s.i32_load(mem(HDR_SIZE, 2))
        .i32_const(WIPE)
        .i32_and()
        .i32_or()
        .i32_store(mem(HDR_SIZE, 2));
}

/// `ayu.free(object)`: puts it on the free list of its size.
fn free_function(wipes: bool) -> Function {
    let ([object], mut l) = Locals::params();
    let list = l.i32();
    let page = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    if wipes {
        wipe_marked(&mut s, object);
    }
    free_object(&mut s, false, object, list, page);
    s.end();
    f
}

/// Frees the object in local `object`, in a module without threads; `list`
/// and `page` are scratch. It is written out where a type's objects are
/// dropped as well as in `ayu.free`: a call there, even one that is seldom
/// made, gives the function that drops a string a frame to set up.
///
/// An object of at most [`PAGED_MAX`] bytes goes on the list its page
/// names (see [`PAGES`]), and another on the list of its size, or of large
/// objects; that one is in no page, and what is read as its page's is not
/// used. A page that names no list is neither the current one of its size
/// nor on the stack of pages with freed objects: it goes on the stack, and
/// the object on the page's own list.
///
/// With `paged`, the object is known to be in a page, and its size is not
/// read to find that out.
///
/// An object that is not in a page and is the last of the heap gives its
/// memory back to the heap: the heap's end moves back to where the object
/// began, so the next object at the end goes there, and an array that grows
/// there grows where it is again (see [`grow_at_heap_end`]). On a list, a
/// large object would be handed whole to the first request it is large
/// enough for, however small.
fn free_object(s: &mut InstructionSink<'_>, paged: bool, object: u32, list: u32, page: u32) {
    if !paged {
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2))
            .local_tee(page)
            .i32_const(PAGED_MAX)
            .i32_gt_u();
        s.local_get(object)
            .local_get(page)
            .i32_add()
            .global_get(HEAP_PTR)
            .i32_eq()
            .i32_and();
        s.if_(BlockType::Empty);
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .global_set(HEAP_PTR);
        s.else_();
    }
    free_listed(s, paged, object, list, page);
    if !paged {
        s.end();
    }
}

/// [`free_object`] for an object that goes on a list.
fn free_listed(s: &mut InstructionSink<'_>, paged: bool, object: u32, list: u32, page: u32) {
    if paged {
        s.local_get(object)
            .i32_const(-PAGE)
            .i32_and()
            .i32_load(mem(PAGE_TARGET, 2));
    } else {
        // The list of the object's size, or of large objects.
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2))
            .local_tee(page)
            .i32_const(1)
            .i32_shr_u()
            .i32_const(FREE_LISTS as i32)
            .i32_add()
            .i32_const(FREE_LISTS as i32)
            .local_get(page)
            .i32_const(SMALL_MAX)
            .i32_le_u()
            .select();
        // The one its page names, for an object that is in a page.
        s.local_get(object)
            .i32_const(-PAGE)
            .i32_and()
            .i32_load(mem(PAGE_TARGET, 2));
        s.local_get(page).i32_const(PAGED_MAX).i32_gt_u().select();
    }
    s.local_tee(list).i32_eqz();
    s.if_(BlockType::Empty);
    {
        s.local_get(object)
            .i32_const(-PAGE)
            .i32_and()
            .local_set(page);
        // list = the stack of pages of the object's size
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2))
            .i32_const(1)
            .i32_shr_u()
            .i32_const(PAGES_FREE as i32)
            .i32_add()
            .local_set(list);
        s.local_get(page)
            .local_get(list)
            .i32_load(mem(0, 2))
            .i32_store(mem(PAGE_NEXT, 2));
        s.local_get(list).local_get(page).i32_store(mem(0, 2));
        s.local_get(page)
            .local_get(page)
            .i32_store(mem(PAGE_TARGET, 2));
        s.local_get(page).local_set(list);
    }
    s.end();
    push_free_list(s, object, list);
}

/// Link the object through its first word, keeping the previous head.
fn push_free_list(s: &mut InstructionSink<'_>, object: u32, list: u32) {
    s.local_get(object)
        .local_get(list)
        .i32_load(mem(0, 2))
        .i32_store(mem(0, 2));
    s.local_get(list).local_get(object).i32_store(mem(0, 2));
}

/// `ayu.free(object)` in a module with threads. A task pushes the object on
/// its cache's list for the size, and when the list is a full batch makes it
/// the spare, giving the spare it had to the shared list. The thread that is
/// not a task does the same, with the cache it gets here if it has none yet
/// (`alloc` and `free` are the allocator and this function).
/// `ayu.free` in a module with threads: an object pushed on the task's
/// cache while its list is short of a batch, in a function of its own (see
/// [`alloc_fast_function`]); anything else is `ayu.free_slow`
/// ([`shared_free_function`]).
fn free_fast_function(slow: u32, wipes: bool) -> Function {
    let ([object], mut l) = Locals::params();
    let size = l.i32();
    let cell = l.i32();
    let count = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    if wipes {
        wipe_marked(&mut s, object);
    }
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_SIZE, 2))
        .local_tee(size)
        .i32_const(SMALL_MAX)
        .i32_le_u();
    s.if_(BlockType::Empty);
    s.global_get(CACHE).local_tee(cell);
    s.if_(BlockType::Empty);
    s.local_get(cell)
        .local_get(size)
        .i32_const(1)
        .i32_shl()
        .i32_add()
        .local_tee(cell)
        .i32_load(mem(CACHE_COUNT, 2))
        .i32_const(1)
        .i32_add()
        .local_tee(count);
    batch(&mut s, cell);
    s.i32_lt_u();
    s.if_(BlockType::Empty);
    s.local_get(object)
        .local_get(cell)
        .i32_load(mem(0, 2))
        .i32_store(mem(0, 2));
    s.local_get(cell).local_get(object).i32_store(mem(0, 2));
    s.local_get(cell)
        .local_get(count)
        .i32_store(mem(CACHE_COUNT, 2));
    s.return_();
    s.end();
    s.end();
    s.end();
    s.local_get(object).call(slow);
    s.end();
    f
}

fn shared_free_function(alloc: u32, free: u32) -> Function {
    let ([object], mut l) = Locals::params();
    let size = l.i32();
    let cell = l.i32();
    let other = l.i32(); // the count, then the spare batch or the first batch
    let head = l.i64();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_SIZE, 2))
        .local_tee(size)
        .i32_const(SMALL_MAX)
        .i32_le_u();
    s.if_(BlockType::Empty);
    s.global_get(CACHE);
    s.if_(BlockType::Empty);
    {
        s.global_get(CACHE)
            .local_get(size)
            .i32_const(1)
            .i32_shl()
            .i32_add()
            .local_set(cell);
        s.local_get(object)
            .local_get(cell)
            .i32_load(mem(0, 2))
            .i32_store(mem(0, 2));
        s.local_get(cell).local_get(object).i32_store(mem(0, 2));
        s.local_get(cell)
            .i32_load(mem(CACHE_COUNT, 2))
            .i32_const(1)
            .i32_add()
            .local_tee(other);
        batch(&mut s, cell);
        s.i32_ge_u();
        s.if_(BlockType::Empty);
        s.local_get(cell)
            .i32_load(mem(CACHE_SPARE, 2))
            .local_tee(other);
        s.if_(BlockType::Empty);
        spin_lock(&mut s);
        set_count(&mut s, other, &|s| {
            shared_list(s, size);
            s.i32_load(mem(0, 2));
        });
        shared_list(&mut s, size);
        s.local_get(other).i32_store(mem(0, 2));
        unlock(&mut s);
        grow_batch(&mut s, cell, size);
        s.end();
        s.local_get(cell)
            .local_get(object)
            .i32_store(mem(CACHE_SPARE, 2));
        s.local_get(cell).i32_const(0).i32_store(mem(0, 2));
        s.i32_const(0).local_set(other);
        s.end();
        s.local_get(cell)
            .local_get(other)
            .i32_store(mem(CACHE_COUNT, 2));
    }
    s.else_();
    {
        // The thread that is not a task, when it frees before it allocates.
        enter_cache(&mut s, alloc, other, head);
        s.local_get(object).call(free);
    }
    s.end();
    s.else_();
    {
        // In a region it was made there, and is on the region's list: it
        // goes back with the rest at the region's end, and until then is
        // the region's to take again ([`REGION_FREED`]).
        s.global_get(CACHE).local_tee(cell);
        s.if_(BlockType::Empty);
        s.local_get(cell)
            .i32_load(mem(CACHE_REGION, 2))
            .local_tee(other);
        s.if_(BlockType::Empty);
        s.local_get(object)
            .local_get(other)
            .i32_load(mem(REGION_FREED, 2))
            .i32_store(mem(0, 2));
        s.local_get(other)
            .local_get(object)
            .i32_store(mem(REGION_FREED, 2));
        s.return_();
        s.end();
        s.end();
        spin_lock(&mut s);
        s.local_get(object)
            .i32_const(FREE_LISTS as i32)
            .i32_load(mem(0, 2))
            .i32_store(mem(0, 2));
        s.i32_const(FREE_LISTS as i32)
            .local_get(object)
            .i32_store(mem(0, 2));
        unlock(&mut s);
    }
    s.end();
    s.end();
    f
}

/// [`REGION_BEGIN`]: opens a region in the thread (see [`CACHE_REGION`]) and
/// returns what [`region_end_function`] is given. `alloc` is `ayu.alloc`.
fn region_begin_function(alloc: u32) -> Function {
    let ([], mut l) = Locals::params();
    let kept = l.i32();
    let cell = l.i32();
    let head = l.i64();
    let mut f = l.function();
    let mut s = f.instructions();
    // The thread that is not a task may not have allocated yet.
    s.global_get(CACHE).i32_eqz();
    s.if_(BlockType::Empty);
    enter_cache(&mut s, alloc, cell, head);
    s.end();
    // In a region already, this is a large object of that one, which keeps
    // it until its own end.
    s.i32_const(CACHE_SIZE + 8).call(alloc).local_tee(kept);
    s.global_get(CACHE).i32_const(CACHE_SIZE).memory_copy(0, 0);
    // It has taken nothing yet, and let go of nothing.
    s.local_get(kept)
        .i64_const(0)
        .i64_store(mem(REGION_TOOK, 3));
    // Each size's list is empty, with no spare batch, and is never full.
    s.global_get(CACHE).i32_const(16).i32_add().local_set(cell);
    s.loop_(BlockType::Empty);
    s.local_get(cell).i64_const(0).i64_store(mem(0, 3));
    s.local_get(cell)
        .i64_const((i32::MAX as i64) << 32)
        .i64_store(mem(CACHE_SPARE, 3));
    s.local_get(cell)
        .i32_const(16)
        .i32_add()
        .local_tee(cell)
        .global_get(CACHE)
        .i32_const(CACHE_GROWN as i32)
        .i32_add()
        .i32_lt_u()
        .br_if(0);
    s.end();
    s.global_get(CACHE)
        .i32_const(0)
        .i32_store(mem(CACHE_GROWN, 2));
    s.global_get(CACHE)
        .local_get(kept)
        .i32_store(mem(CACHE_REGION, 2));
    s.local_get(kept);
    s.end();
    f
}

/// [`REGION_END`]: ends the region that kept `kept`, the thread's innermost,
/// and returns how many bytes it made, nearly: its large objects, and for
/// its small ones how far it went in the thread's chunks.
/// `free` is `ayu.free`. With `poison`, what it gives back is filled with
/// `0xEE` (see `AYU_REGION_POISON`).
fn region_end_function(free: u32, poison: bool) -> Function {
    let ([kept], mut l) = Locals::params();
    let object = l.i32();
    let next = l.i32();
    let made = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    if poison {
        // What it made in the chunk it began in: to where it got to, or to
        // the chunk's end if it went on to another.
        s.local_get(kept)
            .i32_load(mem(CACHE_CHUNK, 2))
            .local_tee(object);
        s.if_(BlockType::Empty);
        s.local_get(object).i32_const(0xEE);
        s.global_get(CACHE)
            .i32_load(mem(CACHE_CHUNK, 2))
            .local_get(kept)
            .i32_load(mem(CACHE_CHUNK_END, 2))
            .local_get(kept)
            .i32_load(mem(CACHE_CHUNK_END, 2))
            .global_get(CACHE)
            .i32_load(mem(CACHE_CHUNK_END, 2))
            .i32_eq()
            .select()
            .local_get(object)
            .i32_sub()
            .memory_fill(0);
        s.end();
    }
    s.local_get(kept)
        .i32_load(mem(REGION_TOOK, 2))
        .local_tee(object);
    s.if_(BlockType::Empty);
    {
        // Each to the list of large objects, with the word after its end
        // in its size again.
        spin_lock(&mut s);
        s.loop_(BlockType::Empty);
        s.local_get(object)
            .local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2))
            .i32_add()
            .i32_load(mem(0, 2))
            .local_set(next);
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2))
            .i32_const(8)
            .i32_add()
            .i32_store(mem(HDR_SIZE, 2));
        s.local_get(made)
            .local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2))
            .i32_add()
            .local_set(made);
        if poison {
            s.local_get(object)
                .i32_const(0xEE)
                .local_get(object)
                .i32_const(HEADER as i32)
                .i32_sub()
                .i32_load(mem(HDR_SIZE, 2))
                .memory_fill(0);
        }
        s.local_get(object)
            .i32_const(FREE_LISTS as i32)
            .i32_load(mem(0, 2))
            .i32_store(mem(0, 2));
        s.i32_const(FREE_LISTS as i32)
            .local_get(object)
            .i32_store(mem(0, 2));
        s.local_get(next).local_tee(object).br_if(0);
        s.end();
        unlock(&mut s);
    }
    s.end();
    // And its small objects: how far it went in the chunk it began in, or
    // with another chunk, all it took but the rest of its last.
    s.global_get(CACHE)
        .i32_load(mem(CACHE_CHUNK_END, 2))
        .local_get(kept)
        .i32_load(mem(CACHE_CHUNK_END, 2))
        .i32_eq();
    s.if_(BlockType::Empty);
    s.local_get(made)
        .global_get(CACHE)
        .i32_load(mem(CACHE_CHUNK, 2))
        .local_get(kept)
        .i32_load(mem(CACHE_CHUNK, 2))
        .i32_sub()
        .i32_add()
        .local_set(made);
    s.else_();
    s.local_get(made)
        .global_get(CACHE)
        .i32_load(mem(CACHE_CHUNK_END, 2))
        .global_get(CACHE)
        .i32_load(mem(CACHE_CHUNK, 2))
        .i32_sub()
        .i32_sub()
        .local_set(made);
    s.end();
    // The cache as it was, the region around this one too.
    s.global_get(CACHE)
        .local_get(kept)
        .i32_const(CACHE_SIZE)
        .memory_copy(0, 0);
    s.local_get(kept).call(free);
    s.local_get(made);
    s.end();
    f
}

#[derive(Clone, Copy)]
struct Ctx<'a> {
    /// Reference counting, unless the module uses threads.
    rc: Option<&'a RcPlan>,
    /// Which locals own the value they hold (see [`owners`]).
    owners: &'a [bool],
    /// Types of the locals after the parameters.
    locals: &'a [Ty],
    /// A Wasm i32 local for reference counting.
    rc_scratch: u32,
    /// A scratch i32 that only [`Ctx::dup`] uses, where it adds the
    /// reference itself.
    dup_scratch: Option<u32>,
    /// Whether each allocation is a call ([`Options::counted`]).
    counted: bool,
    /// The scratch locals of values held in a word (see [`crate::types::Word`]):
    /// an i32 for a cell, an i32 for the tag of a `match`, an i64.
    word: u32,
    /// The sites of the program's Int arithmetic (division by zero and
    /// overflow), by kind and the operator's position.
    arith: &'a HashMap<(SiteKind, u32, usize, usize), u32>,
    /// The `Int` operations proved not to fail, which have no check.
    ranges: &'a Ranges,
    /// The sites of `at` and `set` the verifier proved in bounds.
    proved_bounds: &'a std::collections::HashSet<u32>,
    /// Index in `funcs` of the first closure body; table slots count from it.
    first_closure: usize,
    /// The functions compiled again for a closure they are called with
    /// (see [`Known`]).
    known: &'a Known,
    /// The variables of this function that hold a closure with a known
    /// body. `None` in a body expanded in place, whose variables are others.
    closures: Option<&'a HashMap<u32, usize>>,
    /// In a function compiled for closures: for each, the parameter that
    /// holds it, the Wasm index of its body, and its function among the
    /// program's.
    called: &'a [(u32, u32, usize)],
    /// The `call_indirect` type of each closure type that is called.
    closure_types: &'a HashMap<Ty, u32>,
    strings: &'a Strings,
    /// The sites the code written so far can fail at:
    /// `ayu:sites` describes only those.
    used_sites: &'a std::cell::RefCell<HashSet<u32>>,
    /// Index of the first string helper (see [`STR_HELPERS`]).
    str_base: u32,
    types: &'a Types,
    import_count: u32,
    alloc_index: u32,
    used_builtins: &'a [Builtin],
    /// Parameter types of the function being emitted.
    params: &'a [Ty],
    /// Indices of the `enter` / `exit` trace imports, when tracing is compiled in.
    trace: Option<(u32, u32)>,
    /// The function's trace site, or 0 for no trace points.
    fn_site: u32,
    /// Whether every function is a span and compiled as it is written: a
    /// module with trace points that is not built to deploy
    /// ([`Options::expand`]).
    every_span: bool,
    /// In a module built to deploy: the function that makes this one's
    /// span ([`traced_function`]), and how many parameters both take.
    traced: Option<(u32, u32)>,
    /// The `wasi.thread-spawn` import, in modules with threads.
    thread_spawn: Option<u32>,
    /// The import that wakes every thread ([`Waits`]).
    wake_all: Option<u32>,
    /// The functions `spawn` runs; a task records its callee's position here.
    spawn_targets: &'a [usize],
    /// The module uses threads: failures throw, and functions are schools.
    threaded: bool,
    /// The local holding the innermost school's task list.
    school: Option<u32>,
    /// The first codegen-added local: the function's school, then
    /// `SCRATCH_I32 - 1` i32 scratch locals and one i64.
    scratch: u32,
    /// The function's return type.
    ret: Ty,
    /// The deterministic scheduler's imports, in test builds with threads.
    sched: Option<SchedImports>,
    /// Whether the tasks are a page's ([`Options::page`]).
    paged: bool,
    /// The record and replay hooks, in recording builds with threads.
    replay: Option<ReplayImports>,
    /// In a recording build that makes a `Secret` or a `PII`: the import
    /// `ayu:replay.seal`, and the calls it surrounds (see [`crate::sealed`]).
    seal: Option<(u32, &'a std::collections::HashSet<crate::error::Span>)>,
    /// What `measure` uses, in a module with a `bench` block.
    bench: Option<BenchGen>,
    /// The global `ayu_debug`, in a module that reads it.
    debug: Option<u32>,
    /// The global `ayu_hash_seed`, in a module that reads it.
    hash_seed: Option<u32>,
    /// The globals of `ayu test --mutate`, in a module with mutation
    /// sites: the active site's, and the first of the reached bits'.
    mutants: Option<(u32, u32)>,
    /// What `run case` calls: the import `ayu:test.run_case`, or with
    /// [`Options::plain_cases`] the cases themselves, by their place.
    case_run: CaseRun<'a>,
    /// Where `run case(v)` keeps `v` while the case runs, by its Wasm type:
    /// a global each (see [`CaseCells`]).
    case_cells: &'a CaseCells,
    /// The first of the globals of the program's regions, one a site (see
    /// `src/region.rs` and [`BenchOp::RegionWorth`]).
    region_globals: u32,
    /// The task's log level (`log_level()`), in a module that logs.
    log_global: Option<u32>,
    /// In a function that says `Log`: the local that keeps its caller's
    /// level, which every way out puts back, and its own level.
    log_scope: Option<(u32, u8)>,
    /// Inside a `match` arm that may reuse its scrutinee: the reuse local and
    /// the size of an object that fits in its memory.
    reuse: Option<(u32, u32)>,
    /// All reuse locals of the function, freed at its exit if still set.
    reuse_locals: &'a [u32],
    /// Which locals of the function are borrowed (see `perceus::borrow`).
    borrowed: &'a [bool],
    /// Which parameters of each function are borrowed.
    borrowed_params: &'a [Vec<bool>],
    /// The labels open where code is being emitted, for `break` and `continue`.
    labels: &'a Labels,
    /// The program's functions, for the bodies of calls expanded in place.
    funcs: &'a [TFunc],
    /// The calls of the function that are expanded in place (see
    /// [`inlinable`]), by the call's address: the first of the Wasm locals
    /// that hold its arguments.
    inline_slots: &'a HashMap<*const TExpr, u32>,
    /// The calls of a function small enough to be expanded in place that
    /// are not, and why (see [`Expanded::find`]).
    refused: &'a HashMap<*const TExpr, Refused>,
    /// Inside a body expanded in place: the Wasm local of its parameter 0.
    inline_base: Option<u32>,
    /// The `ayu why` instrumentation, in a function it instruments.
    why: Option<WhyCtx<'a>>,
    /// The marks of the lines, in a module that has them.
    marks: Option<&'a crate::lines::Marks>,
    /// Which functions return without the cell (see [`unboxed_variants`]).
    unboxed: &'a [bool],
    /// Whether the function being emitted is one of them.
    ret_unboxed: bool,
    /// The types of blocks that give a tag and 0, 1 or 2 fields.
    ub_blocks: [u32; 3],
    /// For each function, which of its locals own their values.
    all_owners: &'a [Vec<bool>],
    /// Whether a `send` or a `recv` whose `Result` is taken apart at once
    /// gives it without a cell, as a function does.
    chan_ub: bool,
    /// The `send` or `recv` being emitted that way (see
    /// [`Ctx::unboxed_value`]), if this is one.
    ub_at: *const TExpr,
    /// Inside the body of such a function expanded in place: the depth of
    /// the block that takes what it returns.
    inline_ret: Option<u32>,
    /// For each loop that keeps the lengths of arrays in locals, those it
    /// only pushes to (see [`pushed_in`]) and those it sets elements of and
    /// does not push to (see [`set_in`]): the arrays, as the type checker
    /// numbers them, the local of each one's length, and whether the loop
    /// changes the length, which is then written to the array where the
    /// loop ends.
    len_loops: &'a HashMap<*const TExpr, Vec<(u32, u32, bool)>>,
    /// The structs that may be built in the memory of a variable of the same
    /// type that nothing reads again: each `Alloc`'s address, and the
    /// variable (see [`shells_in`]).
    /// The structs that may take the memory of a variable (see
    /// [`shells_in`]): the variable, and, for one built of the variable's
    /// fields, the first of the locals its fields are worked out into.
    shells: &'a HashMap<*const TExpr, (u32, Option<u32>)>,
    /// The variable whose memory the struct being built takes, while its
    /// fields are worked out (see [`Ctx::cell`]): a field of it read for the
    /// last time (`e.span`, from `move e`) is taken out of it or lent, and
    /// the variable stays, so that the check that follows finds it there,
    /// rather than let go of already. (If it is not used again, it is let
    /// go of with the function's other variables.)
    kept: Option<u32>,
    /// The fields of that variable that the struct keeps as they are, a bit
    /// each: they stay in it while the others are worked out, so no read of
    /// them takes them out (see [`Ctx::stays_in`]).
    stays: u64,
    /// The arrays whose lengths are in locals here, inside such loops: the
    /// Wasm local of each, and of its length.
    lens: [(u32, u32); LENS_MAX],
    lens_n: usize,
    /// The arrays that nothing else holds here, inside a loop that made
    /// sure of it where it began (see [`set_in`]): the Wasm local of each.
    owned: [u32; OWNED_MAX],
    owned_n: usize,
    /// The reads of arrays that are in bounds here, in the copy of a
    /// counted loop that runs when every one of them is (see
    /// [`in_bounds_of`]): each read's address.
    inside: [*const TExpr; INSIDE_MAX],
    inside_n: usize,
    /// The Wasm local of the array whose `push`es have room here, in the
    /// copy of a loop that runs when it has (see [`reserved_in`]), or
    /// `u32::MAX`.
    reserved: u32,
    /// There, where a `match` takes what the body returns apart: for each
    /// tag, the depth of the block that ends where that tag's arm starts
    /// (see [`Ctx::match_unboxed`]).
    arms: Option<[u32; ARMS_MAX]>,
    /// The locals a value without its cell is kept in, where one is taken
    /// apart or put in a cell: the tag and a cell (i32), then two fields (i64).
    ub: u32,
    /// The program's types, and the type of an error's provenance.
    adts: &'a [AdtDef],
    provenance: Option<Ty>,
    /// In a function that is a loop because it ends in a constructor around
    /// its own call: the loop (see [`tail_cons`]).
    cons: Option<tail_cons::ConsLoop<'a>>,
}

/// How many Wasm labels (`block`, `loop`, `if`) are open around the code
/// being emitted, counting only those around nested expressions, and the
/// labels of the enclosing loops: `break` branches to a loop's `block`, and
/// `continue` to its `loop`.
#[derive(Default)]
struct Labels {
    depth: std::cell::Cell<u32>,
    /// For each enclosing loop, innermost last: the depth of its `block` and
    /// of its `loop` label.
    loops: std::cell::RefCell<Vec<(u32, u32)>>,
}

impl Labels {
    fn open(&self, n: u32) {
        self.depth.set(self.depth.get() + n);
    }
    fn close(&self, n: u32) {
        self.depth.set(self.depth.get() - n);
    }
    /// The relative depth of the label opened at `depth`.
    fn to(&self, depth: u32) -> u32 {
        self.depth.get() - depth
    }
}

impl Ctx<'_> {
    /// The function a call runs: the one compiled for the closure it is
    /// called with, when there is one.
    fn call_target(&self, callee: Callee, args: &[TExpr]) -> u32 {
        if let Callee::Func(g) = callee
            && g < self.known.param.len()
            && let Some(closures) = self.closures
            && let Some(key) = self.known.key(g, args, closures)
            && let Some(index) = self.known.index(g, key)
        {
            return index;
        }
        self.func_index(callee)
    }

    fn func_index(&self, callee: Callee) -> u32 {
        let page = |h: u32| self.helper(HELPERS.len() as u32 + h);
        match callee {
            Callee::Builtin(Builtin::HttpSend) if self.paged => page(PAGE_SEND),
            Callee::Builtin(Builtin::ClockSleep) if self.paged => page(PAGE_SLEEP),
            Callee::Func(i) => self.import_count + i as u32,
            Callee::Pending(_) => unreachable!("unresolved call"),
            Callee::Builtin(b) => self.used_builtins.iter().position(|u| *u == b).unwrap() as u32,
        }
    }

    /// A new object of `size` bytes, a constant, with count 1. `tmp` is an
    /// i32 local to use.
    ///
    /// The allocator's first case is written out here, without the call: a
    /// freed object of this size is taken off its list (see
    /// `alloc_function`, which this must agree with; in a module with
    /// threads, off the list of the thread's cache). An empty list calls
    /// the allocator, and so does a module whose allocations are counted.
    fn alloc(&self, s: &mut InstructionSink<'_>, size: u32, tmp: u32) {
        self.alloc_cell(s, size, tmp, false);
    }

    fn alloc_cell(&self, s: &mut InstructionSink<'_>, size: u32, tmp: u32, inline_page: bool) {
        if self.counted || size > SMALL_MAX as u32 {
            s.i32_const(size as i32).call(self.alloc_index);
            return;
        }
        let rounded = size.div_ceil(8).max(1) * 8;
        if self.threaded {
            // The first case of `ayu.alloc` in a module with threads
            // ([`alloc_fast_function`], which this must agree with): an
            // object off the list of the thread's cache for this size.
            let list = mem(rounded * 2, 2);
            let count = mem(rounded * 2 + CACHE_COUNT, 2);
            s.block(BlockType::Result(ValType::I32));
            s.block(BlockType::Empty);
            s.global_get(CACHE).i32_eqz().br_if(0);
            s.global_get(CACHE)
                .i32_load(list)
                .local_tee(tmp)
                .i32_eqz()
                .br_if(0);
            if let Some(b) = self.bench {
                for (g, by) in [(b.globals, 1), (b.globals + 1, rounded as i64)] {
                    s.global_get(g).i64_const(by).i64_add().global_set(g);
                }
            }
            s.global_get(CACHE)
                .local_get(tmp)
                .i32_load(mem(0, 2))
                .i32_store(list);
            s.global_get(CACHE)
                .global_get(CACHE)
                .i32_load(count)
                .i32_const(1)
                .i32_sub()
                .i32_store(count);
            s.local_get(tmp)
                .i32_const(HEADER as i32)
                .i32_sub()
                .i32_const(1)
                .i32_store(mem(HDR_RC, 2));
            s.local_get(tmp).br(1);
            s.end();
            s.i32_const(size as i32).call(self.alloc_index);
            s.end();
            return;
        }
        let list = (FREE_LISTS + rounded / 2) as i32;
        s.i32_const(list).i32_load(mem(0, 2)).local_tee(tmp);
        s.if_(BlockType::Result(ValType::I32));
        if let Some(b) = self.bench {
            // An object taken from its list here does not reach `ayu.alloc`.
            for (g, by) in [(b.globals, 1), (b.globals + 1, rounded as i64)] {
                s.global_get(g).i64_const(by).i64_add().global_set(g);
            }
        }
        s.i32_const(list).local_get(tmp).i32_load(mem(0, 2));
        s.i32_store(mem(0, 2));
        s.local_get(tmp)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_const(1)
            .i32_store(mem(HDR_RC, 2));
        s.local_get(tmp);
        s.else_();
        if inline_page && rounded <= PAGED_MAX as u32 && self.bench.is_none() {
            // The free list is empty. Try the unused tail of the current
            // page before asking the allocator to switch pages.
            let slot = (PAGES + rounded / 2) as i32;
            let stride = (HEADER + rounded) as i32;
            s.block(BlockType::Result(ValType::I32));
            s.block(BlockType::Empty);
            s.i32_const(slot)
                .i32_load(mem(0, 2))
                .local_tee(tmp)
                .i32_eqz()
                .br_if(0);
            s.local_get(tmp)
                .i32_load(mem(PAGE_UNUSED, 2))
                .local_get(tmp)
                .i32_const(PAGE - stride)
                .i32_add()
                .i32_gt_u()
                .br_if(0);
            s.local_get(tmp)
                .local_get(tmp)
                .i32_load(mem(PAGE_UNUSED, 2))
                .local_tee(tmp)
                .i32_const(stride)
                .i32_add()
                .i32_store(mem(PAGE_UNUSED, 2));
            s.local_get(tmp)
                .i32_const(rounded as i32)
                .i32_store(mem(HDR_SIZE, 2));
            s.local_get(tmp).i32_const(1).i32_store(mem(HDR_RC, 2));
            s.local_get(tmp).i32_const(HEADER as i32).i32_add().br(1);
            s.end();
            s.i32_const(size as i32).call(self.alloc_index);
            s.end();
        } else {
            s.i32_const(size as i32).call(self.alloc_index);
        }
        s.end();
    }

    /// The Wasm local index of the type checker's local `i`. Parameters of type
    /// `()` have no Wasm parameter, so later indices shift down. (Other locals
    /// of type `()` keep an unused slot.)
    fn local(&self, i: u32) -> u32 {
        if let Some(base) = self.inline_base {
            return base + i;
        }
        let units = self
            .params
            .iter()
            .take(i as usize)
            .filter(|t| self.vt(**t).is_none())
            .count();
        i - units as u32
    }

    /// Takes the lock of the channel in local `ch`.
    fn lock(&self, s: &mut InstructionSink<'_>, ch: u32) {
        if let Some(r) = self.replay {
            s.local_get(ch).call(r.lock);
        }
        s.block(BlockType::Empty);
        if self.sched.is_none() {
            // Free to held, the usual case, without a waiter to wake later.
            s.local_get(ch)
                .i32_const(0)
                .i32_const(1)
                .i32_atomic_rmw_cmpxchg(mem(CHAN_LOCK, 2))
                .i32_eqz()
                .br_if(0);
            // Held: mark it as waited for (2), which `unlock` reads. Whoever
            // takes it this way leaves the mark, as others may still wait.
            s.loop_(BlockType::Empty);
            s.local_get(ch)
                .i32_const(2)
                .i32_atomic_rmw_xchg(mem(CHAN_LOCK, 2))
                .i32_eqz()
                .br_if(1);
            // Short, and no cancellation ends it. With a timeout: greent
            // was measured to take longer over a wait without one here
            // (a pipeline of four workers on two cores, 47 ms to 87 ms).
            s.local_get(ch).i32_const(2).i64_const(JOIN_WAIT_NS);
            emit_wait(s, None, CHAN_LOCK, false, WaitFor::Lock);
            s.drop().br(0);
            s.end();
        } else {
            s.loop_(BlockType::Empty);
            s.local_get(ch)
                .i32_const(0)
                .i32_const(1)
                .i32_atomic_rmw_cmpxchg(mem(CHAN_LOCK, 2))
                .i32_eqz()
                .br_if(1);
            s.local_get(ch).i32_const(1).i64_const(JOIN_WAIT_NS);
            emit_wait(s, self.sched, CHAN_LOCK, false, WaitFor::Lock);
            s.drop().br(0);
            s.end();
        }
        s.end();
        if let Some(r) = self.replay {
            s.local_get(ch).call(r.locked);
        }
    }

    /// Frees the lock of the channel in local `ch`, and wakes a thread that
    /// waits for it if `lock` marked one. Under the deterministic scheduler
    /// every unlock tells the scheduler, which may switch threads there.
    fn unlock(&self, s: &mut InstructionSink<'_>, ch: u32) {
        if self.sched.is_none() {
            s.local_get(ch)
                .i32_const(0)
                .i32_atomic_rmw_xchg(mem(CHAN_LOCK, 2))
                .i32_const(2)
                .i32_eq();
            s.if_(BlockType::Empty);
            s.local_get(ch).i32_const(1);
            emit_notify(s, None, CHAN_LOCK);
            s.drop();
            s.end();
            return;
        }
        s.local_get(ch)
            .i32_const(0)
            .i32_atomic_store(mem(CHAN_LOCK, 2));
        s.local_get(ch).i32_const(1);
        emit_notify(s, self.sched, CHAN_LOCK);
        s.drop();
    }

    /// Pushes the address of the slot for counter `counter` of channel `ch`
    /// (the address plus `CHAN_BUF` is the slot).
    fn slot(&self, s: &mut InstructionSink<'_>, ch: u32, counter: u32) {
        s.local_get(ch);
        s.local_get(ch)
            .i64_atomic_load(mem(counter, 3))
            .local_get(ch)
            .i64_load32_u(mem(CHAN_SLOTS, 2))
            .i64_rem_u()
            .i32_wrap_i64()
            .i32_const(3)
            .i32_shl()
            .i32_add();
    }

    /// Receives from channel `ch` (counter in local `n`): waits for a value of
    /// type `ty`, which `store` takes from the stack. If the channel is closed
    /// and empty, runs `closed` while nested in an `if`, a loop and a block.
    ///
    /// If the task is cancelled instead of waiting, runs `cancelled`, nested
    /// the same way.
    #[allow(clippy::too_many_arguments)]
    fn receive(
        &self,
        s: &mut InstructionSink<'_>,
        ch: u32,
        n: u32,
        ty: Ty,
        store: &dyn Fn(&mut InstructionSink<'_>),
        closed: &dyn Fn(&mut InstructionSink<'_>),
        cancelled: &dyn Fn(&mut InstructionSink<'_>),
    ) {
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        self.lock(s, ch);
        s.local_get(ch)
            .i64_atomic_load(mem(CHAN_TAIL, 3))
            .local_get(ch)
            .i64_atomic_load(mem(CHAN_HEAD, 3))
            .i64_ne();
        s.if_(BlockType::Empty);
        self.slot(s, ch, CHAN_HEAD);
        self.load(s, ty, CHAN_BUF);
        store(s);
        self.bump_counter(s, ch, CHAN_HEAD, n);
        self.unlock(s, ch);
        self.notify(s, ch, CHAN_HEAD);
        s.br(2);
        s.end();
        s.local_get(ch).i32_load8_u(mem(CHAN_CLOSED, 0));
        s.if_(BlockType::Empty);
        self.unlock(s, ch);
        closed(s);
        s.end();
        // Empty: sleep until something is sent or the channel is closed.
        s.local_get(ch)
            .i64_atomic_load(mem(CHAN_STATE, 3))
            .local_set(n);
        self.unlock(s, ch);
        // Checked after the unlock, which may switch threads under the
        // deterministic scheduler: nothing runs between it and the wait.
        self.cancel_check(s, CANCEL_CHECK, &|s| {
            s.local_get(ch).i32_const(CHAN_STATE as i32).i32_add();
        });
        s.if_(BlockType::Empty);
        cancelled(s);
        s.end();
        self.wait_counter(s, ch, CHAN_TAIL, n);
        s.br(0);
        s.end().end();
    }

    /// Bumps the global send count and wakes any `select` sleeping on it,
    /// if there is one: a send in a program with no `select` asleep only
    /// reads [`SELECT_SLEEPERS`], and writes nothing that every other
    /// thread's sends would wait for.
    ///
    /// No wake is lost. The sender has put its value in the channel
    /// before it reads the sleepers; a `select` counts itself, reads the
    /// send count and then looks at its channels again before it sleeps on
    /// that count. The loads and stores are sequentially consistent, so
    /// either the `select` finds the value, or the sender finds the
    /// `select` counted, and bumps the count after the `select` read it.
    fn wake_selects(&self, s: &mut InstructionSink<'_>) {
        self.if_sleepers(s, &|s| {
            s.i32_const(SELECT_SLEEPERS as i32);
        });
        s.i32_const(0)
            .i32_const(1)
            .i32_atomic_rmw_add(mem(SEND_COUNT, 2))
            .drop();
        s.i32_const(0).i32_const(-1);
        emit_notify(s, self.sched, SEND_COUNT);
        s.drop();
        self.end_if_sleepers(s);
    }

    /// Adds `by` to the count of sleepers at the address `at` leaves. Under
    /// the deterministic scheduler nothing is counted: every change wakes.
    fn count_sleeper(
        &self,
        s: &mut InstructionSink<'_>,
        at: &dyn Fn(&mut InstructionSink<'_>),
        by: i32,
    ) {
        if self.sched.is_some() {
            return;
        }
        at(s);
        s.i32_const(by).i32_atomic_rmw_add(mem(0, 2)).drop();
    }

    /// Opens an `if` that runs only when the count at the address `at`
    /// leaves is not zero; [`Ctx::end_if_sleepers`] closes it.
    fn if_sleepers(&self, s: &mut InstructionSink<'_>, at: &dyn Fn(&mut InstructionSink<'_>)) {
        if self.sched.is_some() {
            return;
        }
        at(s);
        s.i32_atomic_load(mem(0, 2)).if_(BlockType::Empty);
    }

    fn end_if_sleepers(&self, s: &mut InstructionSink<'_>) {
        if self.sched.is_none() {
            s.end();
        }
    }

    /// Sleeps until the channel's state word differs from the i64 in local
    /// `seen`; a receiver waits for `CHAN_TAIL` to move, a sender for `CHAN_HEAD`.
    fn wait_counter(&self, s: &mut InstructionSink<'_>, ch: u32, counter: u32, seen: u32) {
        let sleepers = |s: &mut InstructionSink<'_>| {
            s.local_get(ch).i32_const(CHAN_SLEEPERS as i32).i32_add();
        };
        self.count_sleeper(s, &sleepers, 1);
        s.local_get(ch).local_get(seen);
        self.waits().timeout(s, true);
        let what = if counter == CHAN_HEAD {
            WaitFor::Send
        } else {
            WaitFor::Recv
        };
        emit_wait(s, self.sched, CHAN_STATE, true, what);
        s.drop();
        self.count_sleeper(s, &sleepers, -1);
    }

    /// Counts a change to the channel's state. Must hold the lock.
    fn bump_changes(&self, s: &mut InstructionSink<'_>, ch: u32) {
        s.local_get(ch)
            .i32_const(1)
            .i32_atomic_rmw_add(mem(CHAN_CHANGES, 2))
            .drop();
    }

    /// Adds one to channel counter `counter`, leaving the new value in local `out`,
    /// and wakes everyone waiting on it. Must hold the lock.
    fn bump_counter(&self, s: &mut InstructionSink<'_>, ch: u32, counter: u32, out: u32) {
        s.local_get(ch)
            .local_get(ch)
            .i64_atomic_load(mem(counter, 3))
            .i64_const(1)
            .i64_add()
            .local_tee(out)
            .i64_atomic_store(mem(counter, 3));
        self.bump_changes(s, ch);
    }

    /// Wakes the threads sleeping on the channel's state, and for `CHAN_HEAD`
    /// also unbuffered senders waiting for their value to be taken.
    fn notify(&self, s: &mut InstructionSink<'_>, ch: u32, counter: u32) {
        if counter == CHAN_HEAD {
            self.if_sleepers(s, &|s| {
                s.local_get(ch).i32_const(CHAN_HANDOFFS as i32).i32_add();
            });
            s.local_get(ch).i32_const(-1);
            emit_notify(s, self.sched, CHAN_HEAD);
            s.drop();
            self.end_if_sleepers(s);
        }
        self.if_sleepers(s, &|s| {
            s.local_get(ch).i32_const(CHAN_SLEEPERS as i32).i32_add();
        });
        s.local_get(ch).i32_const(-1);
        emit_notify(s, self.sched, CHAN_STATE);
        s.drop();
        self.end_if_sleepers(s);
    }

    /// `wasi_thread_start(tid, task)`: runs the task's function with its
    /// arguments, stores the result, marks the task done and wakes joiners.
    fn thread_start(&self, funcs: &[TFunc], why: Option<(u32, u32)>) -> Function {
        let mut f = Function::new([(1, ValType::I32), (1, ValType::I64), (3, ValType::I32)]);
        let mut s = f.instructions();
        let task = 1;
        let cache = 2;
        let head = 3;
        let [cell, object, size] = [4, 5, 6];
        s.local_get(task).global_set(self.me());
        // (A page's tasks are in one instance: its cache is theirs.)
        if !self.paged {
            enter_cache(&mut s, self.alloc_index, cache, head);
        }
        if self.deadlines() {
            // The tasks it spawns are cancelled at its deadline too.
            s.local_get(task)
                .i64_load(mem(TASK_DEADLINE, 3))
                .global_set(self.deadline_global());
        }
        if let Some(g) = self.log_global {
            // It logs as the call that spawned it would.
            s.local_get(task).i32_load(mem(TASK_LOG, 2)).global_set(g);
        }
        // A failure in the task is caught here and recorded for `join`.
        s.block(BlockType::Empty);
        s.try_table(
            BlockType::Empty,
            [Catch::One {
                tag: FAIL_TAG,
                label: 0,
            }],
        );
        for (case, &fi) in self.spawn_targets.iter().enumerate() {
            let func = &funcs[fi];
            s.local_get(task)
                .i32_load(mem(TASK_CASE, 2))
                .i32_const(case as i32)
                .i32_eq();
            s.if_(BlockType::Empty);
            if let Some((site, chan)) = why {
                s.i32_const(site as i32).local_get(task).call(chan);
            }
            s.local_get(task); // the address of the result
            for (i, ty) in func.params.iter().enumerate() {
                if self.vt(*ty).is_some() {
                    s.local_get(task);
                    self.load(&mut s, *ty, TASK_ARGS + SLOT * i as u32);
                }
            }
            s.call(self.func_index(Callee::Func(fi)));
            self.store(&mut s, func.ret, TASK_RESULT);
            s.end();
        }
        // Before the task says it has ended: whoever waited for it may
        // read the counts next.
        self.bench_leave(&mut s);
        s.local_get(task)
            .i32_const(1)
            .i32_atomic_store(mem(TASK_STATE, 2));
        s.local_get(task).i32_const(-1); // wake every waiter
        emit_notify(&mut s, self.sched, TASK_STATE);
        s.drop();
        self.drop_task_ref(&mut s, task);
        if self.paged {
            self.leave_task(&mut s);
        } else {
            give_back(&mut s, cell, object, size, true);
            leave_cache(&mut s, cache, head);
        }
        s.return_();
        s.end(); // try_table
        s.end(); // block: the task failed
        s.local_get(task)
            .global_get(FAIL_SITE)
            .i32_store(mem(TASK_SITE, 2));
        s.local_get(task)
            .global_get(FAIL_VALUES[0])
            .i64_store(mem(TASK_LEFT, 3));
        s.local_get(task)
            .global_get(FAIL_VALUES[1])
            .i64_store(mem(TASK_RIGHT, 3));
        self.bench_leave(&mut s);
        s.local_get(task)
            .i32_const(2)
            .i32_atomic_store(mem(TASK_STATE, 2));
        s.i32_const(0)
            .i32_const(1)
            .i32_atomic_rmw_add(mem(FAILURES, 2))
            .drop();
        s.local_get(task).i32_const(-1);
        emit_notify(&mut s, self.sched, TASK_STATE);
        s.drop();
        self.drop_task_ref(&mut s, task);
        if self.paged {
            self.leave_task(&mut s);
        } else {
            give_back(&mut s, cell, object, size, true);
            leave_cache(&mut s, cache, head);
        }
        s.end();
        f
    }

    /// At the end of a page's task: the globals of the running task as they
    /// are when none runs, for the event or the job that is next.
    fn leave_task(&self, s: &mut InstructionSink<'_>) {
        s.i32_const(0).global_set(self.me());
        s.i32_const(0).global_set(FAIL_SITE);
        s.i64_const(0).global_set(self.deadline_global());
        if let Some(g) = self.log_global {
            s.i32_const(LOG_NONE).global_set(g);
        }
    }

    /// The thread running a task drops its reference when the task ends.
    fn drop_task_ref(&self, s: &mut InstructionSink<'_>, task: u32) {
        if let Some(d) = self.rc.and_then(|r| r.task_drop_index()) {
            s.local_get(task).call(d);
        }
    }

    /// In a function that says `Log`: keeps the caller's log level and
    /// narrows it to the function's (SPEC §6.1). Outside every such call the
    /// level is [`LOG_NONE`], and the first one sets its own; inside one, a
    /// call never widens what its caller writes.
    fn log_enter(&self, s: &mut InstructionSink<'_>) {
        let (Some(g), Some((saved, level))) = (self.log_global, self.log_scope) else {
            return;
        };
        let level = i32::from(level);
        s.global_get(g).local_set(saved);
        // The function's level where there was none, else the higher.
        s.i32_const(level);
        s.local_get(saved)
            .i32_const(level)
            .local_get(saved)
            .i32_const(level)
            .i32_gt_s()
            .select();
        s.local_get(saved).i32_const(LOG_NONE).i32_eq().select();
        s.global_set(g);
    }

    /// Puts back the caller's log level, on a way out of a function that
    /// says `Log`. Leaves the operand stack as it was.
    fn log_leave(&self, s: &mut InstructionSink<'_>) {
        if let (Some(g), Some((saved, _))) = (self.log_global, self.log_scope) {
            s.local_get(saved).global_set(g);
        }
    }

    /// Calls `ayu:trace.enter` (or `exit`) if the host turned tracing on
    /// and the program has not turned it off.
    /// Leaves the operand stack as it was, so it can follow a return value.
    fn trace_point(&self, s: &mut InstructionSink<'_>, enter: bool) {
        let Some((enter_fn, exit_fn)) = self.trace else {
            return;
        };
        if self.fn_site == 0 {
            return;
        }
        if let Some((traced, params)) = self.traced {
            // A module built to deploy: with tracing off, a function pays
            // one read of a global and a branch where it begins, and
            // nothing where it returns. No value of it is alive across a
            // call it does not make: with the calls of both trace points
            // in the function, its variables were kept in memory through
            // its loops (a dot product ran three times as long).
            //
            // With tracing on, the function hands its call to the one that
            // makes its span, which calls it back with `TRACE_ON` at
            // [`TRACE_INSIDE`]: the call that is the span's.
            if enter {
                s.global_get(TRACE_ON);
                s.if_(BlockType::Empty);
                s.global_get(TRACE_ON).i32_const(TRACE_INSIDE).i32_eq();
                s.if_(BlockType::Empty);
                s.i32_const(1).global_set(TRACE_ON);
                s.else_();
                for p in 0..params {
                    s.local_get(p);
                }
                s.call(traced).return_();
                s.end();
                s.end();
            }
            return;
        }
        s.global_get(TRACE_ON);
        s.if_(BlockType::Empty);
        // Tracing turned off costs this load and a branch (a plain load: a
        // thread that sees the change late only calls once more).
        s.i32_const(0).i32_load(mem(TRACE_OFF, 2)).i32_eqz();
        s.if_(BlockType::Empty);
        s.i32_const(self.fn_site as i32);
        s.call(if enter { enter_fn } else { exit_fn });
        s.end();
        s.end();
    }

    /// What the range analysis proves in the body of `f` written in place of
    /// the call `e`, and there only.
    fn ranges_in(&self, f: &TFunc, e: &TExpr) -> Ranges {
        self.ranges.expanded(self.types, f, e, &|x: &TExpr| {
            let at = (SiteKind::Overflow, x.span.file, x.span.line, x.span.col);
            self.arith.contains_key(&at)
        })
    }

    /// Which way `e`, an `if`, always goes, if the range analysis knows it.
    /// (Not where `ayu why` writes down which way it went.)
    fn decided(&self, e: &TExpr) -> Option<bool> {
        // A page with tasks opens no region (see `RegionWorth`): the copy
        // of the statements that runs in one is left out.
        if self.paged
            && let TExprKind::If(c, ..) = &e.kind
            && matches!(c.kind, TExprKind::Bench(BenchOp::RegionWorth, _))
        {
            return Some(false);
        }
        if self.why.is_some() {
            return None;
        }
        self.ranges.decided(e)
    }

    /// The site of the `kind` check of the arithmetic `e`, if it has one: an
    /// operation the range analysis proved has none.
    fn arith_site(&self, kind: SiteKind, e: &TExpr) -> Option<u32> {
        let site = arith_site(self.arith, self.ranges, kind, e);
        if let Some(site) = site {
            self.site(site);
            self.why_kept(site, e);
        }
        site
    }

    /// The site of the bounds check of `e`, an element's read, unless it
    /// needs none (see [`Ctx::is_inside`]).
    fn bounds_site(&self, e: &TExpr, site: u32) -> Option<u32> {
        if self.is_inside(e) {
            return None;
        }
        self.why_kept(site, e);
        Some(site)
    }

    /// Notes, in a module with its lines, what the range analysis found
    /// the operands of `e` may be, whose check of `site` is made: why it
    /// could not leave the check out (`ayu check --costs`, SPEC §12.7).
    fn why_kept(&self, site: u32, e: &TExpr) {
        if let Some(marks) = self.marks
            && let Some(operands) = self.ranges.operands(e)
        {
            marks.why(site, operands);
        }
    }

    /// `l / r` or `l % r` on Ints: a divisor of 0 fails at the division's
    /// site, and so does `MIN / -1` or `MIN % -1` at its overflow site. A
    /// divisor known when compiling needs fewer checks, or none, and so does
    /// one whose range excludes 0 (or a dividend that cannot be `MIN`).
    fn divide(&self, s: &mut InstructionSink<'_>, op: BinOp, l: &TExpr, r: &TExpr, e: &TExpr) {
        let (lhs, rhs) = (self.rc_scratch + 2, self.rc_scratch + 3);
        // Operands that cannot be negative divide as unsigned numbers,
        // which by a constant needs no correction for a negative dividend.
        let unsigned = self.ranges.unsigned_division(e);
        let wasm_op = |s: &mut InstructionSink<'_>| {
            match (op == BinOp::Div, unsigned) {
                (true, false) => s.i64_div_s(),
                (true, true) => s.i64_div_u(),
                (false, false) => s.i64_rem_s(),
                (false, true) => s.i64_rem_u(),
            };
        };
        let overflow = self.arith_site(SiteKind::Overflow, e);
        match const_int(r) {
            Some(c) if c != 0 && c != -1 => {
                self.expr(s, l);
                s.i64_const(c);
                wasm_op(s);
                return;
            }
            Some(-1) if let Some(site) = overflow => {
                self.expr(s, l);
                s.local_tee(lhs).i64_const(i64::MIN).i64_eq();
                s.if_(BlockType::Empty);
                self.fail(s, site);
                s.end();
                if op == BinOp::Div {
                    s.i64_const(0).local_get(lhs).i64_sub();
                } else {
                    s.i64_const(0);
                }
                return;
            }
            _ => {}
        }
        self.expr(s, l);
        self.expr(s, r);
        let zero = !self.ranges.nonzero_divisor(e);
        if !zero && overflow.is_none() {
            wasm_op(s);
            return;
        }
        s.local_set(rhs).local_set(lhs);
        if zero {
            s.local_get(rhs).i64_eqz().if_(BlockType::Empty);
            match self.arith_site(SiteKind::Divide, e) {
                Some(site) => self.fail(s, site),
                None => {
                    s.unreachable();
                }
            }
            s.end();
        }
        if let Some(site) = overflow {
            s.local_get(rhs).i64_const(-1).i64_eq();
            s.local_get(lhs).i64_const(i64::MIN).i64_eq();
            s.i32_and().if_(BlockType::Empty);
            self.fail(s, site);
            s.end();
        }
        s.local_get(lhs).local_get(rhs);
        wasm_op(s);
    }

    /// `l op r` for `+`, `-` or `*` on Ints, failing at `site` when the
    /// result does not fit in 64 bits. Wasm has no overflow flag, so:
    ///
    /// - `x + c` and `x - c`, with `c` known when compiling, overflowed when
    ///   the result went the wrong way from `x` (below it for `x + 1`): one
    ///   comparison of two values, with no 64-bit constant to load;
    /// - `c - x` and `x * c` fit when `x` lies in a range (one comparison, or
    ///   a subtraction and an unsigned one);
    /// - `a + b` overflowed when the result's sign differs from both
    ///   operands', `((a ^ r) & (b ^ r)) < 0`; `a - b` when it differs from
    ///   `a`'s and `a`'s differs from `b`'s, `((a ^ b) & (a ^ r)) < 0`;
    /// - `a * b` cannot overflow when both fit in 32 bits, which one test
    ///   finds; otherwise it overflowed when `r / a != b` (or `a` is -1 and
    ///   `b` is MIN), off the common path.
    fn checked_arith(
        &self,
        s: &mut InstructionSink<'_>,
        op: BinOp,
        l: &TExpr,
        r: &TExpr,
        site: u32,
    ) {
        let (a, b, res) = (
            self.rc_scratch + 2,
            self.rc_scratch + 3,
            self.rc_scratch + 4,
        );
        let wasm_op = |s: &mut InstructionSink<'_>| {
            match op {
                BinOp::Add => s.i64_add(),
                BinOp::Sub => s.i64_sub(),
                _ => s.i64_mul(),
            };
        };
        let known = match (const_int(l), const_int(r)) {
            (_, Some(c)) => Some((l, c, false)),
            (Some(c), _) if op != BinOp::Sub => Some((r, c, false)),
            (Some(c), _) => Some((r, c, true)),
            _ => None,
        };
        let fail_if = |s: &mut InstructionSink<'_>| {
            s.if_(BlockType::Empty);
            self.fail(s, site);
            s.end();
        };
        match known {
            Some((_, 0, false)) if op != BinOp::Mul => {
                // `x + 0` and `x - 0`.
                self.expr(s, l);
                self.expr(s, r);
                wasm_op(s);
            }
            Some((x, c, false)) if op != BinOp::Mul => {
                self.expr(s, x);
                s.local_tee(a).i64_const(c);
                wasm_op(s);
                s.local_tee(res).local_get(a);
                // Adding a positive number (or taking away a negative one)
                // must not give less.
                if (op == BinOp::Add) == (c > 0) {
                    s.i64_lt_s();
                } else {
                    s.i64_gt_s();
                }
                fail_if(s);
                s.local_get(res);
            }
            Some((x, c, left)) => {
                self.expr(s, x);
                s.local_set(a);
                let (lo, hi) = fitting_operand(op, c, left);
                let (min, max) = (i64::MIN as i128, i64::MAX as i128);
                if lo > min || hi < max {
                    s.local_get(a);
                    if lo <= min {
                        s.i64_const(hi as i64).i64_gt_s();
                    } else if hi >= max {
                        s.i64_const(lo as i64).i64_lt_s();
                    } else {
                        s.i64_const(lo as i64)
                            .i64_sub()
                            .i64_const((hi - lo) as i64)
                            .i64_gt_u();
                    }
                    fail_if(s);
                }
                // `x * 3`, `x * 5`, `x * 9`, `x * 17`, which fit (checked
                // above): `(x << k) + x`. Cranelift makes that one add of a
                // shifted operand, where the multiply takes longer: 3n + 1
                // in `collatz` of `bench/` ran 2.8% faster.
                let shift = (op == BinOp::Mul && c > 2 && (c - 1).count_ones() == 1 && c <= 17)
                    .then(|| (c - 1).trailing_zeros());
                if let Some(k) = shift {
                    s.local_get(a).i64_const(k as i64).i64_shl();
                    s.local_get(a).i64_add();
                } else if left {
                    s.i64_const(c).local_get(a);
                    wasm_op(s);
                } else {
                    s.local_get(a).i64_const(c);
                    wasm_op(s);
                }
            }
            None => {
                self.expr(s, l);
                self.expr(s, r);
                s.local_set(b).local_set(a);
                s.local_get(a).local_get(b);
                wasm_op(s);
                s.local_tee(res);
                match op {
                    BinOp::Add => {
                        s.local_get(a).local_get(res).i64_xor();
                        s.local_get(b).local_get(res).i64_xor();
                        s.i64_and().i64_const(0).i64_lt_s();
                        fail_if(s);
                    }
                    BinOp::Sub => {
                        s.local_get(a).local_get(b).i64_xor();
                        s.local_get(a).local_get(res).i64_xor();
                        s.i64_and().i64_const(0).i64_lt_s();
                        fail_if(s);
                    }
                    _ => {
                        let half = 1i64 << 31;
                        s.local_get(a).i64_const(half).i64_add();
                        s.local_get(b).i64_const(half).i64_add();
                        s.i64_or().i64_const(u32::MAX as i64).i64_gt_u();
                        s.if_(BlockType::Empty);
                        s.local_get(a).i64_const(-1).i64_eq();
                        s.if_(BlockType::Result(ValType::I32));
                        s.local_get(b).i64_const(i64::MIN).i64_eq();
                        s.else_();
                        s.local_get(a).i64_eqz();
                        s.if_(BlockType::Result(ValType::I32));
                        s.i32_const(0);
                        s.else_();
                        s.local_get(res)
                            .local_get(a)
                            .i64_div_s()
                            .local_get(b)
                            .i64_ne();
                        s.end();
                        s.end();
                        fail_if(s);
                        s.end();
                    }
                }
            }
        }
    }

    /// Records `site` as the failure and traps.
    fn fail(&self, s: &mut InstructionSink<'_>, site: u32) {
        self.site(site);
        s.i32_const(site as i32);
        if self.threaded {
            s.call(self.helper(FAIL));
        } else {
            s.global_set(FAIL_SITE);
        }
        s.unreachable();
    }

    /// Notes that the code uses `site` (see `used_sites`).
    fn site(&self, site: u32) {
        self.used_sites.borrow_mut().insert(site);
        self.remark(Remark::Check(site));
    }

    /// Runs `write`, which writes a loop as it is for when the copy before
    /// it, without the checks, cannot run: what it costs is not told, as
    /// the other is the one that runs.
    fn unsaid(&self, write: impl FnOnce()) {
        match self.marks {
            Some(marks) => marks.unsaid(write),
            None => write(),
        }
    }

    /// Notes `remark` of the line the code is from, in a module that has
    /// the marks.
    fn remark(&self, remark: Remark) {
        if let Some(marks) = self.marks {
            marks.remark(remark);
        }
    }

    fn helper(&self, h: u32) -> u32 {
        self.alloc_index + 1 + h
    }

    /// The global that holds the running thread's task.
    fn me(&self) -> u32 {
        task_global(self.trace.is_some())
    }

    /// The global that holds the deadline of the tasks the thread spawns.
    fn deadline_global(&self) -> u32 {
        deadline_global(self.trace.is_some())
    }

    /// Whether the module has school deadlines (SPEC §8.2).
    fn deadlines(&self) -> bool {
        self.used_builtins.contains(&Builtin::ClockDeadline)
    }

    fn waits(&self) -> Waits {
        Waits {
            wake_all: self.wake_all,
            me: self.me(),
            deadlines: self.deadlines(),
        }
    }

    /// See [`emit_cancel_check`]; `kind` is the check's for a recording
    /// (`CANCEL_CHECK` or `CANCEL_WAIT`).
    fn cancel_check(
        &self,
        s: &mut InstructionSink<'_>,
        kind: i32,
        addr: &dyn Fn(&mut InstructionSink<'_>),
    ) {
        let decide = self.replay.map(|r| (r.cancelled, kind));
        emit_cancel_check(s, self.me(), self.helper(CANCELLED), decide, addr);
    }

    /// Leaves `Ok(value)` of the `Result` type `ty`, with the value in local
    /// `value` (of the type checker's numbering), if it has one.
    fn wrap_ok(
        &self,
        s: &mut InstructionSink<'_>,
        ty: Ty,
        value: Option<u32>,
        cancel: &Cancellable,
    ) {
        let obj = self.local(cancel.result);
        self.alloc(s, ENUM_HEADER + SLOT, obj);
        s.local_tee(obj).i32_const(0).i32_store(mem(0, 2));
        if let Some(v) = value {
            let TyKind::Adt(_, xs) = self.types.kind(ty) else {
                unreachable!("a Result")
            };
            let plain = xs[0];
            if self.vt(plain).is_some() {
                s.local_get(obj).local_get(self.local(v));
                self.store(s, plain, ENUM_HEADER);
            }
        }
        s.local_get(obj);
    }

    fn is_task(&self, ty: Ty) -> bool {
        matches!(self.types.kind(ty), TyKind::Adt(a, _) if *a == crate::typeck::TASK)
    }

    /// Ends the school whose list is in local `list`, with the school's result
    /// (of type `ty`) on the stack, and leaves the result there.
    fn end_school(&self, s: &mut InstructionSink<'_>, list: u32, ty: Ty) {
        let keep = self.scratch + 1;
        let wide = self.scratch + SCRATCH_I32;
        let float = self.vt(ty) == Some(ValType::F64);
        let single = self.vt(ty) == Some(ValType::F32);
        if single {
            s.i32_reinterpret_f32();
        }
        let saved = match self.vt(ty) {
            Some(ValType::I64 | ValType::F64) => Some(wide),
            Some(_) => Some(keep),
            None => None,
        };
        if float {
            s.i64_reinterpret_f64();
        }
        if let Some(l) = saved {
            s.local_set(l);
        }
        s.local_get(list);
        if self.is_task(ty) {
            s.local_get(keep);
        } else {
            s.i32_const(0);
        }
        s.call(self.helper(SCHOOL_END));
        if let Some(l) = saved {
            s.local_get(l);
        }
        if float {
            s.f64_reinterpret_i64();
        }
        if single {
            s.f32_reinterpret_i32();
        }
    }

    /// The end of a function's own school, before it returns.
    fn end_function_school(&self, s: &mut InstructionSink<'_>) {
        if self.school.is_some() {
            self.end_school(s, self.scratch, self.ret);
        }
    }

    /// With a task on the stack: if it is unowned, links it into the current school.
    fn adopt(&self, s: &mut InstructionSink<'_>) {
        let (Some(list), keep) = (self.school, self.scratch + 1) else {
            return;
        };
        s.local_tee(keep)
            .local_get(list)
            .call(self.helper(ADOPT))
            .local_set(list);
        s.local_get(keep);
    }

    /// Fails with `site` unless `cond` holds.
    fn check(&self, s: &mut InstructionSink<'_>, site: u32, cond: &TExpr) {
        self.expr(s, cond);
        s.i32_eqz();
        s.if_(BlockType::Empty);
        self.fail(s, site);
        s.end();
    }

    fn vt(&self, ty: Ty) -> Option<ValType> {
        val_type(self.types, ty)
    }

    /// Loads a field from the address on the stack. Fields of type () have no value.
    fn load(&self, s: &mut InstructionSink<'_>, ty: Ty, offset: u32) {
        match self.vt(ty) {
            Some(ValType::I64) => s.i64_load(mem(offset, 3)),
            Some(ValType::F64) => s.f64_load(mem(offset, 3)),
            Some(ValType::F32) => s.f32_load(mem(offset, 2)),
            Some(_) => s.i32_load(mem(offset, 2)),
            None => s.drop(),
        };
    }

    fn store(&self, s: &mut InstructionSink<'_>, ty: Ty, offset: u32) {
        match self.vt(ty) {
            Some(ValType::I64) => s.i64_store(mem(offset, 3)),
            Some(ValType::F64) => s.f64_store(mem(offset, 3)),
            Some(ValType::F32) => s.f32_store(mem(offset, 2)),
            Some(_) => s.i32_store(mem(offset, 2)),
            None => s.drop(), // only the address is on the stack
        };
    }

    /// Emits `e` and drops its value, if it has one.
    fn stmt(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        self.expr(s, e);
        if self.managed(e.ty) {
            self.drop_value(s, e.ty);
        } else if self.vt(e.ty).is_some() {
            s.drop();
        }
    }

    // ------------------------------------------------ reference counting

    /// Whether values of `ty` are reference counted in this module.
    fn managed(&self, ty: Ty) -> bool {
        self.rc.is_some() && managed(self.types, ty)
    }

    /// Adds a reference to the object on the stack (which stays on the stack).
    ///
    /// Written out where it is: as `ayu.dup` does, the count of an object
    /// that is there and not static goes up by one (in one step, in a
    /// module with threads). A call for so little was a good part of what
    /// it cost (a program that passes strings and arrays around adds
    /// references more than anything else: `routes` in `bench/` −7%).
    fn dup(&self, s: &mut InstructionSink<'_>, ty: Ty) {
        if let Some(rc) = self.rc
            && managed(self.types, ty)
        {
            if self.types.is_word(ty) {
                let w = self.word + 2;
                s.local_tee(w);
                is_cell(s);
                s.if_(BlockType::Empty);
                if self.dup_scratch.is_none() {
                    s.local_get(w).i32_wrap_i64().call(rc.dup_index()).drop();
                } else if self.threaded {
                    // A static object's count is below 0 and never changes,
                    // so it is read as it is; another thread may change
                    // the count of any other, so one is added in one step.
                    s.local_get(w)
                        .i32_wrap_i64()
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .i32_load(mem(HDR_RC, 2))
                        .i32_const(0)
                        .i32_ge_s()
                        .if_(BlockType::Empty);
                    s.local_get(w)
                        .i32_wrap_i64()
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .i32_const(1)
                        .i32_atomic_rmw_add(mem(HDR_RC, 2))
                        .drop();
                    s.end();
                } else {
                    let count = self.word;
                    s.local_get(w)
                        .i32_wrap_i64()
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .i32_load(mem(HDR_RC, 2))
                        .local_tee(count)
                        .i32_const(0)
                        .i32_ge_s()
                        .if_(BlockType::Empty);
                    s.local_get(w)
                        .i32_wrap_i64()
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .local_get(count)
                        .i32_const(1)
                        .i32_add()
                        .i32_store(mem(HDR_RC, 2));
                    s.end();
                }
                s.end();
                s.local_get(w);
                return;
            }
            match self.dup_scratch {
                Some(d) if self.threaded => {
                    // (As above.)
                    s.local_tee(d).if_(BlockType::Empty);
                    s.local_get(d)
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .i32_load(mem(HDR_RC, 2))
                        .i32_const(0)
                        .i32_ge_s()
                        .if_(BlockType::Empty);
                    s.local_get(d)
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .i32_const(1)
                        .i32_atomic_rmw_add(mem(HDR_RC, 2))
                        .drop();
                    s.end().end();
                    s.local_get(d);
                }
                Some(d) => {
                    s.local_tee(d).if_(BlockType::Empty);
                    s.local_get(d)
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .i32_load(mem(HDR_RC, 2))
                        .i32_const(0)
                        .i32_ge_s()
                        .if_(BlockType::Empty);
                    s.local_get(d)
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .local_get(d)
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .i32_load(mem(HDR_RC, 2))
                        .i32_const(1)
                        .i32_add()
                        .i32_store(mem(HDR_RC, 2));
                    s.end().end();
                    s.local_get(d);
                }
                None => {
                    s.call(rc.dup_index());
                }
            }
        }
    }

    /// Drops the reference on the stack.
    fn drop_value(&self, s: &mut InstructionSink<'_>, ty: Ty) {
        match self.rc {
            Some(rc) if managed(self.types, ty) => {
                s.call(rc.drop_index(ty));
            }
            _ => {
                s.drop();
            }
        }
    }

    /// The variable and the number of a branch that only adds a number
    /// known when compiling to an `Int` variable, or takes one from it
    /// (`n = n + 1`), where the sum needs no check: `(n, 1)`.
    fn added_under(&self, then: &TExpr) -> Option<(u32, i64)> {
        let stmt = match &then.kind {
            TExprKind::Block(stmts, None) if stmts.len() == 1 => &stmts[0],
            TExprKind::Block(stmts, Some(tail)) if stmts.is_empty() => tail,
            TExprKind::Block(..) => return None,
            _ => then,
        };
        let TExprKind::SetLocal(i, v) = &stmt.kind else {
            return None;
        };
        let TExprKind::Binary(op @ (BinOp::Add | BinOp::Sub), l, r) = &v.kind else {
            return None;
        };
        let (TExprKind::Local(from), TExprKind::Int(by)) = (&l.kind, &r.kind) else {
            return None;
        };
        let plain = from == i
            && self.local_ty(*i) == Types::INT
            && self.borrowed.get(*i as usize) != Some(&true)
            && arith_site(self.arith, self.ranges, SiteKind::Overflow, v).is_none();
        let by = if *op == BinOp::Add {
            Some(*by)
        } else {
            by.checked_neg()
        };
        by.filter(|_| plain).map(|by| (*i, by))
    }

    fn local_ty(&self, i: u32) -> Ty {
        let i = i as usize;
        match self.params.get(i) {
            Some(t) => *t,
            None => self.locals[i - self.params.len()],
        }
    }

    /// Before a local that owns its value is overwritten: drops the old value.
    fn release_local(&self, s: &mut InstructionSink<'_>, i: u32) {
        let ty = self.local_ty(i);
        if self.owners.get(i as usize) == Some(&true) && self.managed(ty) {
            self.drop_local(s, self.local(i), ty);
        }
    }

    /// Drops the reference in Wasm local `local`, if it holds one. Most
    /// locals are empty when this runs (not yet assigned, or moved from), so
    /// the test for that, which the drop function would make first, is made
    /// here, without the call.
    fn drop_local(&self, s: &mut InstructionSink<'_>, local: u32, ty: Ty) {
        s.local_get(local);
        if self.types.is_word(ty) {
            is_cell(s);
        }
        s.if_(BlockType::Empty);
        s.local_get(local);
        self.drop_value(s, ty);
        s.end();
    }

    /// Pushes what a variable of type `ty` that holds nothing is.
    fn empty(&self, s: &mut InstructionSink<'_>, ty: Ty) {
        if self.types.is_word(ty) {
            s.i64_const(0);
        } else {
            s.i32_const(0);
        }
    }

    /// In a module that counts, before a reference is added to a value read
    /// out of an object: a mark with that object, which `parent` pushes
    /// (64 bits, `nop`, `drop`). Bit 32 says whether the object is shared,
    /// and bit 33 that it is the first on the way to the value (`first`).
    /// [`crate::counts`] tells them to the host, for which a reference added
    /// through a shared object is of the line that shared the object.
    fn through(
        &self,
        s: &mut InstructionSink<'_>,
        first: bool,
        parent: &dyn Fn(&mut InstructionSink<'_>),
    ) {
        if !self.counted {
            return;
        }
        parent(s);
        s.i64_extend_i32_u();
        parent(s);
        s.i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_RC, 2))
            .i32_const(1)
            .i32_gt_s()
            .i64_extend_i32_u()
            .i64_const(32)
            .i64_shl()
            .i64_or();
        if first {
            s.i64_const(1 << 33).i64_or();
        }
        s.nop().drop();
    }

    /// Pushes the address in Wasm local `local`, whose type is `ty`.
    fn address(&self, s: &mut InstructionSink<'_>, local: u32, ty: Ty) {
        s.local_get(local);
        if self.types.is_word(ty) {
            s.i32_wrap_i64();
        }
    }

    /// The Wasm local that holds the address in local `local`, whose type is
    /// `ty`: the scratch one, set here, for a word that is known to be a cell's.
    fn in_i32(&self, s: &mut InstructionSink<'_>, local: u32, ty: Ty) -> u32 {
        if !self.types.is_word(ty) {
            return local;
        }
        s.local_get(local).i32_wrap_i64().local_set(self.word);
        self.word
    }

    /// How the field at `offset` of a value of type `ty`, of variant `tag`,
    /// is written in a path (see [`Self::value`]).
    fn step(&self, ty: Ty, tag: Option<i32>, offset: u32) -> u32 {
        match self.types.word(ty) {
            Some(w) => {
                offset
                    | if tag == Some(w.int) {
                        STEP_INT
                    } else if tag == Some(w.float) {
                        STEP_FLOAT
                    } else if tag.is_some_and(|t| w.high(t).is_some()) {
                        STEP_HELD
                    } else {
                        STEP_CELL
                    }
            }
            None => offset,
        }
    }

    /// Where field `i` is of a `ty` that a pattern with `fields` takes apart.
    fn part_place(&self, ty: Ty, base: u32, fields: &[(TPat, Ty)], i: usize) -> u32 {
        crate::layout::place(self.types, ty, base, fields.iter().map(|(_, t)| *t), i)
    }

    /// Where the field is that a `Load` with `offset` reads out of `obj`.
    fn load_place(&self, obj: &TExpr, offset: u32) -> u32 {
        crate::layout::load_place(self.types, self.adts, obj.ty, offset)
    }

    /// Whether `tag` of `ty` is a variant a word holds without a cell.
    fn in_word(&self, ty: Ty, tag: Option<i32>) -> bool {
        self.step(ty, tag, 0) & (STEP_INT | STEP_FLOAT | STEP_HELD) != 0
    }

    /// The tag of the word in the scratch i64, of type `ty`.
    fn word_tag(&self, s: &mut InstructionSink<'_>, ty: Ty) {
        let w = self.word + 2;
        let word = self.types.word(ty).expect("a type held in a word");
        s.local_get(w).i64_const(WORD_FLOAT).i64_lt_u();
        s.if_(BlockType::Result(ValType::I32));
        if word.held != 0 {
            s.local_get(w).i64_const(32).i64_shr_u().i32_wrap_i64();
            s.local_tee(self.word).if_(BlockType::Result(ValType::I32));
            s.local_get(self.word).i32_const(1).i32_sub();
            s.else_();
        }
        s.local_get(w).i32_wrap_i64().i32_load(mem(0, 2));
        if word.held != 0 {
            s.end();
        }
        s.else_();
        s.i32_const(word.int)
            .i32_const(word.float)
            .local_get(w)
            .i64_const(WORD_INT)
            .i64_ge_u()
            .select();
        s.end();
    }

    /// Builds the variant `tag` of a type held in a word, of one field.
    fn word_alloc(&self, s: &mut InstructionSink<'_>, ty: Ty, tag: i32, field: &TExpr, tmp: u32) {
        let word = self.types.word(ty).expect("a type held in a word");
        // Both possible cells are immutable. Evaluate even an effectful
        // condition exactly once, then select the corresponding address.
        if field.ty == Types::BOOL
            && self.reuse.is_none()
            && let Some(&yes) = self.strings.word_cells.get(&(tag, 1))
            && let Some(&no) = self.strings.word_cells.get(&(tag, 0))
        {
            s.i64_const(yes as i64).i64_const(no as i64);
            self.expr(s, field);
            s.select();
            return;
        }
        let cell = self.word;
        let size = ENUM_HEADER + SLOT;
        let make = |s: &mut InstructionSink<'_>| {
            match self.reuse {
                Some((token, n)) if size == n => {
                    let token = self.local(token);
                    s.local_get(token).i32_eqz();
                    s.if_(BlockType::Result(ValType::I32));
                    self.alloc(s, size, cell);
                    s.else_();
                    s.local_get(token).i32_const(0).local_set(token);
                    s.end();
                }
                _ => self.alloc(s, size, cell),
            }
            s.local_set(cell);
            s.local_get(cell).i32_const(tag).i32_store(mem(0, 2));
            s.local_get(cell)
                .local_get(tmp)
                .i64_store(mem(ENUM_HEADER, 3));
            s.local_get(cell).i64_extend_i32_u();
        };
        self.expr(s, field);
        if let Some(high) = word.high(tag) {
            s.i64_extend_i32_u().i64_const((high as i64) << 32).i64_or();
            return;
        }
        self.widen(s, field.ty);
        s.local_set(tmp);
        if tag == word.int {
            s.local_get(tmp)
                .i64_const(13)
                .i64_shl()
                .i64_const(13)
                .i64_shr_s()
                .local_get(tmp)
                .i64_eq();
            s.if_(BlockType::Result(ValType::I64));
            s.local_get(tmp).i64_const(WORD_INT).i64_or();
            s.else_();
            make(s);
            s.end();
        } else if tag == word.float {
            s.local_get(tmp).i64_const(WORD_NAN);
            s.local_get(tmp)
                .f64_reinterpret_i64()
                .local_get(tmp)
                .f64_reinterpret_i64()
                .f64_eq()
                .select();
            s.i64_const(WORD_FLOAT).i64_add();
        } else {
            make(s);
        }
    }

    /// In a `match` arm about to build a value the size of the scrutinee in
    /// local `scrut`: if the scrutinee is uniquely owned, drops its fields (the
    /// pattern's bindings hold their own references) and moves its memory to
    /// local `token` for the new value.
    fn take_for_reuse(
        &self,
        s: &mut InstructionSink<'_>,
        scrut: u32,
        token: u32,
        base: u32,
        fields: &[(TPat, Ty)],
    ) {
        let rc = self.rc.expect("reference counting");
        let held = self.local_ty(scrut);
        let marked = rc.marks.contains(&held);
        let (scrut, token) = (self.local(scrut), self.local(token));
        self.address(s, scrut, held);
        s.i32_const(HEADER as i32).i32_sub();
        if rc.atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_eq();
        s.if_(BlockType::Empty);
        for (i, (_, ty)) in fields.iter().enumerate() {
            if self.managed(*ty) {
                self.address(s, scrut, held);
                self.load(s, *ty, self.part_place(held, base, fields, i));
                self.drop_value(s, *ty);
            }
        }
        if marked {
            // The new value may be of another type, whose drop does not look
            // for a mark.
            let cell = self.in_i32(s, scrut, held);
            wipe_marked(s, cell);
        }
        self.address(s, scrut, held);
        s.local_set(token);
        self.empty(s, held);
        s.local_set(scrut);
        s.end();
    }

    /// Reads the field at `offset` of the object `obj`, a variable or a
    /// field of one (`s.a`), which nothing reads again (see `perceus`): if
    /// each object on the way has one reference, which the variable holds,
    /// the field's reference moves out, and its slot is cleared, so that
    /// dropping the object later does not drop the field. Otherwise the
    /// field gets a reference of its own, as any read gives it. With
    /// threads, a count of 1 that this thread holds cannot change under it.
    fn take_field(&self, s: &mut InstructionSink<'_>, obj: &TExpr, offset: u32, ty: Ty) {
        let rc = self.rc.expect("reference counting");
        // The objects from the variable to the one holding the field.
        let mut chain = Vec::new();
        let mut at = obj;
        while let TExprKind::Load { obj, .. } = &at.kind {
            chain.push(at);
            at = obj;
        }
        chain.push(at);
        chain.reverse();
        let (TExprKind::Local(var) | TExprKind::Move(var)) = chain[0].kind else {
            unreachable!("a field taken from a variable")
        };
        let var = self.local(var);
        // Pushes object `k` of the chain, read without references.
        let push = |s: &mut InstructionSink<'_>, k: usize| {
            s.local_get(var);
            for o in &chain[1..=k] {
                let TExprKind::Load { obj, offset, .. } = &o.kind else {
                    unreachable!()
                };
                s.i32_load(mem(self.load_place(obj, *offset), 2));
            }
        };
        for k in 0..chain.len() {
            push(s, k);
            s.i32_const(HEADER as i32).i32_sub();
            if rc.atomic {
                s.i32_atomic_load(mem(HDR_RC, 2));
            } else {
                s.i32_load(mem(HDR_RC, 2));
            }
            s.i32_const(1).i32_eq();
            if k > 0 {
                s.i32_and();
            }
        }
        let last = chain.len() - 1;
        s.if_(BlockType::Result(self.vt(ty).expect("a managed value")));
        push(s, last);
        self.load(s, ty, offset);
        push(s, last);
        self.empty(s, ty);
        self.store(s, ty, offset);
        s.else_();
        push(s, last);
        self.load(s, ty, offset);
        // The first object on the way that is shared is why.
        for k in 0..=last {
            self.through(s, k == 0, &|s| push(s, k));
        }
        self.dup(s, ty);
        s.end();
    }

    /// For an arm with `put_back` (see `TArm`): if the field of the
    /// variable is empty, the value matched on moved out of it before the
    /// match, and goes back, from the match's local `local`, which it leaves
    /// empty. Otherwise the field still holds it, and the local's reference
    /// is let go with the local.
    fn put_back(&self, s: &mut InstructionSink<'_>, arm: &TArm, local: u32, ty: Ty, owned: bool) {
        let Some((v, offset)) = arm.put_back else {
            return;
        };
        assert!(owned, "a value put back is the match's own");
        let at = crate::layout::load_place(self.types, self.adts, self.local_ty(v), offset);
        s.local_get(self.local(v));
        self.load(s, ty, at);
        if self.types.is_word(ty) {
            s.i64_eqz();
        } else {
            s.i32_eqz();
        }
        s.if_(BlockType::Empty);
        s.local_get(self.local(v));
        s.local_get(self.local(local));
        self.store(s, ty, at);
        self.empty(s, ty);
        s.local_set(self.local(local));
        s.end();
    }

    /// Binds the fields of the scrutinee in local `scrut`, as for
    /// [`Self::release_scrutinee`]: a field bound to a variable directly is
    /// not given a reference yet. The fields start at `base` in the object.
    fn bind_moving(
        &self,
        s: &mut InstructionSink<'_>,
        base: u32,
        fields: &[(TPat, Ty)],
        scrut: u32,
    ) {
        for (i, (sub, fty)) in fields.iter().enumerate() {
            let held = self.local_ty(scrut);
            let offset = self.part_place(held, base, fields, i);
            match sub {
                TPat::Bind(l) if self.vt(*fty).is_some() => {
                    self.value(s, scrut, &[offset], *fty);
                    self.release_local(s, *l);
                    s.local_set(self.local(*l));
                }
                _ => self.bind(s, sub, scrut, &mut vec![offset], *fty),
            }
        }
    }

    /// After [`Self::bind_moving`], releases the scrutinee in local `scrut`
    /// that the arm took apart, and leaves the local empty. If this was the
    /// only reference, the variables bound to fields take over the object's
    /// references to them, the other fields are dropped, and the memory is
    /// freed, or kept in local `token` for a value the arm builds. Otherwise
    /// the variables get references of their own and the object one fewer.
    /// Either way no reference is added only to be dropped again.
    fn release_scrutinee(
        &self,
        s: &mut InstructionSink<'_>,
        scrut: u32,
        base: u32,
        fields: &[(TPat, Ty)],
        token: Option<u32>,
    ) {
        let rc = self.rc.expect("reference counting");
        let w = self.local(scrut);
        let held = self.local_ty(scrut);
        self.address(s, w, held);
        s.i32_const(HEADER as i32).i32_sub();
        if rc.atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_eq();
        s.if_(BlockType::Empty);
        for (i, (sub, ty)) in fields.iter().enumerate() {
            if self.managed(*ty) && !matches!(sub, TPat::Bind(_)) {
                self.address(s, w, held);
                self.load(s, *ty, self.part_place(held, base, fields, i));
                self.drop_value(s, *ty);
            }
        }
        match token {
            Some(t) => {
                // As in [`Self::take_for_reuse`].
                if rc.marks.contains(&self.local_ty(scrut)) {
                    let cell = self.in_i32(s, w, held);
                    wipe_marked(s, cell);
                }
                self.address(s, w, held);
                s.local_set(self.local(t));
            }
            None => {
                self.address(s, w, held);
                s.call(rc.free_index());
            }
        }
        s.else_();
        for (sub, ty) in fields {
            if let TPat::Bind(l) = sub
                && self.managed(*ty)
            {
                s.local_get(self.local(*l));
                self.through(s, true, &|s| self.address(s, w, held));
                self.dup(s, *ty);
                s.drop();
            }
        }
        // Not the last reference, unless another thread dropped its own
        // meanwhile: the drop function decides.
        s.local_get(w);
        self.drop_value(s, self.local_ty(scrut));
        s.end();
        self.empty(s, held);
        s.local_set(w);
    }

    /// The body of `map` for the closure `c` (see [`float_map`]): a new
    /// array of as many Floats or Float32s, each the closure's `body` of
    /// the element at its place, sixteen bytes at a time (two Floats, four
    /// Float32s) and then the ones left. The array and the closure are
    /// only read. `first` is the first of the locals this has: three i32s,
    /// a float for the element and one for each variable of the closure,
    /// and a vector.
    fn float_map(
        &self,
        s: &mut InstructionSink<'_>,
        c: &TFunc,
        (body, t): (&TExpr, Ty),
        first: u32,
    ) {
        self.marked_body(c, || {
            self.marked(s, body.span, |s| {
                self.float_map_inner(s, c, (body, t), first)
            })
        });
    }

    fn float_map_inner(
        &self,
        s: &mut InstructionSink<'_>,
        c: &TFunc,
        (body, t): (&TExpr, Ty),
        first: u32,
    ) {
        let rc = self.rc.expect("arrays are reference counted");
        let single = t == Types::FLOAT32;
        let slot = if single { Slot::Four } else { Slot::Eight };
        let (a, closure) = (self.local(0), self.local(1));
        let (len, out, i) = (first, first + 1, first + 2);
        let x = first + 3;
        // A variable of the closure, by its number there (after its two
        // parameters).
        let var = |k: u32| x + 1 + (k - 2);
        let vx = x + 1 + c.locals.len() as u32;
        let tail = match &body.kind {
            TExprKind::Block(stmts, Some(tail)) if !stmts.is_empty() => {
                // What the closure captured, read out of it once.
                for stmt in stmts {
                    let TExprKind::SetLocal(k, v) = &stmt.kind else {
                        unreachable!("a captured value")
                    };
                    let TExprKind::Load { offset, .. } = &v.kind else {
                        unreachable!("a captured value")
                    };
                    s.local_get(closure);
                    self.load(s, t, *offset);
                    s.local_set(var(*k));
                }
                &**tail
            }
            _ => body,
        };
        /// How `e` is computed: of a vector (`wide`) or of one element,
        /// of Float32s (`single`) or of Floats.
        struct Value<'v> {
            single: bool,
            wide: bool,
            x: u32,
            var: &'v dyn Fn(u32) -> u32,
        }
        fn value(e: &TExpr, s: &mut InstructionSink<'_>, v: &Value<'_>) {
            match &e.kind {
                TExprKind::Float(f) => match (v.single, v.wide) {
                    (false, true) => {
                        let bits = f.to_bits() as u128;
                        s.v128_const((bits | bits << 64) as i128);
                    }
                    (false, false) => {
                        s.f64_const((*f).into());
                    }
                    // The nearest Float32 to what is written.
                    (true, true) => {
                        let bits = (*f as f32).to_bits() as u128;
                        s.v128_const((bits | bits << 32 | bits << 64 | bits << 96) as i128);
                    }
                    (true, false) => {
                        s.f32_const((*f as f32).into());
                    }
                },
                TExprKind::Local(1) | TExprKind::Move(1) => {
                    s.local_get(v.x);
                }
                TExprKind::Local(k) | TExprKind::Move(k) => {
                    s.local_get((v.var)(*k));
                    match (v.single, v.wide) {
                        (false, true) => {
                            s.f64x2_splat();
                        }
                        (true, true) => {
                            s.f32x4_splat();
                        }
                        _ => {}
                    }
                }
                TExprKind::Binary(op, l, r) => {
                    value(l, s, v);
                    value(r, s, v);
                    match (op, v.single, v.wide) {
                        (BinOp::Add, false, true) => s.f64x2_add(),
                        (BinOp::Sub, false, true) => s.f64x2_sub(),
                        (BinOp::Mul, false, true) => s.f64x2_mul(),
                        (BinOp::Div, false, true) => s.f64x2_div(),
                        (BinOp::Add, false, false) => s.f64_add(),
                        (BinOp::Sub, false, false) => s.f64_sub(),
                        (BinOp::Mul, false, false) => s.f64_mul(),
                        (BinOp::Div, false, false) => s.f64_div(),
                        (BinOp::Add, true, true) => s.f32x4_add(),
                        (BinOp::Sub, true, true) => s.f32x4_sub(),
                        (BinOp::Mul, true, true) => s.f32x4_mul(),
                        (BinOp::Div, true, true) => s.f32x4_div(),
                        (BinOp::Add, true, false) => s.f32_add(),
                        (BinOp::Sub, true, false) => s.f32_sub(),
                        (BinOp::Mul, true, false) => s.f32_mul(),
                        (BinOp::Div, true, false) => s.f32_div(),
                        _ => unreachable!("float arithmetic"),
                    };
                }
                TExprKind::Unary(_, of) => {
                    value(of, s, v);
                    match (v.single, v.wide) {
                        (false, true) => s.f64x2_neg(),
                        (false, false) => s.f64_neg(),
                        (true, true) => s.f32x4_neg(),
                        (true, false) => s.f32_neg(),
                    };
                }
                TExprKind::Num(op, args) => {
                    for arg in args {
                        value(arg, s, v);
                    }
                    match (op, v.single, v.wide) {
                        (NumOp::Sqrt, false, true) => s.f64x2_sqrt(),
                        (NumOp::Abs, false, true) => s.f64x2_abs(),
                        (NumOp::Floor, false, true) => s.f64x2_floor(),
                        (NumOp::Ceil, false, true) => s.f64x2_ceil(),
                        (NumOp::Trunc, false, true) => s.f64x2_trunc(),
                        (NumOp::Sqrt, false, false) => s.f64_sqrt(),
                        (NumOp::Abs, false, false) => s.f64_abs(),
                        (NumOp::Floor, false, false) => s.f64_floor(),
                        (NumOp::Ceil, false, false) => s.f64_ceil(),
                        (NumOp::Trunc, false, false) => s.f64_trunc(),
                        (NumOp::Sqrt, true, true) => s.f32x4_sqrt(),
                        (NumOp::Abs, true, true) => s.f32x4_abs(),
                        (NumOp::Floor, true, true) => s.f32x4_floor(),
                        (NumOp::Ceil, true, true) => s.f32x4_ceil(),
                        (NumOp::Trunc, true, true) => s.f32x4_trunc(),
                        (NumOp::Sqrt, true, false) => s.f32_sqrt(),
                        (NumOp::Abs, true, false) => s.f32_abs(),
                        (NumOp::Floor, true, false) => s.f32_floor(),
                        (NumOp::Ceil, true, false) => s.f32_ceil(),
                        (NumOp::Trunc, true, false) => s.f32_trunc(),
                        _ => unreachable!("float arithmetic"),
                    };
                }
                TExprKind::Block(_, Some(t)) => value(t, s, v),
                _ => unreachable!("float arithmetic"),
            }
        }
        let (bytes, align) = if single { (4, 2) } else { (8, 3) };
        s.local_get(a).i32_load(mem(ARR_LEN, 2)).local_set(len);
        s.local_get(len)
            .i64_extend_i32_u()
            .i32_const(shift(slot))
            .call(rc.array_alloc_index())
            .local_set(out);
        // A vector at a time, while one is left; `i` counts bytes.
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(i)
            .i32_const(16)
            .i32_add()
            .local_get(len)
            .i32_const(shift(slot))
            .i32_shl()
            .i32_gt_u()
            .br_if(1);
        s.local_get(a)
            .local_get(i)
            .i32_add()
            .v128_load(mem(ARR_SLOTS, align))
            .local_set(vx);
        s.local_get(out).local_get(i).i32_add();
        let wide = Value {
            single,
            wide: true,
            x: vx,
            var: &var,
        };
        value(tail, s, &wide);
        s.v128_store(mem(ARR_SLOTS, align));
        s.local_get(i).i32_const(16).i32_add().local_set(i);
        s.br(0).end().end();
        // The ones left: one Float, up to three Float32s.
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(i)
            .local_get(len)
            .i32_const(shift(slot))
            .i32_shl()
            .i32_ge_u()
            .br_if(1);
        s.local_get(a).local_get(i).i32_add();
        self.elem_load(s, t, slot);
        s.local_set(x);
        s.local_get(out).local_get(i).i32_add();
        let one = Value {
            single,
            wide: false,
            x,
            var: &var,
        };
        value(tail, s, &one);
        self.elem_store(s, t, slot);
        s.local_get(i).i32_const(bytes).i32_add().local_set(i);
        s.br(0).end().end();
        s.local_get(out).local_get(len).i32_store(mem(ARR_LEN, 2));
        s.local_get(out);
    }

    /// At a function's exit: drops what its locals own. A value being
    /// returned is on the stack and stays there.
    fn drop_owners(&self, s: &mut InstructionSink<'_>) {
        if self.rc.is_none() {
            return;
        }
        // Reuse memory not used on the way out (a `return` inside an arm).
        for &token in self.reuse_locals {
            let token = self.local(token);
            s.local_get(token);
            s.if_(BlockType::Empty);
            s.local_get(token).call(self.rc.unwrap().free_index());
            s.end();
        }
        for (i, owned) in self.owners.iter().enumerate() {
            let ty = self.local_ty(i as u32);
            if *owned && self.managed(ty) {
                self.drop_local(s, self.local(i as u32), ty);
            }
        }
    }

    /// Pushes the object `e` evaluates to, for reading only. A local is read
    /// without a new reference. Anything else is held in the scratch local,
    /// and the function returns true: the caller drops it when done.
    /// An `Array` primitive (see [`ArrayOp`]).
    fn array_op(
        &self,
        s: &mut InstructionSink<'_>,
        op: ArrayOp,
        args: &[TExpr],
        tmps: &[u32],
        ty: Ty,
        // Whether the index is proved within the array (`Get`, `Set`).
        inside: bool,
    ) {
        let rc = self.rc.expect("arrays are reference counted");
        let info = |arr: Ty| self.array_info(arr);
        if matches!(
            op,
            ArrayOp::Set(_)
                | ArrayOp::Push(_)
                | ArrayOp::Pop
                | ArrayOp::Fill
                | ArrayOp::Append(_)
                | ArrayOp::AppendStr(_)
                | ArrayOp::AppendWord(_)
        ) && matches!(
            args[0].kind,
            TExprKind::Local(_) | TExprKind::Load { take: false, .. }
        ) {
            self.remark(Remark::Copy);
        }
        match op {
            ArrayOp::New if matches!(args, [n] if matches!(n.kind, TExprKind::Int(0))) => {
                s.i32_const(self.strings.no_items as i32);
            }
            ArrayOp::New => {
                let (element, slot) = info(ty);
                let slot_shift = if rc.pairs.contains(&element) {
                    4
                } else {
                    shift(slot)
                };
                // A small array literal has a known size class.
                // Take a cell directly, with the same header as ayu.array_alloc.
                if let TExprKind::Int(n) = args[0].kind
                    && args.len() > 1
                    && self.dup_scratch.is_some()
                    && !self.threaded
                    && n > 0
                    && n <= (i64::from(PAGED_MAX) - i64::from(ARR_SLOTS)) >> slot_shift
                {
                    let array = self.rc_scratch;
                    self.alloc_cell(s, ARR_SLOTS + ((n as u32) << slot_shift), array, true);
                    // The low word is the initial length, the high word the capacity.
                    s.local_tee(array)
                        .i64_const(n << 32)
                        .i64_store(mem(ARR_LEN, 3))
                        .local_get(array);
                } else {
                    self.expr(s, &args[0]);
                    if slot_shift == 4 {
                        // Keep the byte capacity within the allocator's limit.
                        s.local_tee(self.rc_scratch + 4)
                            .i64_const(ARR_MAX / 2)
                            .i64_gt_s()
                            .if_(BlockType::Empty)
                            .unreachable()
                            .end();
                        s.local_get(self.rc_scratch + 4);
                    }
                    s.i32_const(slot_shift).call(rc.array_alloc_index());
                }
                // A literal: each element written to its slot, then the
                // length. Two or three instructions an element, so that a
                // literal of 100,000 is a function the format allows.
                if let [_, items @ ..] = args
                    && !items.is_empty()
                {
                    let t = self.local(tmps[0]);
                    s.local_set(t);
                    for (i, x) in items.iter().enumerate() {
                        if self.vt(x.ty).is_some() {
                            s.local_get(t);
                            self.expr(s, x);
                            match info(ty).1 {
                                Slot::One => {
                                    s.i32_store8(mem(ARR_SLOTS + i as u32, 0));
                                }
                                Slot::Four => {
                                    s.f32_store(mem(ARR_SLOTS + 4 * i as u32, 2));
                                }
                                Slot::Eight => self.store(s, x.ty, ARR_SLOTS + SLOT * i as u32),
                            }
                        } else {
                            self.expr(s, x);
                        }
                    }
                    s.local_get(t)
                        .i32_const(items.len() as i32)
                        .i32_store(mem(ARR_LEN, 2));
                    s.local_get(t);
                }
            }
            ArrayOp::Len if self.kept_len(&args[0]).is_some() => {
                s.local_get(self.kept_len(&args[0]).unwrap())
                    .i64_extend_i32_u();
            }
            ArrayOp::Len => {
                let release = self.borrow(s, &args[0]);
                s.i32_load(mem(ARR_LEN, 2)).i64_extend_i32_u();
                if release {
                    s.local_get(self.rc_scratch);
                    self.drop_value(s, args[0].ty);
                }
            }
            ArrayOp::Get(site) => {
                self.array_get(s, (!inside).then_some(site), args, tmps, ty, true)
            }
            ArrayOp::Take => self.array_take(s, Some(0), args, tmps, ty),
            ArrayOp::TakeAt(site) => self.array_take(s, (!inside).then_some(site), args, tmps, ty),
            ArrayOp::Set(site) => {
                let (t, bytes) = info(args[0].ty);
                let (ta, ti, tx) = (
                    self.local(tmps[0]),
                    self.local(tmps[1]),
                    self.local(tmps[2]),
                );
                self.expr(s, &args[0]);
                s.local_set(ta);
                self.expr(s, &args[1]);
                s.local_set(ti);
                self.expr(s, &args[2]);
                if self.vt(t).is_some() {
                    s.local_set(tx);
                }
                if !inside {
                    self.array_bounds(s, ta, ti, site, self.kept_len(&args[0]));
                }
                if bytes == Slot::One && t == Types::INT {
                    self.byte_check(s, tx, site);
                }
                // A loop around this that only reads and sets the array
                // made it its own where it began.
                if !self.owned_here(&args[0]) {
                    self.array_own(s, ta, t, false, bytes);
                }
                if self.managed(t) {
                    self.array_slot(s, ta, ti, bytes);
                    self.elem_load(s, t, bytes);
                    self.drop_value(s, t);
                }
                if self.vt(t).is_some() {
                    self.array_slot(s, ta, ti, bytes);
                    s.local_get(tx);
                    self.elem_store(s, t, bytes);
                }
                s.local_get(ta);
            }
            ArrayOp::Push(site) => {
                let (t, bytes) = info(args[0].ty);
                let (ta, tx) = (self.local(tmps[0]), self.local(tmps[1]));
                self.expr(s, &args[0]);
                s.local_set(ta);
                let pair = rc.pairs.contains(&t);
                // Evaluate both fields before the copy-on-write check. Neither
                // the grow helper nor the retain loop uses the arithmetic scratch.
                let value = self.rc_scratch + 4;
                if pair {
                    let TExprKind::Alloc { fields, .. } = &args[1].kind else {
                        unreachable!()
                    };
                    self.expr(s, &fields[0]);
                    s.local_set(tx);
                    self.expr(s, &fields[1]);
                    s.local_set(value);
                } else {
                    self.expr(s, &args[1]);
                    if self.vt(t).is_some() {
                        s.local_set(tx);
                    }
                }
                if bytes == Slot::One && t == Types::INT {
                    self.byte_check(s, tx, site);
                }
                // The length is read once: owning the array, by a copy or
                // not, leaves it as it is.
                // In a loop that keeps this array's length in a local, it
                // is read there and the new one written there.
                let kept = self.kept_len(&args[0]);
                let n = match kept {
                    Some(len) => len,
                    None => {
                        let n = self.rc_scratch + 1;
                        s.local_get(ta).i32_load(mem(ARR_LEN, 2)).local_set(n);
                        n
                    }
                };
                // In the copy of a loop that made sure, before it ran, that
                // the array is its own and has room for every `push` of its
                // rounds, there is nothing to check (see [`reserved_in`]).
                let room = kept.is_some()
                    && matches!(args[0].kind, TExprKind::Move(a) | TExprKind::Local(a)
                        if self.local(a) == self.reserved);
                if !room {
                    s.local_get(ta).i32_const(HEADER as i32).i32_sub();
                    if self.threaded {
                        s.i32_atomic_load(mem(HDR_RC, 2));
                    } else {
                        s.i32_load(mem(HDR_RC, 2));
                    }
                    s.i32_const(1)
                        .i32_ne()
                        .local_get(n)
                        .local_get(ta)
                        .i32_load(mem(ARR_CAP, 2))
                        .i32_ge_u()
                        .i32_or()
                        .if_(BlockType::Empty);
                    if kept.is_some() {
                        // The copy is of as many elements as the array says.
                        s.local_get(ta).local_get(n).i32_store(mem(ARR_LEN, 2));
                    }
                    if pair {
                        self.prepare_pair_copy(s, ta, n, args[0].ty);
                    }
                    s.local_get(ta)
                        .local_get(n)
                        .i32_const(1)
                        .i32_add()
                        .i32_const(if pair { 0 } else { self.elem_kind(t) })
                        .i32_const(if pair { 4 } else { shift(bytes) })
                        .call(rc.array_own_index())
                        .local_set(ta)
                        .end();
                }
                if pair {
                    let dst = self.rc_scratch;
                    s.local_get(ta)
                        .local_get(n)
                        .i32_const(4)
                        .i32_shl()
                        .i32_add()
                        .local_set(dst);
                    s.local_get(dst).i32_const(0).i32_store(mem(ARR_SLOTS, 2));
                    s.local_get(dst)
                        .local_get(tx)
                        .i32_store(mem(ARR_SLOTS + 4, 2));
                    s.local_get(dst)
                        .local_get(value)
                        .i64_store(mem(ARR_SLOTS + 8, 3));
                } else if self.vt(t).is_some() {
                    s.local_get(ta)
                        .local_get(n)
                        .i32_const(shift(bytes))
                        .i32_shl()
                        .i32_add()
                        .local_get(tx);
                    self.elem_store(s, t, bytes);
                }
                match kept {
                    Some(len) => {
                        s.local_get(len).i32_const(1).i32_add().local_set(len);
                    }
                    None => {
                        s.local_get(ta)
                            .local_get(n)
                            .i32_const(1)
                            .i32_add()
                            .i32_store(mem(ARR_LEN, 2));
                    }
                }
                s.local_get(ta);
            }
            ArrayOp::Pop => {
                let (t, bytes) = info(args[0].ty);
                let ta = self.local(tmps[0]);
                self.expr(s, &args[0]);
                s.local_set(ta);
                s.local_get(ta)
                    .i32_load(mem(ARR_LEN, 2))
                    .if_(BlockType::Empty);
                self.array_own(s, ta, t, false, bytes);
                s.local_get(ta)
                    .local_get(ta)
                    .i32_load(mem(ARR_LEN, 2))
                    .i32_const(1)
                    .i32_sub()
                    .i32_store(mem(ARR_LEN, 2));
                if self.managed(t) {
                    s.local_get(ta)
                        .local_get(ta)
                        .i32_load(mem(ARR_LEN, 2))
                        .i32_const(3)
                        .i32_shl()
                        .i32_add();
                    self.elem_load(s, t, bytes);
                    self.drop_value(s, t);
                }
                s.end();
                s.local_get(ta);
            }
            // The tape of a JSON text (see `bytes_json_tape_function`), by
            // its places, which are freed; empty where it is not JSON.
            ArrayOp::JsonTape => {
                let (tt, tp, tn, ta) = (
                    self.local(tmps[0]),
                    self.local(tmps[1]),
                    self.local(tmps[2]),
                    self.local(tmps[3]),
                );
                let owned = !args[1..].iter().all(|x| self.lent_over(&args[0], x));
                if owned {
                    self.expr(s, &args[0]);
                } else {
                    self.lend(s, &args[0]);
                }
                s.local_tee(tt)
                    .i32_load(mem(ARR_LEN, 2))
                    .i64_extend_i32_u()
                    .i64_const(63)
                    .i64_add()
                    .i64_const(6)
                    .i64_shr_u()
                    .i64_const(24)
                    .i64_mul()
                    .i64_const(24)
                    .i64_add()
                    .i32_const(shift(Slot::One))
                    .call(rc.array_alloc_index())
                    .local_set(tp);
                s.local_get(tt)
                    .local_get(tp)
                    .i32_const(1)
                    .call(rc.array_own_index() + 5)
                    .local_set(tn);
                // A free block up to twice the request can serve the next
                // input copy. Keep the tape just above that limit when it
                // costs less than half a slot per place, so repeated parses
                // can reuse both blocks. Include the input array header.
                s.local_get(tt)
                    .i32_load(mem(ARR_LEN, 2))
                    .i32_const(7)
                    .i32_add()
                    .i32_const(3)
                    .i32_shr_u()
                    .i32_const(1)
                    .i32_shl()
                    .i32_const(2)
                    .i32_add()
                    .local_tee(ta)
                    .i64_extend_i32_u()
                    .local_get(tn)
                    .local_get(tn)
                    .i64_const(1)
                    .i64_shr_u()
                    .i64_add()
                    .i64_const(3211)
                    .i64_add()
                    .local_get(ta)
                    .i64_extend_i32_u()
                    .local_get(tn)
                    .local_get(tn)
                    .i64_const(1)
                    .i64_shr_u()
                    .i64_add()
                    .i64_const(3211)
                    .i64_add()
                    .i64_sub()
                    .local_get(tn)
                    .i64_const(1)
                    .i64_add()
                    .i64_const(1)
                    .i64_shr_u()
                    .i64_lt_u()
                    .select()
                    .i64_const(0)
                    .local_get(tn)
                    .i64_const(0)
                    .i64_ge_s()
                    .select()
                    .i32_const(shift(Slot::Eight))
                    .call(rc.array_alloc_index())
                    .local_set(ta);
                s.local_get(tt)
                    .local_get(tp)
                    .local_get(tn)
                    .local_get(ta)
                    .call(rc.array_own_index() + 6)
                    .local_set(tn);
                s.local_get(ta)
                    .local_get(tn)
                    .i32_wrap_i64()
                    .i32_const(0)
                    .local_get(tn)
                    .i64_const(0)
                    .i64_ge_s()
                    .select()
                    .i32_store(mem(ARR_LEN, 2));
                s.local_get(tp);
                self.drop_value(s, Types::BYTES);
                if owned {
                    s.local_get(tt);
                    self.drop_value(s, args[0].ty);
                }
                s.local_get(ta);
            }
            // The places of a JSON text, in new bytes with room for them
            // (see `bytes_json_places_function`): four bytes each, then
            // four more; none where the text has a control byte in a
            // string.
            ArrayOp::JsonPlaces => {
                let (tt, tb, tn) = (
                    self.local(tmps[0]),
                    self.local(tmps[1]),
                    self.local(tmps[2]),
                );
                let owned = !args[1..].iter().all(|x| self.lent_over(&args[0], x));
                if owned {
                    self.expr(s, &args[0]);
                } else {
                    self.lend(s, &args[0]);
                }
                s.local_tee(tt)
                    .i32_load(mem(ARR_LEN, 2))
                    .i64_extend_i32_u()
                    .i64_const(4)
                    .i64_mul()
                    .i64_const(268)
                    .i64_add()
                    .i32_const(shift(Slot::One))
                    .call(rc.array_alloc_index())
                    .local_set(tb);
                s.local_get(tt)
                    .local_get(tb)
                    .i32_const(0)
                    .call(rc.array_own_index() + 5)
                    .local_set(tn);
                s.local_get(tb)
                    .i32_const(0)
                    .local_get(tn)
                    .i32_wrap_i64()
                    .i32_const(4)
                    .i32_mul()
                    .i32_const(4)
                    .i32_add()
                    .local_get(tn)
                    .i64_const(0)
                    .i64_lt_s()
                    .select()
                    .i32_store(mem(ARR_LEN, 2));
                if owned {
                    s.local_get(tt);
                    self.drop_value(s, args[0].ty);
                }
                s.local_get(tb);
            }
            // The string's bytes, copied into a new `Bytes`.
            ArrayOp::FromString => {
                let (ts, tb) = (self.local(tmps[0]), self.local(tmps[1]));
                self.expr(s, &args[0]);
                s.local_tee(ts)
                    .i32_load(mem(STR_LEN, 2))
                    .i64_extend_i32_u()
                    .i32_const(shift(Slot::One))
                    .call(rc.array_alloc_index())
                    .local_tee(tb)
                    .local_get(ts)
                    .i32_load(mem(STR_LEN, 2))
                    .i32_store(mem(ARR_LEN, 2));
                s.local_get(tb)
                    .i32_const(ARR_SLOTS as i32)
                    .i32_add()
                    .local_get(ts)
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .local_get(ts)
                    .i32_load(mem(STR_LEN, 2))
                    .memory_copy(0, 0);
                s.local_get(ts);
                self.drop_value(s, args[0].ty);
                s.local_get(tb);
            }
            // The range of `other`, checked, copied after the bytes of an
            // array this owns alone and that has the room.
            // (From a string, its length and bytes are where a string
            // keeps them.)
            ArrayOp::Append(site) | ArrayOp::AppendStr(site) => {
                let proved = self.proved_bounds.contains(&site);
                let (len_at, bytes_at) = if matches!(op, ArrayOp::AppendStr(_)) {
                    (STR_LEN, STR_BYTES)
                } else {
                    (ARR_LEN, ARR_SLOTS)
                };
                let (ta, tb, from, to) = (
                    self.local(tmps[0]),
                    self.local(tmps[1]),
                    self.local(tmps[2]),
                    self.local(tmps[3]),
                );
                self.expr(s, &args[0]);
                s.local_set(ta);
                // A variable, or a field of one that the range leaves alone,
                // is read without a reference.
                let owned = !args[2..].iter().all(|x| self.lent_over(&args[1], x));
                if owned {
                    self.expr(s, &args[1]);
                } else {
                    self.lend(s, &args[1]);
                }
                s.local_set(tb);
                self.expr(s, &args[2]);
                s.local_set(from);
                self.expr(s, &args[3]);
                s.local_set(to);
                // 0 <= from <= to <= other.len(), as unsigned numbers: a
                // negative one is larger than any length.
                if !proved {
                    s.local_get(to)
                        .local_get(tb)
                        .i32_load(mem(len_at, 2))
                        .i64_extend_i32_u()
                        .i64_gt_u();
                    s.local_get(from).local_get(to).i64_gt_u().i32_or();
                    s.if_(BlockType::Empty);
                    self.fail_at(s, site);
                    s.end();
                }
                s.local_get(ta)
                    .i32_load(mem(ARR_LEN, 2))
                    .local_get(to)
                    .local_get(from)
                    .i64_sub()
                    .i32_wrap_i64()
                    .i32_add();
                self.own_bytes(s, ta);
                // memory.copy(a + 8 + a.len, other + 8 + from, to - from)
                s.local_get(ta)
                    .local_get(ta)
                    .i32_load(mem(ARR_LEN, 2))
                    .i32_add()
                    .i32_const(ARR_SLOTS as i32)
                    .i32_add();
                s.local_get(tb)
                    .local_get(from)
                    .i32_wrap_i64()
                    .i32_add()
                    .i32_const(bytes_at as i32)
                    .i32_add();
                s.local_get(to).local_get(from).i64_sub().i32_wrap_i64();
                s.memory_copy(0, 0);
                s.local_get(ta)
                    .local_get(ta)
                    .i32_load(mem(ARR_LEN, 2))
                    .local_get(to)
                    .local_get(from)
                    .i64_sub()
                    .i32_wrap_i64()
                    .i32_add()
                    .i32_store(mem(ARR_LEN, 2));
                if owned {
                    s.local_get(tb);
                    self.drop_value(s, args[1].ty);
                }
                s.local_get(ta);
            }
            // All eight bytes of the word are written, after the bytes of an
            // array this owns alone and that has room for eight; the length
            // grows by `count`, so those past it are not part of the array.
            ArrayOp::AppendWord(site) => {
                let proved = self.proved_bounds.contains(&site);
                let (ta, word, count) = (
                    self.local(tmps[0]),
                    self.local(tmps[1]),
                    self.local(tmps[2]),
                );
                self.expr(s, &args[0]);
                s.local_set(ta);
                self.expr(s, &args[1]);
                s.local_set(word);
                self.expr(s, &args[2]);
                s.local_set(count);
                if !proved {
                    // Unsigned: a negative count is past 8 too.
                    s.local_get(count).i64_const(8).i64_gt_u();
                    s.if_(BlockType::Empty);
                    self.fail_at(s, site);
                    s.end();
                }
                s.local_get(ta)
                    .i32_load(mem(ARR_LEN, 2))
                    .i32_const(8)
                    .i32_add();
                self.own_bytes(s, ta);
                s.local_get(ta)
                    .local_get(ta)
                    .i32_load(mem(ARR_LEN, 2))
                    .i32_add()
                    .local_get(word)
                    .i64_store(mem(ARR_SLOTS, 0));
                s.local_get(ta)
                    .local_get(ta)
                    .i32_load(mem(ARR_LEN, 2))
                    .local_get(count)
                    .i32_wrap_i64()
                    .i32_add()
                    .i32_store(mem(ARR_LEN, 2));
                s.local_get(ta);
            }
            // `n` copies of a value in an array that nothing else holds and
            // that has the room: bytes at once, slots in a loop, with a
            // reference more for each where the value is counted.
            ArrayOp::Fill => {
                let (t, bytes) = info(args[0].ty);
                let (ta, tn, tx) = (
                    self.local(tmps[0]),
                    self.local(tmps[1]),
                    self.local(tmps[2]),
                );
                let i = self.rc_scratch + 1;
                self.expr(s, &args[0]);
                s.local_set(ta);
                self.expr(s, &args[1]);
                s.local_set(tn);
                self.expr(s, &args[2]);
                if self.vt(t).is_some() {
                    s.local_set(tx);
                }
                s.local_get(tn).i64_const(0).i64_lt_s();
                s.if_(BlockType::Empty).i64_const(0).local_set(tn).end();
                s.local_get(tn)
                    .local_get(ta)
                    .i32_load(mem(ARR_CAP, 2))
                    .i64_extend_i32_u()
                    .i64_gt_u();
                s.local_get(ta).i32_const(HEADER as i32).i32_sub();
                if self.threaded {
                    s.i32_atomic_load(mem(HDR_RC, 2));
                } else {
                    s.i32_load(mem(HDR_RC, 2));
                }
                s.i32_const(1).i32_ne().i32_or();
                s.if_(BlockType::Empty).unreachable().end();
                // A value of no size has nothing to write.
                if self.vt(t).is_none() {
                    // Only the length says how many there are.
                } else if bytes == Slot::One {
                    s.local_get(ta).i32_const(ARR_SLOTS as i32).i32_add();
                    s.local_get(tx);
                    if t != Types::BOOL {
                        s.i32_wrap_i64();
                    }
                    s.local_get(tn).i32_wrap_i64().memory_fill(0);
                } else {
                    s.i32_const(0).local_set(i);
                    s.block(BlockType::Empty).loop_(BlockType::Empty);
                    s.local_get(i)
                        .local_get(tn)
                        .i32_wrap_i64()
                        .i32_ge_u()
                        .br_if(1);
                    s.local_get(ta)
                        .local_get(i)
                        .i32_const(shift(bytes))
                        .i32_shl()
                        .i32_add()
                        .local_get(tx);
                    self.dup(s, t);
                    self.elem_store(s, t, bytes);
                    s.local_get(i).i32_const(1).i32_add().local_set(i);
                    s.br(0).end().end();
                    // The value itself was this operation's to drop.
                    if self.managed(t) {
                        s.local_get(tx);
                        self.drop_value(s, t);
                    }
                }
                s.local_get(ta)
                    .local_get(tn)
                    .i32_wrap_i64()
                    .i32_store(mem(ARR_LEN, 2));
                s.local_get(ta);
            }
            // The bytes scanned: a variable is lent, and anything else is
            // owned and dropped after.
            ArrayOp::Scan | ArrayOp::Mask | ArrayOp::SkipSpace | ArrayOp::Utf8 => {
                let tb = self.local(tmps[0]);
                let owned = !args[1..].iter().all(|x| self.lent_over(&args[0], x));
                if owned {
                    self.expr(s, &args[0]);
                } else {
                    self.lend(s, &args[0]);
                }
                s.local_set(tb);
                s.local_get(tb);
                let text = matches!(op, ArrayOp::Scan) && scans_text(args);
                for (k, a) in args.iter().enumerate().skip(1) {
                    if !(text && (2..=4).contains(&k)) {
                        self.expr(s, a);
                    }
                }
                let helper = match op {
                    ArrayOp::Scan if text => 4,
                    ArrayOp::Scan => 1,
                    ArrayOp::SkipSpace => 2,
                    ArrayOp::Mask => 8,
                    _ => 3,
                };
                s.call(rc.array_own_index() + helper);
                if owned {
                    s.local_get(tb);
                    self.drop_value(s, args[0].ty);
                }
            }
            // Eight bytes from `i`, after a check that they are all within
            // the bytes. A variable is read without a reference.
            ArrayOp::Word(site) => {
                let proved = self.proved_bounds.contains(&site);
                let (tb, ti) = (self.local(tmps[0]), self.local(tmps[1]));
                let owned = !args[1..].iter().all(|x| self.lent_over(&args[0], x));
                if owned {
                    self.expr(s, &args[0]);
                } else {
                    self.lend(s, &args[0]);
                }
                s.local_set(tb);
                self.expr(s, &args[1]);
                s.local_set(ti);
                if !proved {
                    // i > len or i + 8 > len, unsigned: a negative i is past
                    // the end too.
                    s.local_get(ti)
                        .local_get(tb)
                        .i32_load(mem(ARR_LEN, 2))
                        .i64_extend_i32_u()
                        .i64_gt_u();
                    s.local_get(ti)
                        .i64_const(8)
                        .i64_add()
                        .local_get(tb)
                        .i32_load(mem(ARR_LEN, 2))
                        .i64_extend_i32_u()
                        .i64_gt_u()
                        .i32_or();
                    s.if_(BlockType::Empty);
                    self.fail_at(s, site);
                    s.end();
                }
                s.local_get(tb)
                    .local_get(ti)
                    .i32_wrap_i64()
                    .i32_add()
                    .i64_load(mem(ARR_SLOTS, 0));
                if owned {
                    s.local_get(tb);
                    self.drop_value(s, args[0].ty);
                }
            }
            // Bytes `from` to `to`, copied into a new string as they are.
            // A variable is read without a reference.
            ArrayOp::RawStringRange => {
                let (tb, tf, tt, ts) = (
                    self.local(tmps[0]),
                    self.local(tmps[1]),
                    self.local(tmps[2]),
                    self.local(tmps[3]),
                );
                let owned = !args[1..].iter().all(|x| self.lent_over(&args[0], x));
                if owned {
                    self.expr(s, &args[0]);
                } else {
                    self.lend(s, &args[0]);
                }
                s.local_set(tb);
                self.expr(s, &args[1]);
                s.local_set(tf);
                self.expr(s, &args[2]);
                s.local_set(tt);
                // Unsigned, so a negative index is past the end too.
                s.local_get(tf).local_get(tt).i64_gt_u();
                s.local_get(tt)
                    .local_get(tb)
                    .i32_load(mem(ARR_LEN, 2))
                    .i64_extend_i32_u()
                    .i64_gt_u()
                    .i32_or()
                    .if_(BlockType::Empty)
                    .unreachable()
                    .end();
                self.copy_text(s, tb, tf, tt, ts);
                if owned {
                    s.local_get(tb);
                    self.drop_value(s, args[0].ty);
                }
                s.local_get(ts);
            }
            // What a JSON string's bytes stand for (see
            // `bytes_json_unescape_function`), in a new string with room for
            // them and 16 bytes more.
            ArrayOp::JsonUnescape => {
                let (tb, tf, tt, ts) = (
                    self.local(tmps[0]),
                    self.local(tmps[1]),
                    self.local(tmps[2]),
                    self.local(tmps[3]),
                );
                let owned = !args[1..].iter().all(|x| self.lent_over(&args[0], x));
                if owned {
                    self.expr(s, &args[0]);
                } else {
                    self.lend(s, &args[0]);
                }
                s.local_set(tb);
                self.expr(s, &args[1]);
                s.local_set(tf);
                self.expr(s, &args[2]);
                s.local_set(tt);
                // Unsigned, so a negative index is past the end too.
                s.local_get(tf).local_get(tt).i64_gt_u();
                s.local_get(tt)
                    .local_get(tb)
                    .i32_load(mem(ARR_LEN, 2))
                    .i64_extend_i32_u()
                    .i64_gt_u()
                    .i32_or()
                    .if_(BlockType::Empty)
                    .unreachable()
                    .end();
                s.local_get(tt)
                    .local_get(tf)
                    .i64_sub()
                    .i32_wrap_i64()
                    .i32_const(STR_BYTES as i32 + 16)
                    .i32_add()
                    .call(self.alloc_index)
                    .local_set(ts);
                s.local_get(ts);
                s.local_get(tb)
                    .local_get(tf)
                    .local_get(tt)
                    .local_get(ts)
                    .call(rc.array_own_index() + 7)
                    .i32_wrap_i64()
                    .i32_store(mem(STR_LEN, 2));
                if owned {
                    s.local_get(tb);
                    self.drop_value(s, args[0].ty);
                }
                s.local_get(ts);
            }
            // The bytes, copied into a new string as they are.
            ArrayOp::RawString => {
                let (tb, ts) = (self.local(tmps[0]), self.local(tmps[1]));
                self.expr(s, &args[0]);
                s.local_tee(tb)
                    .i32_load(mem(ARR_LEN, 2))
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .call(self.alloc_index)
                    .local_tee(ts)
                    .local_get(tb)
                    .i32_load(mem(ARR_LEN, 2))
                    .i32_store(mem(STR_LEN, 2));
                s.local_get(ts)
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .local_get(tb)
                    .i32_const(ARR_SLOTS as i32)
                    .i32_add()
                    .local_get(tb)
                    .i32_load(mem(ARR_LEN, 2))
                    .memory_copy(0, 0);
                s.local_get(tb);
                self.drop_value(s, args[0].ty);
                s.local_get(ts);
            }
        }
    }

    /// Sets `text` to a new string of the bytes `from` to `to` of `bytes`, a
    /// range known to be inside it. `to` is not kept.
    ///
    /// Most strings are short, and `memory.copy` is a call out of the
    /// module's code whatever the length. So up to 16 bytes are one read and
    /// one write of 16, where the array has that many from `from` on: what is
    /// past the end is made zero, so a string never holds bytes that are not
    /// its own. And up to 64 bytes are copied 16 at a time.
    fn copy_text(&self, s: &mut InstructionSink<'_>, bytes: u32, from: u32, to: u32, text: u32) {
        let len = |s: &mut InstructionSink<'_>| {
            s.local_get(to).local_get(from).i64_sub();
        };
        // The address of the first byte, less ARR_SLOTS.
        let source = |s: &mut InstructionSink<'_>| {
            s.local_get(bytes).local_get(from).i32_wrap_i64().i32_add();
        };
        // Sets `text` to the new object on the stack, and its length.
        let new = |s: &mut InstructionSink<'_>| {
            s.local_tee(text);
            len(s);
            s.i32_wrap_i64().i32_store(mem(STR_LEN, 2));
        };
        let exact = |s: &mut InstructionSink<'_>| {
            len(s);
            s.i32_wrap_i64()
                .i32_const(STR_BYTES as i32)
                .i32_add()
                .call(self.alloc_index);
            new(s);
        };
        len(s);
        s.i64_const(16).i64_le_u();
        s.local_get(from).i64_const(16).i64_add();
        s.local_get(bytes)
            .i32_load(mem(ARR_LEN, 2))
            .i64_extend_i32_u();
        s.i64_le_u().i32_and().if_(BlockType::Empty);
        {
            // A parser can keep many short strings alive at once. When the
            // free list is empty, take the next slot in the current page
            // just as we do for recursive data constructors.
            self.alloc_cell(s, STR_BYTES + 16, text, true);
            new(s);
            s.local_get(text);
            source(s);
            s.v128_load(mem(ARR_SLOTS, 0));
            // The places below the length keep their byte.
            let places = std::array::from_fn(|i| i as u8);
            s.v128_const(i128::from_le_bytes(places));
            len(s);
            s.i32_wrap_i64().i8x16_splat().i8x16_lt_u().v128_and();
            s.v128_store(mem(STR_BYTES, 0));
        }
        s.else_();
        len(s);
        s.i64_const(17).i64_sub().i64_const(48).i64_lt_u();
        s.if_(BlockType::Empty);
        {
            exact(s);
            // From the last 16 bytes down to the first ones, which may share
            // some with those before: `to` is where in the text they go.
            let at = to;
            len(s);
            s.i64_const(16).i64_sub().local_set(at);
            s.loop_(BlockType::Empty);
            s.local_get(text).local_get(at).i32_wrap_i64().i32_add();
            source(s);
            s.local_get(at).i32_wrap_i64().i32_add();
            s.v128_load(mem(ARR_SLOTS, 0)).v128_store(mem(STR_BYTES, 0));
            s.local_get(at).i64_const(16).i64_sub().local_tee(at);
            s.i64_const(0).i64_gt_s().br_if(0).end();
            s.local_get(text);
            source(s);
            s.v128_load(mem(ARR_SLOTS, 0)).v128_store(mem(STR_BYTES, 0));
        }
        s.else_();
        {
            exact(s);
            s.local_get(text).i32_const(STR_BYTES as i32).i32_add();
            source(s);
            s.i32_const(ARR_SLOTS as i32).i32_add();
            len(s);
            s.i32_wrap_i64().memory_copy(0, 0);
        }
        s.end();
        s.end();
    }

    /// The element type of the array type `arr`, and whether an element
    /// takes one byte: those of `Bytes`, which are `Int`s from 0 to 255, and
    /// those of an `Array[Bool]`. Every other element takes a slot of 8.
    fn array_info(&self, arr: Ty) -> (Ty, Slot) {
        match self.types.kind(arr) {
            TyKind::Adt(a, _) if *a == BYTES => (Types::INT, Slot::One),
            TyKind::Adt(_, xs) if xs[0] == Types::BOOL => (xs[0], Slot::One),
            TyKind::Adt(_, xs) if xs[0] == Types::FLOAT32 => (xs[0], Slot::Four),
            TyKind::Adt(_, xs) => (xs[0], Slot::Eight),
            _ => unreachable!("an array"),
        }
    }

    /// What [`array_own_function`] is told of the elements: 0 where they are
    /// not counted, 1 where they are, 2 where they are words.
    fn elem_kind(&self, ty: Ty) -> i32 {
        match self.managed(ty) {
            false => 0,
            true if self.types.is_word(ty) => 2,
            true => 1,
        }
    }

    /// Reads an element at the address on the stack (plus [`ARR_SLOTS`]).
    fn elem_load(&self, s: &mut InstructionSink<'_>, ty: Ty, slot: Slot) {
        match slot {
            Slot::One if ty == Types::BOOL => {
                s.i32_load8_u(mem(ARR_SLOTS, 0));
            }
            Slot::One => {
                s.i64_load8_u(mem(ARR_SLOTS, 0));
            }
            Slot::Four => {
                s.f32_load(mem(ARR_SLOTS, 2));
            }
            Slot::Eight => self.load(s, ty, ARR_SLOTS),
        }
    }

    /// Writes an element: the address (less [`ARR_SLOTS`]) and the value
    /// are on the stack.
    fn elem_store(&self, s: &mut InstructionSink<'_>, ty: Ty, slot: Slot) {
        match slot {
            Slot::One if ty == Types::BOOL => {
                s.i32_store8(mem(ARR_SLOTS, 0));
            }
            Slot::One => {
                s.i64_store8(mem(ARR_SLOTS, 0));
            }
            Slot::Four => {
                s.f32_store(mem(ARR_SLOTS, 2));
            }
            Slot::Eight => self.store(s, ty, ARR_SLOTS),
        }
    }

    /// Fails `site` (traps, for site 0) unless the `Int` in local `tx` is a
    /// byte, 0 to 255.
    fn byte_check(&self, s: &mut InstructionSink<'_>, tx: u32, site: u32) {
        s.local_get(tx)
            .i64_const(255)
            .i64_gt_u()
            .if_(BlockType::Empty);
        if site == 0 {
            s.unreachable();
        } else {
            self.fail(s, site);
        }
        s.end();
    }

    /// Before array_own moves or copies inline pairs. The generic helper
    /// sees raw slots and handles the array's own reference as usual.
    fn prepare_pair_copy(&self, s: &mut InstructionSink<'_>, ta: u32, n: u32, array: Ty) {
        // A grow doubles capacity. Refuse a size that would
        // overflow the byte limit before shifting by four.
        s.local_get(n)
            .i32_const((ARR_MAX / 4) as i32)
            .i32_gt_u()
            .local_get(n)
            .local_get(ta)
            .i32_load(mem(ARR_CAP, 2))
            .i32_ge_u()
            .i32_and()
            .if_(BlockType::Empty)
            .unreachable()
            .end();
        // array_own copies raw slots, and knows nothing of what they hold.
        // So a shared array is copied here: its fields get a reference each
        // for the copy while this function's reference keeps them, and then
        // the array is let go of as any other is. Whatever another task
        // does with its own reference meanwhile, each count is right; and
        // array_own is then given an array with one reference, which it
        // only has to move.
        // (A static array, with a count below 0, is not copied here, and
        // array_own copies its slots with no references for the fields:
        // right only while such an array is empty, which `inline_pairs`
        // sees to by refusing a literal with elements.)
        let index = self.rc_scratch;
        let rc = self.rc.expect("array ownership");
        header_of(s, ta);
        if self.threaded {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_gt_s().if_(BlockType::Empty);
        s.i32_const(0)
            .local_set(index)
            .block(BlockType::Empty)
            .loop_(BlockType::Empty);
        s.local_get(index).local_get(n).i32_ge_u().br_if(1);
        for offset in [BESIDE_TAG, ENUM_HEADER] {
            s.local_get(ta)
                .local_get(index)
                .i32_const(4)
                .i32_shl()
                .i32_add();
            if offset == BESIDE_TAG {
                s.i32_load(mem(ARR_SLOTS + BESIDE_TAG, 2))
                    .call(rc.dup_index())
                    .drop();
            } else {
                s.i64_load(mem(ARR_SLOTS + 8, 3)).local_tee(self.word + 2);
                is_cell(s);
                s.if_(BlockType::Empty)
                    .local_get(self.word + 2)
                    .i32_wrap_i64()
                    .call(rc.dup_index())
                    .drop()
                    .end();
            }
        }
        s.local_get(index)
            .i32_const(1)
            .i32_add()
            .local_set(index)
            .br(0)
            .end()
            .end();
        s.local_get(ta)
            .i32_load(mem(ARR_CAP, 2))
            .i64_extend_i32_u()
            .i32_const(4)
            .call(rc.array_alloc_index())
            .local_tee(index)
            .local_get(n)
            .i32_store(mem(ARR_LEN, 2));
        s.local_get(index)
            .i32_const(ARR_SLOTS as i32)
            .i32_add()
            .local_get(ta)
            .i32_const(ARR_SLOTS as i32)
            .i32_add()
            .local_get(n)
            .i32_const(4)
            .i32_shl()
            .memory_copy(0, 0);
        s.local_get(ta);
        self.drop_value(s, array);
        s.local_get(index).local_set(ta).end();
    }

    /// Makes local `ta` an array it owns alone, with room for one more
    /// element if `grow` (see `array_own_function`). The usual case, an
    /// array with a count of 1 and the room, is checked here and needs no
    /// call.
    fn array_own(&self, s: &mut InstructionSink<'_>, ta: u32, elem: Ty, grow: bool, bytes: Slot) {
        let rc = self.rc.expect("arrays are reference counted");
        s.local_get(ta).i32_const(HEADER as i32).i32_sub();
        if self.threaded {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_ne();
        if grow {
            s.local_get(ta)
                .i32_load(mem(ARR_LEN, 2))
                .local_get(ta)
                .i32_load(mem(ARR_CAP, 2))
                .i32_ge_u()
                .i32_or();
        }
        s.if_(BlockType::Empty);
        s.local_get(ta).local_get(ta).i32_load(mem(ARR_LEN, 2));
        if grow {
            s.i32_const(1).i32_add();
        }
        s.i32_const(self.elem_kind(elem))
            .i32_const(shift(bytes))
            .call(rc.array_own_index())
            .local_set(ta);
        s.end();
    }

    /// Makes local `ta` bytes it owns alone, with room for as many as the
    /// stack says. Checked here as in [`Self::array_own`], with a call only
    /// to copy them or to grow.
    fn own_bytes(&self, s: &mut InstructionSink<'_>, ta: u32) {
        let rc = self.rc.expect("arrays are reference counted");
        let room = self.rc_scratch + 1;
        s.local_tee(room)
            .local_get(ta)
            .i32_load(mem(ARR_CAP, 2))
            .i32_gt_u();
        header_of(s, ta);
        if self.threaded {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_ne().i32_or();
        s.if_(BlockType::Empty);
        s.local_get(ta)
            .local_get(room)
            .i32_const(0)
            .i32_const(shift(Slot::One))
            .call(rc.array_own_index())
            .local_set(ta);
        s.end();
    }

    /// Fails `site` (or traps, for site 0) unless the index in local `ti`
    /// (an i64) is within the array in local `ta`.
    /// `a[i]`: the element, with a reference of its own if `dup`. Without,
    /// the caller reads it while the array is alive and takes nothing.
    /// A value a borrowed variable is assigned (see
    /// `perceus::borrowed_source`): a borrowed local, or a way from one
    /// through fields and elements, read without a reference.
    fn borrowed_read(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            TExprKind::Local(w) => {
                s.local_get(self.local(*w));
            }
            // An argument that is a literal, which is never freed.
            TExprKind::Str(_) => self.expr(s, e),
            TExprKind::Load { obj, offset, .. } => {
                self.borrowed_read(s, obj);
                self.load(s, e.ty, self.load_place(obj, *offset));
            }
            // The array is read the same way: the borrowed variable keeps
            // it alive too.
            TExprKind::ArrayOp(ArrayOp::Get(site), args, tmps) => {
                let bytes = self.array_info(args[0].ty).1;
                let (ta, ti) = (self.local(tmps[0]), self.local(tmps[1]));
                self.borrowed_read(s, &args[0]);
                s.local_set(ta);
                self.expr(s, &args[1]);
                s.local_set(ti);
                if self.bounds_site(e, *site).is_some() {
                    self.array_bounds(s, ta, ti, *site, self.kept_len(&args[0]));
                }
                if self.rc.unwrap().pairs.contains(&e.ty) {
                    s.local_get(ta)
                        .local_get(ti)
                        .i32_wrap_i64()
                        .i32_const(4)
                        .i32_shl()
                        .i32_add()
                        .i32_const(ARR_SLOTS as i32)
                        .i32_add();
                } else {
                    self.array_slot(s, ta, ti, bytes);
                    self.elem_load(s, e.ty, bytes);
                }
            }
            _ => unreachable!("a borrowed variable is assigned a borrowed value"),
        }
    }

    /// An owned read materializes a tuple before releasing the array.
    /// A borrowed read addresses the tuple body in its slot.
    fn array_get(
        &self,
        s: &mut InstructionSink<'_>,
        site: Option<u32>,
        args: &[TExpr],
        tmps: &[u32],
        ty: Ty,
        dup: bool,
    ) {
        let bytes = self.array_info(args[0].ty).1;
        let (ta, ti) = (self.local(tmps[0]), self.local(tmps[1]));
        // A variable, or a field of one, is read without a reference.
        let owned = !self.lent_over(&args[0], &args[1]);
        if owned {
            self.expr(s, &args[0]);
        } else {
            self.lend(s, &args[0]);
        }
        s.local_set(ta);
        self.expr(s, &args[1]);
        s.local_set(ti);
        // No site: the loop around made sure the read is in bounds.
        if let Some(site) = site {
            self.array_bounds(s, ta, ti, site, self.kept_len(&args[0]));
        }
        if self.rc.unwrap().pairs.contains(&ty) {
            s.local_get(ta)
                .local_get(ti)
                .i32_wrap_i64()
                .i32_const(4)
                .i32_shl()
                .i32_add()
                .i32_const(ARR_SLOTS as i32)
                .i32_add();
            if dup {
                let dst = self.rc_scratch + 1;
                s.i64_extend_i32_u().local_set(ti);
                self.alloc(s, 2 * SLOT, dst);
                s.local_set(dst);
                s.local_get(dst).i32_const(0).i32_store(mem(0, 2));
                let TyKind::Adt(_, xs) = self.types.kind(ty) else {
                    unreachable!()
                };
                for (j, field) in xs.iter().enumerate() {
                    let offset = if j == 0 { BESIDE_TAG } else { ENUM_HEADER };
                    s.local_get(dst).local_get(ti).i32_wrap_i64();
                    self.load(s, *field, offset);
                    self.dup(s, *field);
                    self.store(s, *field, offset);
                }
                s.local_get(dst);
            }
        } else {
            self.array_slot(s, ta, ti, bytes);
            self.elem_load(s, ty, bytes);
            if dup {
                self.dup(s, ty);
            }
        }
        if owned {
            s.local_get(ta);
            self.drop_value(s, args[0].ty);
        }
    }

    /// `a.raw_take(i)` (see [`ArrayOp::Take`]): the element taken out of
    /// the array, its place left empty, where the array is this function's
    /// variable, not borrowed, and its only reference, and the element is
    /// one object in a slot of its own; read with a reference otherwise, as
    /// `raw_get` does. A variable moved here is let go of after.
    fn array_take(
        &self,
        s: &mut InstructionSink<'_>,
        site: Option<u32>,
        args: &[TExpr],
        tmps: &[u32],
        ty: Ty,
    ) {
        let (elem, bytes) = self.array_info(args[0].ty);
        let rc = self.rc.expect("arrays are reference counted");
        let var = match args[0].kind {
            TExprKind::Local(a) | TExprKind::Move(a) => Some(a),
            _ => None,
        };
        let own = var.is_some_and(|a| self.borrowed.get(a as usize) != Some(&true));
        if !own
            || !self.managed(elem)
            || self.vt(elem) != Some(ValType::I32)
            || rc.pairs.contains(&elem)
            || bytes != Slot::Eight
        {
            self.array_get(s, site, args, tmps, ty, true);
            return;
        }
        let (ta, ti) = (self.local(tmps[0]), self.local(tmps[1]));
        let moved = matches!(args[0].kind, TExprKind::Move(_));
        s.local_get(self.local(var.expect("a variable")));
        s.local_set(ta);
        self.expr(s, &args[1]);
        s.local_set(ti);
        if let Some(site) = site {
            self.array_bounds(s, ta, ti, site, self.kept_len(&args[0]));
        }
        s.local_get(ta).i32_const(HEADER as i32).i32_sub();
        if rc.atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_eq();
        s.if_(BlockType::Result(ValType::I32));
        self.array_slot(s, ta, ti, bytes);
        self.elem_load(s, ty, bytes);
        self.array_slot(s, ta, ti, bytes);
        self.empty(s, ty);
        self.elem_store(s, ty, bytes);
        s.else_();
        self.array_slot(s, ta, ti, bytes);
        self.elem_load(s, ty, bytes);
        self.dup(s, ty);
        s.end();
        if moved {
            s.local_get(ta);
            self.drop_value(s, args[0].ty);
        }
    }

    /// Whether `e`, a read of an array, is in bounds without a check: the
    /// loop around made sure of it, or the range analysis proved it.
    fn is_inside(&self, e: &TExpr) -> bool {
        self.inside[..self.inside_n].contains(&(e as *const TExpr))
            || self.ranges.in_bounds(e)
            || matches!(&e.kind, TExprKind::ArrayOp(ArrayOp::Get(site) | ArrayOp::TakeAt(site) | ArrayOp::Set(site), _, _)
                if self.proved_bounds.contains(site))
    }

    /// A failed check of `site`: its message, or a plain trap for code
    /// the type checker wrote (site 0).
    fn fail_at(&self, s: &mut InstructionSink<'_>, site: u32) {
        if site == 0 {
            s.unreachable();
        } else {
            self.fail(s, site);
        }
    }

    fn array_bounds(
        &self,
        s: &mut InstructionSink<'_>,
        ta: u32,
        ti: u32,
        site: u32,
        kept: Option<u32>,
    ) {
        s.local_get(ti);
        match kept {
            Some(len) => s.local_get(len),
            None => s.local_get(ta).i32_load(mem(ARR_LEN, 2)),
        };
        s.i64_extend_i32_u().i64_ge_u().if_(BlockType::Empty);
        if site == 0 {
            s.unreachable();
        } else {
            self.fail(s, site);
        }
        s.end();
    }

    /// The address of slot `ti` of the array in `ta`, less [`ARR_SLOTS`].
    fn array_slot(&self, s: &mut InstructionSink<'_>, ta: u32, ti: u32, bytes: Slot) {
        s.local_get(ta)
            .local_get(ti)
            .i32_wrap_i64()
            .i32_const(shift(bytes))
            .i32_shl()
            .i32_add();
    }

    fn borrow(&self, s: &mut InstructionSink<'_>, e: &TExpr) -> bool {
        if !self.managed(e.ty) {
            self.expr(s, e);
            return false;
        }
        if self.lent(e) {
            self.lend(s, e);
            return false;
        }
        self.expr(s, e);
        s.local_tee(self.rc_scratch);
        true
    }

    /// Whether `e` is a variable, or a field of one (`m.keys`, `a.b.c`):
    /// what the variable holds keeps it alive, so something that only reads
    /// it (its length, an element, a byte) takes no reference.
    fn lent(&self, e: &TExpr) -> bool {
        match &e.kind {
            TExprKind::Local(_) => true,
            TExprKind::Move(i) => self.kept == Some(*i),
            TExprKind::Load { obj, take, .. } => {
                self.managed(e.ty) && self.lent(obj) && (!take || self.stays_in(e))
            }
            _ => false,
        }
    }

    /// Whether `e` reads a field that stays where it is (see
    /// [`Ctx::stays`]), or something in it: it is not taken out, though
    /// nothing reads it again.
    fn stays_in(&self, e: &TExpr) -> bool {
        self.stays != 0
            && field_read(e).is_some_and(|(x, offset)| {
                self.kept == Some(x) && offset / SLOT < 64 && self.stays >> (offset / SLOT) & 1 == 1
            })
    }

    /// Whether `e`, the value of another field of a struct built in the
    /// memory of the variable `x`, leaves the fields of `x` that stay as
    /// they are: all it does with `x` is read fields of it and lend it to a
    /// function. (Within another struct that takes a variable's memory,
    /// [`Ctx::kept`] is that variable.)
    fn leaves(&self, e: &TExpr, x: u32) -> bool {
        let own = match &e.kind {
            TExprKind::Local(y) | TExprKind::Move(y) | TExprKind::SetLocal(y, _) => *y != x,
            TExprKind::Load { .. } if field_read(e).is_some_and(|(y, _)| y == x) => return true,
            TExprKind::Call(Callee::Func(_), args) => {
                return args
                    .iter()
                    .all(|a| matches!(a.kind, TExprKind::Local(y) if y == x) || self.leaves(a, x));
            }
            TExprKind::Alloc { .. } if self.shells.contains_key(&(e as *const TExpr)) => {
                return !names(e, x);
            }
            TExprKind::Match { arms, .. } => arms
                .iter()
                .all(|a| a.restore != Some(x) && a.put_back.is_none_or(|(y, _)| y != x)),
            _ => true,
        };
        let mut all = own;
        for_each_child_ref(e, &mut |c| all = all && self.leaves(c, x));
        all
    }

    /// [`Ctx::lent`], for a read that runs `then` between taking `e` and
    /// reading it (an element's index): it is lent only if `then` leaves the
    /// variable alone, since giving it away or assigning it (`a.at({ a = b;
    /// 0 })`) could free what is about to be read.
    fn lent_over(&self, e: &TExpr, then: &TExpr) -> bool {
        self.lent(e) && self.kept_over(e, then)
    }

    /// Emits `e`, a string or another object, for something that only reads
    /// it, after which `then` runs before the read. True if a reference was taken, which the
    /// caller drops after the read; false if `e` is read where it is: a
    /// literal, or a variable, a field of one or an element of such an array
    /// (see [`Ctx::lent_element`]) that `then` leaves alone.
    fn read_only(&self, s: &mut InstructionSink<'_>, e: &TExpr, then: Option<&TExpr>) -> bool {
        let kept = |x: &TExpr| self.lent(x) && then.is_none_or(|t| self.kept_over(x, t));
        match &e.kind {
            TExprKind::Str(_) => self.expr(s, e),
            _ if kept(e) => self.lend(s, e),
            _ if self.lent_element(e) && then.is_none_or(|t| self.kept_over(e, t)) => {
                self.lend_element(s, e)
            }
            _ => {
                self.expr(s, e);
                return true;
            }
        }
        false
    }

    /// Whether `e` is an element of an array that a variable or a field of
    /// one holds, or a field of such an element (`xs.at(i)`,
    /// `xs.at(i).a.b`): what reads it at once takes no reference, since the
    /// variable keeps the array, which keeps the element, which keeps the
    /// field. The index leaves the variable alone.
    fn lent_element(&self, e: &TExpr) -> bool {
        self.managed(e.ty)
            && match &e.kind {
                TExprKind::ArrayOp(ArrayOp::Get(_), args, _) => self.lent_over(&args[0], &args[1]),
                TExprKind::Load {
                    obj, take: false, ..
                } => self.lent_element(obj),
                _ => false,
            }
    }

    /// Emits `e`, which [`Ctx::lent_element`] accepts, with no reference
    /// taken.
    fn lend_element(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            TExprKind::ArrayOp(ArrayOp::Get(site), args, tmps) => {
                let site = self.bounds_site(e, *site);
                self.array_get(s, site, args, tmps, e.ty, false);
            }
            TExprKind::Load { obj, offset, .. } => {
                self.lend_element(s, obj);
                self.load(s, e.ty, self.load_place(obj, *offset));
            }
            _ => unreachable!("an element of an array or a field of one"),
        }
    }

    /// Whether `then` leaves alone the variable that `e`, which
    /// [`Ctx::lent`] or [`Ctx::lent_element`] accepts, is read from: it
    /// neither gives it away, nor assigns it, nor takes a field out of it.
    ///
    /// (The variable kept for the struct being built in its memory is not
    /// given away by `move s` in `(move s).at`: that only reads it, unless it
    /// takes the field out.)
    fn kept_over(&self, e: &TExpr, then: &TExpr) -> bool {
        self.root(e).is_some_and(|v| !self.lets_go(then, v))
    }

    /// The variable that a value [`Ctx::kept_over`] asks of is read from.
    fn root(&self, e: &TExpr) -> Option<u32> {
        match &e.kind {
            TExprKind::Local(i) => Some(*i),
            TExprKind::Move(i) if self.kept == Some(*i) => Some(*i),
            TExprKind::Load { obj, .. } => self.root(obj),
            TExprKind::ArrayOp(ArrayOp::Get(_), args, _) => self.root(&args[0]),
            _ => None,
        }
    }

    fn lets_go(&self, e: &TExpr, v: u32) -> bool {
        if self.kept == Some(v) && field_read(e).is_some_and(|(x, _)| x == v) {
            fn taken(e: &TExpr) -> bool {
                match &e.kind {
                    TExprKind::Load { obj, take, .. } => *take || taken(obj),
                    e => matches!(e, TExprKind::Move(_)),
                }
            }
            return self.managed(e.ty) && taken(e) && !self.stays_in(e);
        }
        let mut found = match &e.kind {
            TExprKind::Move(i) | TExprKind::SetLocal(i, _) => *i == v,
            // A field moved out of the variable, which is read again for
            // another (any field: which one is not asked).
            TExprKind::Load { take: true, .. } => self.root(e) == Some(v),
            _ => false,
        };
        for_each_child_ref(e, &mut |c| found = found || self.lets_go(c, v));
        found
    }

    /// Whether the argument `k` of `args` can be lent to a closure's body put
    /// in place of its call: a variable, a field of one, or an element of an
    /// array one holds, where no argument after it lets go of the variable.
    fn lendable(&self, args: &[TExpr], k: usize) -> bool {
        let (held, index) = match &args[k].kind {
            TExprKind::ArrayOp(ArrayOp::Get(_) | ArrayOp::Take | ArrayOp::TakeAt(_), xs, _) => {
                (&xs[0], Some(&xs[1]))
            }
            _ => (&args[k], None),
        };
        let mut then = index.into_iter().chain(&args[k + 1..]);
        self.lent(held) && then.all(|x| self.kept_over(held, x))
    }

    /// Emits `e`, which [`Ctx::lendable`] accepts, with no reference taken.
    fn lend_arg(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            TExprKind::ArrayOp(ArrayOp::Get(site), xs, tmps) => {
                let site = self.bounds_site(e, *site);
                self.array_get(s, site, xs, tmps, e.ty, false);
            }
            // Lent, an element is left where it is.
            TExprKind::ArrayOp(op @ (ArrayOp::Take | ArrayOp::TakeAt(_)), xs, tmps) => {
                let site = match op {
                    ArrayOp::TakeAt(site) => *site,
                    _ => 0,
                };
                let site = self.bounds_site(e, site);
                self.array_get(s, site, xs, tmps, e.ty, false);
            }
            _ => self.lend(s, e),
        }
    }

    /// Emits `e`, which [`Ctx::lent`] accepts, with no reference taken.
    fn lend(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            TExprKind::Local(i) | TExprKind::Move(i) => {
                s.local_get(self.local(*i));
            }
            TExprKind::Load { obj, offset, .. } => {
                self.lend(s, obj);
                self.load(s, e.ty, self.load_place(obj, *offset));
            }
            _ => unreachable!("a variable or a field of one"),
        }
    }

    /// Emits `e`, with the `ayu why` hooks that follow it: the binding of
    /// an assignment, and a call of the standard library or a builtin.
    fn expr(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        self.marked(s, e.span, |s| self.expr_told(s, e));
    }

    /// The import `ayu:replay.seal`, if `e` is a call whose answers a
    /// recording seals (see [`crate::sealed`]).
    fn seal_hook(&self, e: &TExpr) -> Option<u32> {
        let (seal, calls) = self.seal?;
        (matches!(e.kind, TExprKind::Call(Callee::Func(_), _)) && calls.contains(&e.span))
            .then_some(seal)
    }

    /// Runs `write`, whose instructions are from the line of `span`, in a
    /// module that has the marks.
    fn marked(
        &self,
        s: &mut InstructionSink<'_>,
        span: crate::error::Span,
        write: impl FnOnce(&mut InstructionSink<'_>),
    ) {
        let Some(marks) = self.marks else {
            return write(s);
        };
        let before = marks.enter(s, span);
        write(s);
        marks.leave(s, before);
    }

    /// Runs `body`, which writes the body of `f` where it is called.
    fn marked_body(&self, f: &TFunc, body: impl FnOnce()) {
        match self.marks {
            Some(marks) => marks.expanded(f.prelude, body),
            None => body(),
        }
    }

    /// [`Ctx::expr`], and what `ayu why` is told of it.
    fn expr_told(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        let Some(w) = self.why else {
            return self.expr_inner(s, e);
        };
        self.expr_inner(s, e);
        match &e.kind {
            TExprKind::SetLocal(i, v) => {
                if self.vt(v.ty).is_some() {
                    let name = self.why_local_name(*i);
                    let site = w.sites.site(crate::why::Site {
                        shape: w.sites.shape(v.ty),
                        a: *i,
                        ..self.why_base(crate::why::Kind::Bind, e.span, name, crate::why::reads(v))
                    });
                    s.local_get(self.local(*i));
                    self.why_value(s, site, v.ty);
                    s.drop();
                }
            }
            TExprKind::Call(
                Callee::Builtin(Builtin::Print | Builtin::PrintStr | Builtin::Eprint),
                _,
            ) => {}
            TExprKind::Call(callee @ (Callee::Builtin(_) | Callee::Func(_)), args) => {
                let (name, effects) = match callee {
                    Callee::Builtin(b) => (
                        b.name().to_string(),
                        b.effect().map_or("", |e| e.name()).to_string(),
                    ),
                    // What makes an `Err` with its provenance is not a call
                    // of the program's (SPEC §5).
                    Callee::Func(g)
                        if crate::typeck::provenance_helper(&self.funcs[*g]).is_some() =>
                    {
                        return;
                    }
                    Callee::Func(g) if !why_instrumented(&self.funcs[*g]) => {
                        let f = &self.funcs[*g];
                        (
                            crate::why::callee_name(&f.name),
                            f.effects.names().join(","),
                        )
                    }
                    _ => return,
                };
                let mut reads = Vec::new();
                for a in args {
                    reads.extend(crate::why::reads(a));
                }
                reads.sort_unstable();
                reads.dedup();
                let site = w.sites.site(crate::why::Site {
                    text: effects,
                    ..self.why_base(crate::why::Kind::Call, e.span, name, reads)
                });
                s.i32_const(site as i32).call(w.imports.mark);
            }
            _ => {}
        }
    }

    /// A part of `measure { ... }` (see [`BenchOp`]).
    fn bench_op(&self, s: &mut InstructionSink<'_>, op: BenchOp, args: &[TExpr]) {
        // A region (see `src/region.rs`): its state is the allocator's
        // lists, from `FREE_LISTS` to `STATIC_START`, then where the heap
        // ended, kept in an object of their own.
        let state = (STATIC_START - FREE_LISTS) as i32;
        let site = |k: usize| match args[k].kind {
            TExprKind::Int(k) => self.region_globals + k as u32,
            _ => unreachable!("a region's site is a number"),
        };
        // With threads, the site's cell of [`REGION_WAITS`].
        let waits = |k: usize| match args[k].kind {
            TExprKind::Int(k) => (REGION_WAITS + 4 * (k as u32 % REGION_WAITS_CELLS)) as i32,
            _ => unreachable!("a region's site is a number"),
        };
        match op {
            // Opens a region unless the site waits: then counts one down.
            // A page's tasks are in one instance, with one cache: a task
            // that waits in a region would leave the others in it. A page
            // with tasks has none.
            BenchOp::RegionWorth if self.paged => {
                s.i32_const(0);
                return;
            }
            BenchOp::RegionWorth if self.threaded => {
                let (at, n) = (waits(0), self.rc_scratch);
                s.i32_const(at).i32_load(mem(0, 2)).local_tee(n);
                s.if_(BlockType::Result(ValType::I32));
                s.i32_const(at)
                    .local_get(n)
                    .i32_const(1)
                    .i32_sub()
                    .i32_store(mem(0, 2));
                s.i32_const(0);
                s.else_();
                s.i32_const(1);
                s.end();
                return;
            }
            BenchOp::RegionWorth => {
                let g = site(0);
                s.global_get(g);
                s.if_(BlockType::Result(ValType::I32));
                s.global_get(g).i32_const(1).i32_sub().global_set(g);
                s.i32_const(0);
                s.else_();
                s.i32_const(1);
                s.end();
                return;
            }
            BenchOp::RegionBegin if self.threaded => {
                s.call(self.helper(REGION_BEGIN));
                if let Some(b) = self.bench {
                    // Not the program's: a bench's counts leave it out.
                    let kept = CACHE_SIZE as i64 + 8;
                    for (g, by) in [(b.globals, 1), (b.globals + 1, kept)] {
                        s.global_get(g).i64_const(by).i64_sub().global_set(g);
                    }
                }
                s.i64_extend_i32_u();
                return;
            }
            BenchOp::RegionEnd if self.threaded => {
                self.expr(s, &args[0]);
                s.i32_wrap_i64().call(self.helper(REGION_END));
                // As without threads: after a region that made little, the
                // site goes without one for a while.
                s.i32_const(REGION_WORTH).i32_lt_u();
                s.if_(BlockType::Empty);
                s.i32_const(waits(1))
                    .i32_const(REGION_WAIT)
                    .i32_store(mem(0, 2));
                s.end();
                return;
            }
            BenchOp::RegionBegin => {
                let p = self.rc_scratch;
                s.i32_const(state + 8).call(self.alloc_index).local_set(p);
                if let Some(b) = self.bench {
                    // Not the program's: a bench's counts leave it out.
                    for (g, by) in [(b.globals, 1), (b.globals + 1, state as i64 + 8)] {
                        s.global_get(g).i64_const(by).i64_sub().global_set(g);
                    }
                }
                s.local_get(p)
                    .i32_const(FREE_LISTS as i32)
                    .i32_const(state)
                    .memory_copy(0, 0);
                s.local_get(p)
                    .global_get(HEAP_PTR)
                    .i32_store(mem(state as u32, 2));
                s.i32_const(FREE_LISTS as i32)
                    .i32_const(0)
                    .i32_const(state)
                    .memory_fill(0);
                s.local_get(p).i64_extend_i32_u();
                return;
            }
            BenchOp::RegionEnd => {
                let p = self.rc_scratch;
                self.expr(s, &args[0]);
                s.i32_wrap_i64().local_set(p);
                if std::env::var_os("AYU_REGION_POISON").is_some() {
                    // Tests: what was given back reads as garbage, so a
                    // value used after its region ends shows.
                    s.local_get(p)
                        .i32_load(mem(state as u32, 2))
                        .i32_const(0xEE)
                        .global_get(HEAP_PTR)
                        .local_get(p)
                        .i32_load(mem(state as u32, 2))
                        .i32_sub()
                        .memory_fill(0);
                }
                // A region that made little cost more than it saved: the
                // site goes without one for a while.
                s.global_get(HEAP_PTR)
                    .local_get(p)
                    .i32_load(mem(state as u32, 2))
                    .i32_sub()
                    .i32_const(REGION_WORTH)
                    .i32_lt_u();
                s.if_(BlockType::Empty);
                s.i32_const(REGION_WAIT).global_set(site(1));
                s.end();
                s.local_get(p)
                    .i32_load(mem(state as u32, 2))
                    .global_set(HEAP_PTR);
                s.i32_const(FREE_LISTS as i32)
                    .local_get(p)
                    .i32_const(state)
                    .memory_copy(0, 0);
                s.local_get(p).call(
                    self.rc
                        .expect("a module that counts references")
                        .free_index(),
                );
                return;
            }
            BenchOp::Forget => {
                let x = &args[0];
                // The variable is left empty, whether or not it owns what
                // it holds: nothing reads it again, and nothing may let go
                // of what it held.
                if let TExprKind::Local(l) | TExprKind::Move(l) = x.kind {
                    if self.vt(x.ty).is_some() {
                        self.empty(s, x.ty);
                        s.local_set(self.local(l));
                    }
                    return;
                }
                self.expr(s, x);
                if self.vt(x.ty).is_some() {
                    s.drop();
                }
                return;
            }
            BenchOp::Release => {
                let x = &args[0];
                self.expr(s, x);
                if self.managed(x.ty) {
                    self.drop_value(s, x.ty);
                } else if self.vt(x.ty).is_some() {
                    s.drop();
                }
                return;
            }
            _ => {}
        }
        let b = self.bench.expect("a module with a bench block");
        let (objects, bytes, word) = (b.globals, b.globals + 1, b.globals + 2);
        match op {
            // The counts start at zero, then the clock.
            BenchOp::Start => {
                for (i, g) in [objects, bytes].into_iter().enumerate() {
                    s.i64_const(0).global_set(g);
                    if self.threaded {
                        s.i32_const((BENCH_COUNTS + 8 * i as u32) as i32)
                            .i64_const(0)
                            .i64_atomic_store(mem(0, 3));
                    }
                }
                s.call(b.start);
            }
            // A value that is counted is dropped, which reads it. Any other
            // is mixed into the word that `stop` takes.
            BenchOp::Keep => {
                let x = &args[0];
                self.expr(s, x);
                let Some(v) = val_type(self.types, x.ty) else {
                    return;
                };
                if self.rc.is_some() && managed(self.types, x.ty) {
                    return self.drop_value(s, x.ty);
                }
                match v {
                    ValType::I32 => {
                        s.i64_extend_i32_u();
                    }
                    ValType::F64 => {
                        s.i64_reinterpret_f64();
                    }
                    ValType::F32 => {
                        s.f64_promote_f32().i64_reinterpret_f64();
                    }
                    _ => {}
                }
                s.global_get(word).i64_xor().global_set(word);
            }
            // This thread's counts and those of the tasks that have ended.
            BenchOp::Stop => {
                for (i, g) in [objects, bytes].into_iter().enumerate() {
                    s.global_get(g);
                    if self.threaded {
                        s.i32_const((BENCH_COUNTS + 8 * i as u32) as i32)
                            .i64_atomic_load(mem(0, 3))
                            .i64_add();
                    }
                }
                s.global_get(word).call(b.stop);
            }
            BenchOp::RegionWorth
            | BenchOp::RegionBegin
            | BenchOp::RegionEnd
            | BenchOp::Forget
            | BenchOp::Release => {
                unreachable!("emitted above")
            }
        }
    }

    /// At the end of a task, before it is seen to have ended: adds what it
    /// allocated to the module's counts. It allocates nothing after.
    fn bench_leave(&self, s: &mut InstructionSink<'_>) {
        let Some(b) = self.bench else { return };
        for i in 0..2 {
            s.i32_const((BENCH_COUNTS + 8 * i) as i32)
                .global_get(b.globals + i)
                .i64_atomic_rmw_add(mem(0, 3))
                .drop();
        }
    }

    fn expr_inner(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            // The value is kept in its global while the host runs the case,
            // which borrows it; then it is dropped.
            TExprKind::CaseRun { test, case, value } => {
                let cell = value
                    .as_ref()
                    .and_then(|v| self.case_cells.of(self.types, v.ty).map(|g| (g, v.ty)));
                if let Some(v) = value {
                    self.expr(s, v);
                    match cell {
                        Some((g, _)) => {
                            s.global_set(g);
                        }
                        None => {
                            if val_type(self.types, v.ty).is_some() {
                                self.drop_value(s, v.ty);
                            }
                        }
                    }
                }
                match self.case_run {
                    CaseRun::Host(run) => {
                        s.i32_const(*case as i32)
                            .i32_const(0)
                            .i32_const(0)
                            .call(run);
                    }
                    CaseRun::Direct(bodies) => {
                        s.call(self.import_count + bodies[&(*test, *case)]);
                    }
                }
                if let Some((g, ty)) = cell
                    && self.managed(ty)
                {
                    s.global_get(g);
                    self.drop_value(s, ty);
                }
            }
            // The case's own reference to the value `run case` keeps.
            TExprKind::CaseValue => {
                if let Some(g) = self.case_cells.of(self.types, e.ty) {
                    s.global_get(g);
                    self.dup(s, e.ty);
                }
            }
            TExprKind::Bench(op, args) => self.bench_op(s, *op, args),
            TExprKind::Mock(op, args) => {
                let slot = |k: u32| (self.strings.mocks + 4 * k) as i32;
                match *op {
                    // Atomic where threads share the slot.
                    MockOp::Set(k) => {
                        s.i32_const(slot(k));
                        self.expr(s, &args[0]);
                        if self.threaded {
                            s.i32_atomic_store(mem(0, 2));
                        } else {
                            s.i32_store(mem(0, 2));
                        }
                    }
                    MockOp::Get(k) | MockOp::IsSet(k) => {
                        s.i32_const(slot(k));
                        if self.threaded {
                            s.i32_atomic_load(mem(0, 2));
                        } else {
                            s.i32_load(mem(0, 2));
                        }
                        if matches!(op, MockOp::Get(_)) {
                            self.dup(s, e.ty);
                        } else {
                            s.i32_const(0).i32_ne();
                        }
                    }
                }
            }
            TExprKind::Int(n) => {
                s.i64_const(*n);
            }
            TExprKind::Bool(b) => {
                s.i32_const(*b as i32);
            }
            TExprKind::Unit => {}
            TExprKind::Local(i) => {
                if self.vt(e.ty).is_some() {
                    s.local_get(self.local(*i));
                    self.dup(s, e.ty);
                }
            }
            TExprKind::Move(i) => {
                // The last use: take the variable's reference and leave it empty.
                if self.vt(e.ty).is_some() {
                    s.local_get(self.local(*i));
                    if self.managed(e.ty) {
                        self.empty(s, e.ty);
                        s.local_set(self.local(*i));
                    }
                }
            }
            // A borrowed variable holds no reference: what it is assigned
            // is a borrowed local or a field of one (see `perceus::borrow`),
            // read as it is.
            TExprKind::SetLocal(i, v) if self.borrowed.get(*i as usize) == Some(&true) => {
                self.borrowed_read(s, v);
                s.local_set(self.local(*i));
            }
            // `text = text + "w${n},"`: each part of what is added goes
            // after `text` in turn, where the parts would be put together
            // in a string of their own first. `text` is given up to the
            // first `+`, which adds to it where it is when nothing else
            // holds it (see [`str_concat_function`]), and so do the rest.
            // The parts are evaluated in the same order, and `+` owns
            // what it is given either way.
            TExprKind::SetLocal(i, v)
                if self.why.is_none()
                    && v.ty == Types::STRING
                    && matches!(&v.kind, TExprKind::Binary(BinOp::Add, l, r)
                        if matches!(l.kind, TExprKind::Move(m) if m == *i)
                            && matches!(r.kind, TExprKind::Binary(BinOp::Add, ..))) =>
            {
                let TExprKind::Binary(_, l, r) = &v.kind else {
                    unreachable!("matched above")
                };
                self.expr(s, l);
                self.append_parts(s, r);
                self.release_local(s, *i);
                s.local_set(self.local(*i));
            }
            TExprKind::SetLocal(i, v) => {
                self.expr(s, v);
                if self.vt(v.ty).is_some() {
                    self.release_local(s, *i);
                    s.local_set(self.local(*i));
                }
            }
            TExprKind::Call(Callee::Builtin(b @ (Builtin::PrintStr | Builtin::Eprint)), args)
                if self.rc.is_some() =>
            {
                // The host only reads the string.
                self.expr(s, &args[0]);
                self.why_out(s, &args[0], e.span);
                s.local_tee(self.rc_scratch);
                s.call(self.func_index(Callee::Builtin(*b)));
                s.local_get(self.rc_scratch);
                self.drop_value(s, Types::STRING);
            }
            TExprKind::Call(Callee::Builtin(Builtin::Read), args) => {
                // The guest allocates the string and the host fills it.
                let conn = self.rc_scratch + 1;
                let text = self.rc_scratch;
                self.expr(s, &args[0]);
                s.local_set(conn);
                s.i32_const((STR_BYTES + READ_CAP) as i32)
                    .call(self.alloc_index)
                    .local_set(text);
                s.local_get(text)
                    .local_get(conn)
                    .local_get(text)
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .i32_const(READ_CAP as i32);
                if self.threaded {
                    s.call(self.helper(GIVE_BACK));
                }
                s.call(self.func_index(Callee::Builtin(Builtin::Read)))
                    .i32_store(mem(STR_LEN, 2));
                s.local_get(text);
            }
            TExprKind::Call(Callee::Builtin(Builtin::ReadBytes), args) => {
                // As `read`, into a `Bytes` the guest allocates with room
                // for `READ_CAP` bytes.
                let conn = self.rc_scratch + 1;
                let bytes = self.rc_scratch;
                self.expr(s, &args[0]);
                s.local_set(conn);
                s.i32_const((ARR_SLOTS + READ_CAP) as i32)
                    .call(self.alloc_index)
                    .local_set(bytes);
                s.local_get(bytes)
                    .i32_const(READ_CAP as i32)
                    .i32_store(mem(ARR_CAP, 2));
                s.local_get(bytes)
                    .local_get(conn)
                    .local_get(bytes)
                    .i32_const(ARR_SLOTS as i32)
                    .i32_add()
                    .i32_const(READ_CAP as i32);
                if self.threaded {
                    s.call(self.helper(GIVE_BACK));
                }
                s.call(self.func_index(Callee::Builtin(Builtin::ReadBytes)))
                    .i32_store(mem(ARR_LEN, 2));
                s.local_get(bytes);
            }
            TExprKind::Call(Callee::Builtin(b), args) if b.takes_bytes() => {
                // As a take, into a `Bytes` of exactly `n` bytes.
                let (bytes, n) = (self.rc_scratch, self.rc_scratch + 1);
                self.expr(s, &args[0]);
                s.i32_wrap_i64().local_set(n);
                s.local_get(n)
                    .i32_const(ARR_SLOTS as i32)
                    .i32_add()
                    .call(self.alloc_index)
                    .local_set(bytes);
                s.local_get(bytes).local_get(n).i32_store(mem(ARR_CAP, 2));
                s.local_get(bytes).local_get(n).i32_store(mem(ARR_LEN, 2));
                s.local_get(bytes)
                    .i32_const(ARR_SLOTS as i32)
                    .i32_add()
                    .local_get(n)
                    .call(self.func_index(Callee::Builtin(*b)));
                s.local_get(bytes);
            }
            TExprKind::Call(Callee::Builtin(b), args) if b.takes() => {
                // The host holds a string of `n` bytes: allocate it, and the
                // host copies the bytes in.
                let (text, n) = (self.rc_scratch, self.rc_scratch + 1);
                self.expr(s, &args[0]);
                s.i32_wrap_i64().local_set(n);
                s.local_get(n)
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .call(self.alloc_index)
                    .local_set(text);
                s.local_get(text).local_get(n).i32_store(mem(STR_LEN, 2));
                s.local_get(text)
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .local_get(n)
                    .call(self.func_index(Callee::Builtin(*b)));
                // All of the environment's variables come as one text, which
                // `std/config` cuts a `Secret` out of: it is wiped too, in a
                // module that has what wipes it. (So are one variable and
                // an argument, which come the same way.)
                if *b == Builtin::EnvTake
                    && self.rc.is_some_and(|rc| rc.marks.contains(&Types::STRING))
                {
                    mark_object(s, text);
                }
                s.local_get(text);
            }
            // The host holds the value, with the reference that `expr` gives,
            // until `dom_unpark` gives it back with that reference.
            TExprKind::Call(Callee::Builtin(Builtin::DomPark), args) => {
                self.expr(s, &args[0]);
                s.call(self.func_index(Callee::Builtin(Builtin::DomPark)));
            }
            TExprKind::Call(Callee::Builtin(Builtin::DomUnpark), _) => {
                s.call(self.func_index(Callee::Builtin(Builtin::DomUnpark)));
            }
            TExprKind::Call(Callee::Builtin(b @ (Builtin::DomValue | Builtin::NetError)), _) => {
                // The host fills a string the guest allocated, and says how
                // long the text is: if it did not fit, it wrote nothing,
                // and the guest asks again with room for all of it.
                let cap = if *b == Builtin::DomValue {
                    READ_CAP
                } else {
                    ERROR_CAP
                };
                let text = self.rc_scratch;
                let n = self.rc_scratch + 1;
                let value = self.func_index(Callee::Builtin(*b));
                s.i32_const((STR_BYTES + cap) as i32)
                    .call(self.alloc_index)
                    .local_tee(text)
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .i32_const(cap as i32)
                    .call(value)
                    .local_tee(n)
                    .i32_const(cap as i32)
                    .i32_gt_u();
                s.if_(BlockType::Empty);
                if let Some(rc) = self.rc {
                    s.local_get(text).call(rc.free_index());
                }
                s.local_get(n)
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .call(self.alloc_index)
                    .local_tee(text)
                    .i32_const(STR_BYTES as i32)
                    .i32_add()
                    .local_get(n)
                    .call(value)
                    .local_set(n);
                s.end();
                s.local_get(text).local_get(n).i32_store(mem(STR_LEN, 2));
                s.local_get(text);
            }
            TExprKind::Call(Callee::Builtin(Builtin::Write), args) if self.rc.is_some() => {
                // The host only reads the string.
                self.expr(s, &args[0]);
                self.expr(s, &args[1]);
                s.local_tee(self.rc_scratch);
                s.call(self.func_index(Callee::Builtin(Builtin::Write)));
                s.local_get(self.rc_scratch);
                self.drop_value(s, Types::STRING);
            }
            // A small function of numbers (`Int.compare`): its body, with
            // the arguments in locals, in place of the call. Wasmtime does
            // not inline calls within a module.
            TExprKind::Call(Callee::Func(g), args)
                if !self.unboxed[*g] && self.inline_slots.contains_key(&(e as *const TExpr)) =>
            {
                let base = self.inline_slots[&(e as *const TExpr)];
                // A lent parameter gets the variable's value without a
                // reference, as in a call (see [`Ctx::call_into`]); one
                // read for the last time is dropped after the body.
                let lent = crate::perceus::borrowed_params(
                    Callee::Func(*g),
                    self.borrowed_params,
                    self.types,
                );
                let mut after = Vec::new();
                for (k, a) in args.iter().enumerate() {
                    match a.kind {
                        TExprKind::Local(i) if lent.get(k) == Some(&true) => {
                            s.local_get(self.local(i));
                        }
                        TExprKind::Move(i) if lent.get(k) == Some(&true) => {
                            s.local_get(self.local(i));
                            after.push((i, a.ty));
                        }
                        _ => self.expr(s, a),
                    }
                }
                for k in (0..args.len() as u32).rev() {
                    s.local_set(base + k);
                }
                let callee = &self.funcs[*g];
                // In a block that takes its value, and that a `return` in
                // it branches to with one (its variables, numbers, need
                // nothing dropped on the way).
                let vt = self.vt(callee.ret).expect("a number");
                s.block(BlockType::Result(vt));
                let depth = self.labels.depth.get() + 1;
                self.labels.open(1);
                // (Not followed again with this call's arguments, as one that
                // returns a `Result` is: `json_write` of bench/ ran 5 to 8%
                // slower with it, and nothing ran faster.)
                let body = Ctx {
                    params: &callee.params,
                    locals: &callee.locals,
                    owners: &[],
                    borrowed: &callee.borrowed,
                    reuse: None,
                    reuse_locals: &[],
                    school: None,
                    inline_base: Some(base),
                    kept: None,
                    cons: None,
                    why: None,
                    ret: callee.ret,
                    ret_unboxed: false,
                    inline_ret: Some(depth),
                    arms: None,
                    closures: None,
                    called: &[],
                    ..*self
                };
                self.marked_body(callee, || body.expr(s, &callee.body));
                s.end();
                self.labels.close(1);
                for (i, ty) in after {
                    s.local_get(self.local(i));
                    self.drop_value(s, ty);
                    self.empty(s, ty);
                    s.local_set(self.local(i));
                }
            }
            TExprKind::Call(callee, args) => {
                self.call(s, e, *callee, args);
                if self.unboxed_callee(e) {
                    self.box_unboxed(s, e.ty);
                }
            }
            TExprKind::Unary(UnOp::Neg, x) if x.ty == Types::FLOAT => {
                self.expr(s, x);
                s.f64_neg();
            }
            TExprKind::Unary(UnOp::Neg, x) if x.ty == Types::FLOAT32 => {
                self.expr(s, x);
                s.f32_neg();
            }
            TExprKind::Unary(UnOp::Neg, x) => {
                s.i64_const(0);
                self.expr(s, x);
                // `-MIN` does not fit in an Int.
                if let Some(site) = self.arith_site(SiteKind::Overflow, e) {
                    let a = self.rc_scratch + 2;
                    s.local_tee(a).local_get(a).i64_const(i64::MIN).i64_eq();
                    s.if_(BlockType::Empty);
                    self.fail(s, site);
                    s.end();
                }
                s.i64_sub();
            }
            // The nearest `Float32` to what is written, where it is one.
            TExprKind::Float(x) if e.ty == Types::FLOAT32 => {
                s.f32_const((*x as f32).into());
            }
            TExprKind::Float(x) => {
                s.f64_const((*x).into());
            }
            TExprKind::Char(c) => {
                s.i32_const(*c as i32);
            }
            TExprKind::Num(op, args) => {
                for a in args {
                    self.expr(s, a);
                }
                // Wasm takes a shift's amount modulo 64; Ayu fails outside
                // 0 to 63, with the amount, instead (a literal in range has
                // no site).
                if op.is_shift()
                    && let Some(site) = self.arith_site(SiteKind::Shift, e)
                {
                    let n = self.rc_scratch + 3;
                    s.local_tee(n).i64_const(63).i64_gt_u();
                    s.if_(BlockType::Empty);
                    s.local_get(n).global_set(FAIL_VALUES[0]);
                    self.fail(s, site);
                    s.end();
                    s.local_get(n);
                }
                let single = args.first().is_some_and(|a| a.ty == Types::FLOAT32);
                match op {
                    NumOp::FloatToInt if single => s.i64_trunc_sat_f32_s(),
                    NumOp::Floor if single => s.f32_floor(),
                    NumOp::Ceil if single => s.f32_ceil(),
                    NumOp::Trunc if single => s.f32_trunc(),
                    NumOp::Sqrt if single => s.f32_sqrt(),
                    NumOp::Abs if single => s.f32_abs(),
                    NumOp::Min if single => s.f32_min(),
                    NumOp::Max if single => s.f32_max(),
                    NumOp::IntToFloat => s.f64_convert_i64_s(),
                    NumOp::FloatToInt => s.i64_trunc_sat_f64_s(),
                    NumOp::Floor => s.f64_floor(),
                    NumOp::Ceil => s.f64_ceil(),
                    NumOp::Trunc => s.f64_trunc(),
                    NumOp::Sqrt => s.f64_sqrt(),
                    NumOp::Abs => s.f64_abs(),
                    NumOp::Min => s.f64_min(),
                    NumOp::Max => s.f64_max(),
                    NumOp::CharToInt => s.i64_extend_i32_u(),
                    NumOp::IntToChar => s.i32_wrap_i64(),
                    NumOp::WrappingAdd => s.i64_add(),
                    NumOp::WrappingSub => s.i64_sub(),
                    NumOp::WrappingMul => s.i64_mul(),
                    NumOp::WrappingNeg => s.i64_const(-1).i64_mul(),
                    NumOp::BitAnd => s.i64_and(),
                    NumOp::BitOr => s.i64_or(),
                    NumOp::BitXor => s.i64_xor(),
                    NumOp::BitNot => s.i64_const(-1).i64_xor(),
                    NumOp::ShiftLeft => s.i64_shl(),
                    NumOp::ShiftRight => s.i64_shr_s(),
                    NumOp::ShiftRightUnsigned => s.i64_shr_u(),
                    // One 32-bit rotation, which takes its amount modulo 32
                    // as Ayu does: the word and the amount are the low 32
                    // bits of each.
                    NumOp::RotateRight32 | NumOp::RotateLeft32 => {
                        let n = self.rc_scratch + 3;
                        s.local_set(n).i32_wrap_i64().local_get(n).i32_wrap_i64();
                        if *op == NumOp::RotateRight32 {
                            s.i32_rotr()
                        } else {
                            s.i32_rotl()
                        }
                        .i64_extend_i32_u()
                    }
                    NumOp::CountOnes => s.i64_popcnt(),
                    NumOp::LeadingZeros => s.i64_clz(),
                    NumOp::TrailingZeros => s.i64_ctz(),
                    NumOp::FloatToBits => s.i64_reinterpret_f64(),
                    NumOp::FloatFromBits => s.f64_reinterpret_i64(),
                    // Rounded once, from the Int: by way of a `Float` it
                    // would be rounded twice.
                    NumOp::IntToFloat32 => s.f32_convert_i64_s(),
                    NumOp::FloatToFloat32 => s.f32_demote_f64(),
                    NumOp::Float32ToFloat => s.f64_promote_f32(),
                };
            }
            TExprKind::Binary(op, l, r) if l.ty == Types::FLOAT32 => {
                self.expr(s, l);
                self.expr(s, r);
                match op {
                    BinOp::Add => s.f32_add(),
                    BinOp::Sub => s.f32_sub(),
                    BinOp::Mul => s.f32_mul(),
                    BinOp::Div => s.f32_div(),
                    BinOp::Lt => s.f32_lt(),
                    BinOp::Le => s.f32_le(),
                    BinOp::Gt => s.f32_gt(),
                    BinOp::Ge => s.f32_ge(),
                    BinOp::Eq => s.f32_eq(),
                    BinOp::Ne => s.f32_ne(),
                    BinOp::Rem | BinOp::And | BinOp::Or => {
                        unreachable!("rejected by the type checker")
                    }
                };
            }
            TExprKind::Binary(op, l, r) if l.ty == Types::FLOAT => {
                self.expr(s, l);
                self.expr(s, r);
                match op {
                    BinOp::Add => s.f64_add(),
                    BinOp::Sub => s.f64_sub(),
                    BinOp::Mul => s.f64_mul(),
                    BinOp::Div => s.f64_div(),
                    BinOp::Lt => s.f64_lt(),
                    BinOp::Le => s.f64_le(),
                    BinOp::Gt => s.f64_gt(),
                    BinOp::Ge => s.f64_ge(),
                    BinOp::Eq => s.f64_eq(),
                    BinOp::Ne => s.f64_ne(),
                    BinOp::Rem | BinOp::And | BinOp::Or => {
                        unreachable!("rejected by the type checker")
                    }
                };
            }
            TExprKind::Unary(UnOp::Not, x) => {
                self.expr(s, x);
                s.i32_eqz();
            }
            TExprKind::Binary(BinOp::And, l, r) if let Some((x, lo, hi)) = int_range(l, r) => {
                // `lo <= x && x <= hi` is one unsigned comparison: `x - lo`
                // wraps below `lo` to past `hi - lo`.
                s.local_get(self.local(x));
                if lo != 0 {
                    s.i64_const(lo).i64_sub();
                }
                s.i64_const(hi.wrapping_sub(lo)).i64_le_u();
            }
            TExprKind::Binary(op @ (BinOp::And | BinOp::Or), l, r)
                if let Some((x, len)) = index_test(*op, l, r) =>
            {
                // `0 <= x && x < b.len()` is one unsigned comparison: a
                // negative `x` is past every length. `x < 0 || x >= b.len()`
                // is the opposite one.
                s.local_get(self.local(x));
                self.expr(s, len);
                match op {
                    BinOp::And => s.i64_lt_u(),
                    _ => s.i64_ge_u(),
                };
            }
            TExprKind::Binary(BinOp::And, l, r) => {
                self.expr(s, l);
                s.if_(BlockType::Result(ValType::I32));
                self.labels.open(1);
                self.expr(s, r);
                self.labels.close(1);
                s.else_().i32_const(0).end();
            }
            TExprKind::Binary(BinOp::Or, l, r) => {
                self.expr(s, l);
                s.if_(BlockType::Result(ValType::I32));
                s.i32_const(1).else_();
                self.labels.open(1);
                self.expr(s, r);
                self.labels.close(1);
                s.end();
            }
            TExprKind::Binary(BinOp::Add, l, r) if l.ty == Types::STRING => {
                match self.sized_parts(e) {
                    Some(parts) => {
                        self.room_for(s, &parts);
                        for p in parts {
                            self.append(s, p);
                        }
                    }
                    None => {
                        self.expr(s, l);
                        self.append(s, r);
                    }
                }
            }
            TExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), l, r) if l.ty == Types::STRING => {
                // `str_eq` only reads. A side that is a variable, a field of
                // one, an element of such an array or a literal is read
                // where it is, with no reference taken; any other is a
                // string this owns, dropped after the comparison.
                // The two scratch i32s: nothing between here and the drops
                // uses them.
                let (a, b) = (self.rc_scratch, self.rc_scratch + 1);
                // With a literal: compared in place (see [`Ctx::str_is`]).
                let literal = match (&l.kind, &r.kind) {
                    (_, TExprKind::Str(text)) => Some((l, text)),
                    (TExprKind::Str(text), _) => Some((r, text)),
                    _ => None,
                };
                if let Some((other, text)) = literal {
                    let own = self.read_only(s, other, None);
                    s.local_set(a);
                    self.str_is(s, text, &|s| {
                        s.local_get(a);
                    });
                    if own {
                        s.local_get(a);
                        self.drop_value(s, other.ty);
                    }
                } else {
                    let own_l = self.read_only(s, l, Some(r));
                    let own_r = self.read_only(s, r, None);
                    if own_l || own_r {
                        s.local_set(b).local_tee(a).local_get(b);
                    }
                    s.call(self.str_base + STR_EQ);
                    if own_l {
                        s.local_get(a);
                        self.drop_value(s, l.ty);
                    }
                    if own_r {
                        s.local_get(b);
                        self.drop_value(s, r.ty);
                    }
                }
                if *op == BinOp::Ne {
                    s.i32_eqz();
                }
            }
            TExprKind::Str(text) => {
                s.i32_const(self.strings.addr(text) as i32);
            }
            TExprKind::MakeClosure { func, captures, .. } if captures.is_empty() => {
                s.i32_const(self.strings.closures[func] as i32);
            }
            TExprKind::MakeClosure {
                func,
                captures,
                tmp,
            } => {
                let size = CLOSURE_ENV + SLOT * captures.len() as u32;
                s.i32_const(size as i32)
                    .call(self.alloc_index)
                    .local_set(self.local(*tmp));
                s.local_get(self.local(*tmp))
                    .i32_const((func - self.first_closure) as i32)
                    .i32_store(mem(0, 2));
                if let Some(rc) = self.rc {
                    // Slot of the function that drops the captured values.
                    s.local_get(self.local(*tmp))
                        .i32_const((rc.closures + func - self.first_closure) as i32)
                        .i32_store(mem(4, 2));
                }
                for (i, c) in captures.iter().enumerate() {
                    s.local_get(self.local(*tmp));
                    self.expr(s, c);
                    self.store(s, c.ty, CLOSURE_ENV + SLOT * i as u32);
                }
                s.local_get(self.local(*tmp));
            }
            TExprKind::CallClosure { callee, args, tmp } => {
                // The body borrows the closure. A variable holds it until
                // the call returns; any other value is dropped after it.
                let held = match callee.kind {
                    TExprKind::Local(v) if crate::perceus::borrows_callee(callee, args) => {
                        s.local_get(self.local(v));
                        true
                    }
                    _ => {
                        self.expr(s, callee);
                        false
                    }
                };
                s.local_tee(self.local(*tmp));
                // The closure this function was compiled for, with a small
                // body (see [`closure_inlinable`]): the body, in place,
                // with the closure and the arguments in its parameters.
                // The closure, if this function was compiled for it.
                let known = match &callee.kind {
                    TExprKind::Local(v) | TExprKind::Move(v) => {
                        self.called.iter().find(|(k, _, _)| k == v).copied()
                    }
                    _ => None,
                };
                let in_place = match known {
                    Some((_, _, c))
                        if (0..args.len())
                            .all(|k| !self.managed(args[k].ty) || self.lendable(args, k)) =>
                    {
                        self.inline_slots
                            .get(&(e as *const TExpr))
                            .map(|base| (*base, c))
                    }
                    _ => None,
                };
                // A closure that passes its arguments on to a function, as
                // a function named for a closure is (`sort_by(by_value)`):
                // that function, called by name, where it borrows each
                // argument that is not a number and the argument can be
                // lent (see [`forwarded`]).
                let forward = match (in_place, known) {
                    (None, Some((_, _, c))) => {
                        forwarded(&self.funcs[c]).filter(|&h| {
                            let borrowed = crate::perceus::borrowed_params(
                                Callee::Func(h),
                                self.borrowed_params,
                                self.types,
                            );
                            // (One expanded where it is called is also
                            // compiled on its own, so it is called so too.)
                            !self.unboxed[h]
                                && args.iter().enumerate().all(|(k, a)| {
                                    !self.managed(a.ty)
                                        || borrowed.get(k) == Some(&true) && self.lendable(args, k)
                                })
                        })
                    }
                    _ => None,
                };
                if let Some(h) = forward {
                    s.drop();
                    for a in args {
                        if self.managed(a.ty) {
                            self.lend_arg(s, a);
                        } else {
                            self.expr(s, a);
                        }
                    }
                    s.call(self.func_index(Callee::Func(h)));
                } else if let Some((base, c)) = in_place {
                    s.local_set(base);
                    let f = &self.funcs[c];
                    // A parameter that is not a number the body only reads
                    // through its fields (see [`closure_inlinable`]): the
                    // argument, a variable, a field of one or an element of
                    // an array one holds, is lent to it where it is.
                    for a in args {
                        if self.managed(a.ty) {
                            self.lend_arg(s, a);
                        } else {
                            self.expr(s, a);
                        }
                    }
                    for k in (1..=args.len() as u32).rev() {
                        s.local_set(base + k);
                    }
                    let body = Ctx {
                        params: &f.params,
                        locals: &f.locals,
                        owners: &self.all_owners[c],
                        reuse_locals: &[],
                        borrowed: &f.borrowed,
                        reuse: None,
                        school: None,
                        inline_base: Some(base),
                        kept: None,
                        cons: None,
                        why: None,
                        closures: None,
                        called: &[],
                        ..*self
                    };
                    self.marked_body(f, || body.expr(s, &f.body));
                } else {
                    for a in args {
                        self.expr(s, a);
                    }
                    match known {
                        // A closure this function was compiled for: its body
                        // is called by name.
                        Some((_, body, _)) => {
                            s.call(body);
                        }
                        None => {
                            s.local_get(self.local(*tmp)).i32_load(mem(0, 2));
                            s.call_indirect(0, self.closure_types[&callee.ty]);
                        }
                    }
                }
                if !held && self.managed(callee.ty) {
                    s.local_get(self.local(*tmp));
                    self.drop_value(s, callee.ty);
                }
            }
            // Two strings in variables are compared where they are: no
            // reference is added, and the helper drops none.
            TExprKind::StrOp(StrOp::Compare, args) if crate::perceus::compares_borrowed(args) => {
                for a in args {
                    let TExprKind::Local(i) = a.kind else {
                        unreachable!("a variable")
                    };
                    s.local_get(self.local(i));
                }
                s.call(self.str_base + str_op_index(StrOp::Compare) + 1);
            }
            // `s.byte_at(i)`: the byte, or 0 outside the string, read where
            // it is. A variable is read without a reference, as an array's
            // element is: a call would count one and drop it again.
            TExprKind::StrOp(StrOp::Byte, args) => {
                let (text, index) = (self.rc_scratch + 1, self.rc_scratch + 2);
                let owned = !self.lent_over(&args[0], &args[1]);
                if owned {
                    self.expr(s, &args[0]);
                } else {
                    self.lend(s, &args[0]);
                }
                self.expr(s, &args[1]);
                s.local_set(index).local_set(text);
                // Also false for a negative index.
                s.local_get(index)
                    .local_get(text)
                    .i32_load(mem(STR_LEN, 2))
                    .i64_extend_i32_u()
                    .i64_lt_u();
                s.if_(BlockType::Result(ValType::I64));
                s.local_get(text)
                    .local_get(index)
                    .i32_wrap_i64()
                    .i32_add()
                    .i32_load8_u(mem(STR_BYTES, 0))
                    .i64_extend_i32_u();
                s.else_().i64_const(0).end();
                if owned {
                    s.local_get(text);
                    self.drop_value(s, args[0].ty);
                }
            }
            // `s.raw_word(i, n)`: four or eight bytes of the string as one
            // number, read where they are as a byte is. The prelude gives it
            // bytes that are in the string.
            TExprKind::StrOp(StrOp::Word, args) => {
                let (text, index) = (self.rc_scratch + 1, self.rc_scratch + 2);
                let owned = !self.lent_over(&args[0], &args[1]);
                if owned {
                    self.expr(s, &args[0]);
                } else {
                    self.lend(s, &args[0]);
                }
                self.expr(s, &args[1]);
                s.local_set(index).local_set(text);
                s.local_get(text).local_get(index).i32_wrap_i64().i32_add();
                match const_int(&args[2]) {
                    Some(8) => s.i64_load(mem(STR_BYTES, 0)),
                    Some(4) => s.i64_load32_u(mem(STR_BYTES, 0)),
                    _ => unreachable!("raw_word reads 4 or 8 bytes"),
                };
                if owned {
                    s.local_get(text);
                    self.drop_value(s, args[0].ty);
                }
            }
            // `s.find(p)` (and `contains`) only reads: as with `==`, a side
            // that is a variable, a field of one or a literal is read where
            // it is, and any other is a string this owns, dropped after.
            TExprKind::StrOp(StrOp::Find, args) => {
                let (a, b) = (self.rc_scratch, self.rc_scratch + 1);
                let own_l = self.read_only(s, &args[0], Some(&args[1]));
                let own_r = self.read_only(s, &args[1], None);
                if own_l || own_r {
                    s.local_set(b).local_tee(a).local_get(b);
                }
                // It searches from an offset: here, the start.
                s.i64_const(0);
                s.call(self.str_base + STR_FIND_BORROWED);
                if own_l {
                    s.local_get(a);
                    self.drop_value(s, args[0].ty);
                }
                if own_r {
                    s.local_get(b);
                    self.drop_value(s, args[1].ty);
                }
            }
            TExprKind::StrOp(op, args) => {
                for a in args {
                    self.expr(s, a);
                }
                s.call(self.str_base + str_op_index(*op));
            }
            // A part of a constant, or a cell that is always the same, laid out
            // as a static object. (Not where memory waits to be used again:
            // the value is made in that.)
            TExprKind::Alloc { .. } | TExprKind::ArrayOp(ArrayOp::New, ..)
                if self.reuse.is_none()
                    && let Some(at) = self.strings.statics.get(&(e as *const TExpr as usize)) =>
            {
                s.i32_const(*at as i32);
                if self.types.is_word(e.ty) {
                    s.i64_extend_i32_u();
                }
            }
            TExprKind::ArrayOp(ArrayOp::Get(site), args, tmps) => {
                let site = self.bounds_site(e, *site);
                self.array_get(s, site, args, tmps, e.ty, true);
            }
            TExprKind::ArrayOp(op, args, tmps) => {
                let in_bounds = self.ranges.in_bounds(e);
                if !in_bounds && let ArrayOp::Set(site) = op {
                    self.why_kept(*site, e);
                }
                self.array_op(s, *op, args, tmps, e.ty, in_bounds)
            }
            TExprKind::TaskSettle(x) => {
                let release = self.borrow(s, x);
                emit_yield(s, self.sched);
                s.call(self.helper(TASK_SETTLE)).i64_extend_i32_u();
                if release {
                    s.local_get(self.rc_scratch);
                    self.drop_value(s, x.ty);
                }
            }
            TExprKind::TaskFailure(x) => {
                let table = self.strings.failures.expect("failure texts");
                let site = self.scratch + 1;
                let release = self.borrow(s, x);
                // The text of the failed site, or a general one for a site
                // the table does not have.
                s.i32_load(mem(TASK_SITE, 2)).local_tee(site);
                s.i32_const(0);
                s.local_get(site)
                    .i32_const(self.strings.failure_count as i32)
                    .i32_le_u();
                s.select();
                s.i32_const(4).i32_mul().i32_load(mem(table, 2));
                if release {
                    s.local_get(self.rc_scratch);
                    self.drop_value(s, x.ty);
                }
            }
            TExprKind::StrLen(x) => {
                let release = self.borrow(s, x);
                s.i32_load(mem(STR_LEN, 2)).i64_extend_i32_u();
                if release {
                    s.local_get(self.rc_scratch);
                    self.drop_value(s, x.ty);
                }
            }
            TExprKind::ToStr(x) => {
                self.expr(s, x);
                if x.ty == Types::INT {
                    s.call(self.str_base + INT_TO_STR);
                } else if x.ty == Types::BOOL {
                    s.if_(BlockType::Result(ValType::I32))
                        .i32_const(self.strings.addr("true") as i32)
                        .else_()
                        .i32_const(self.strings.addr("false") as i32)
                        .end();
                }
            }
            TExprKind::Binary(op @ (BinOp::Div | BinOp::Rem), l, r) if l.ty == Types::INT => {
                self.divide(s, *op, l, r, e);
            }
            TExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), l, r)
                if l.ty == Types::INT
                    && let Some(site) = self.arith_site(SiteKind::Overflow, e) =>
            {
                self.checked_arith(s, *op, l, r, site);
            }
            // `g_same`: whether both are the same object.
            TExprKind::Binary(BinOp::Eq, l, r)
                if matches!(
                    self.types.kind(l.ty),
                    TyKind::Adt(..) | TyKind::Fn(..) | TyKind::Unit
                ) =>
            {
                if val_type(self.types, l.ty) != Some(ValType::I32) {
                    self.expr(s, l);
                    // A value held in one word, or none: taken as another.
                    if l.ty != Types::UNIT {
                        self.drop_value(s, l.ty);
                    }
                    self.expr(s, r);
                    if l.ty != Types::UNIT {
                        self.drop_value(s, r.ty);
                    }
                    s.i32_const(i32::from(l.ty == Types::UNIT));
                } else {
                    // Only looked at: a variable's, a field's or an element's
                    // takes no reference.
                    let owned = [self.read_only(s, l, Some(r)), self.read_only(s, r, None)];
                    let (a, b) = (self.rc_scratch, self.rc_scratch + 1);
                    if owned != [false, false] {
                        s.local_set(b).local_tee(a).local_get(b);
                    }
                    s.i32_eq();
                    for (of, x) in [a, b].into_iter().zip(owned) {
                        if x {
                            s.local_get(of);
                            self.drop_value(s, l.ty);
                        }
                    }
                }
            }
            TExprKind::Binary(op, l, r) => {
                self.expr(s, l);
                self.expr(s, r);
                // Bool and Char are i32s; Chars compare as unsigned code points.
                let is_bool = l.ty == Types::BOOL || l.ty == Types::CHAR;
                match (op, is_bool) {
                    (BinOp::Lt, true) => s.i32_lt_u(),
                    (BinOp::Le, true) => s.i32_le_u(),
                    (BinOp::Gt, true) => s.i32_gt_u(),
                    (BinOp::Ge, true) => s.i32_ge_u(),
                    (BinOp::Add, _) => s.i64_add(),
                    (BinOp::Sub, _) => s.i64_sub(),
                    (BinOp::Mul, _) => s.i64_mul(),
                    (BinOp::Div, _) => s.i64_div_s(),
                    (BinOp::Rem, _) => s.i64_rem_s(),
                    (BinOp::Lt, _) => s.i64_lt_s(),
                    (BinOp::Le, _) => s.i64_le_s(),
                    (BinOp::Gt, _) => s.i64_gt_s(),
                    (BinOp::Ge, _) => s.i64_ge_s(),
                    (BinOp::Eq, false) => s.i64_eq(),
                    (BinOp::Ne, false) => s.i64_ne(),
                    (BinOp::Eq, true) => s.i32_eq(),
                    (BinOp::Ne, true) => s.i32_ne(),
                    (BinOp::And | BinOp::Or, _) => unreachable!(),
                };
            }
            // A value without fields is a static object: nothing to allocate.
            TExprKind::Alloc { tag, fields, .. } if fields.is_empty() => {
                s.i32_const(self.strings.nullary[tag] as i32);
                if self.types.is_word(e.ty) {
                    s.i64_extend_i32_u();
                }
            }
            TExprKind::Alloc {
                tmp,
                tag: Some(tag),
                fields,
            } if self.types.is_word(e.ty) => {
                self.word_alloc(s, e.ty, *tag, &fields[0], self.local(*tmp));
            }
            TExprKind::Alloc { .. } => self.cell(s, e, false),
            TExprKind::List {
                items,
                cons,
                nil,
                tmp,
                list,
                stack,
            } => {
                // From `Nil`, each element in a new cell in front:
                // straight-line code, however long the list. The cells are
                // allocated by the allocator's function rather than its
                // inlined fast path, which would make two branches of each.
                let (t, l) = (self.local(*tmp), self.local(*list));
                let held = stack.filter(|_| self.vt(items[0].ty).is_some());
                if stack.is_some() {
                    for item in items {
                        self.expr(s, item);
                    }
                }
                s.i32_const(self.strings.nullary[&Some(*nil)] as i32)
                    .local_set(l);
                // The last element is on top of the stack.
                let cells: Box<dyn Iterator<Item = &TExpr>> = match stack {
                    Some(_) => Box::new(items.iter().rev()),
                    None => Box::new(items.iter()),
                };
                for item in cells {
                    if let Some(h) = held {
                        s.local_set(self.local(h));
                    }
                    let parts = || [item.ty, e.ty].into_iter();
                    let at = |i| crate::layout::place(self.types, e.ty, ENUM_HEADER, parts(), i);
                    s.i32_const(crate::layout::size(self.types, e.ty, ENUM_HEADER, parts()) as i32)
                        .call(self.alloc_index)
                        .local_tee(t)
                        .i32_const(*cons)
                        .i32_store(mem(0, 2));
                    s.local_get(t);
                    match (stack, held) {
                        (None, _) => self.expr(s, item),
                        (Some(_), Some(h)) => {
                            s.local_get(self.local(h));
                        }
                        // The element has no value to store.
                        (Some(_), None) => {}
                    }
                    self.store(s, item.ty, at(0));
                    s.local_get(t).local_get(l).i32_store(mem(at(1), 2));
                    s.local_get(t).local_set(l);
                }
                s.local_get(l);
            }
            TExprKind::Load {
                obj,
                offset,
                take: true,
            } if self.managed(e.ty) && !self.stays_in(e) => {
                self.take_field(s, obj, self.load_place(obj, *offset), e.ty)
            }
            // Read for the last time from the variable kept for the struct
            // being built in its memory: taken out of it, if it is the only
            // reference on the way (as `take` does), so that what is done
            // with the field (`w.op.push(op)`) finds it its own.
            TExprKind::Load { obj, offset, .. }
                if self.managed(e.ty)
                    && self.kept.is_some()
                    && self.kept == moved_root(obj)
                    && !self.stays_in(e) =>
            {
                self.take_field(s, obj, self.load_place(obj, *offset), e.ty)
            }
            // A field of an array's element (`xs.at(i).name`): only the field
            // gets a reference. (`ayu why` follows the element's own read.)
            TExprKind::Load { obj, offset, .. } if self.why.is_none() && self.lent_element(obj) => {
                self.lend_element(s, obj);
                self.load(s, e.ty, self.load_place(obj, *offset));
                self.dup(s, e.ty);
            }
            TExprKind::Load { obj, offset, .. } => {
                let release = self.borrow(s, obj);
                self.load(s, e.ty, self.load_place(obj, *offset));
                if let TExprKind::Local(v) = obj.kind {
                    let held = self.local_ty(v);
                    self.through(s, true, &|s| self.address(s, self.local(v), held));
                }
                self.dup(s, e.ty);
                if release {
                    s.local_get(self.rc_scratch);
                    self.drop_value(s, obj.ty);
                }
            }
            TExprKind::Block(stmts, Some(tail))
                if let Some(w) = self.element_write(stmts, tail) =>
            {
                let (_, before) = stmts.split_last().expect("the element");
                self.block(s, before, None, false);
                self.write_fields(s, &w);
                self.expr(s, w.array);
            }
            TExprKind::Block(stmts, tail) => self.block(s, stmts, tail.as_deref(), false),
            TExprKind::If(_, then, els) if let Some(yes) = self.decided(e) => {
                if let Some(arm) = if yes { Some(then) } else { els.as_ref() } {
                    s.block(block_type(self.types, e.ty));
                    self.labels.open(1);
                    self.branch(s, arm, e.ty);
                    self.labels.close(1);
                    s.end();
                }
            }
            // `if c { n = n + 1 }`: the variable takes what `c` is worth
            // (1 or 0, times the number), with no branch, which a count of
            // what a test finds would often take the wrong way.
            TExprKind::If(cond, then, None)
                if !self.every_span
                    && self.why.is_none()
                    && let Some((i, by)) = self.added_under(then) =>
            {
                self.expr(s, cond);
                // 1 for any true `Bool`, as the branch took it.
                s.i32_const(0).i32_ne().i64_extend_i32_u();
                if by != 1 {
                    s.i64_const(by).i64_mul();
                }
                s.local_get(self.local(i))
                    .i64_add()
                    .local_set(self.local(i));
            }
            TExprKind::If(cond, then, els) => {
                self.expr(s, cond);
                let branch = self.why_branch(e, "if", crate::why::reads(cond), Types::BOOL);
                self.why_value(s, branch, Types::BOOL);
                s.if_(block_type(self.types, e.ty));
                self.labels.open(1);
                self.branch(s, then, e.ty);
                if let Some(els) = els {
                    s.else_();
                    self.branch(s, els, e.ty);
                }
                self.labels.close(1);
                s.end();
                self.why_mark(s, branch);
            }
            TExprKind::While(cond, body) => {
                // The arrays this loop only pushes to: the length of each
                // is in a local from here to the loop's end, where it is
                // written back (see [`pushed_in`]).
                let kept: &[(u32, u32, bool)] = match self.len_loops.get(&(e as *const TExpr)) {
                    Some(kept) => kept,
                    None => &[],
                };
                let mut inner = *self;
                for (a, len, _) in kept {
                    let a = self.local(*a);
                    s.local_get(a).if_(BlockType::Empty);
                    s.local_get(a).i32_load(mem(ARR_LEN, 2)).local_set(*len);
                    s.end();
                    inner.lens[inner.lens_n] = (a, *len);
                    inner.lens_n += 1;
                }
                // The arrays this loop only reads and sets are made its own
                // here, once, and each `set` in it goes without the check
                // (see [`set_in`]).
                for (a, ty, _) in set_in(e) {
                    let a = self.local(a);
                    if inner.owned[..inner.owned_n].contains(&a) || inner.owned_n == OWNED_MAX {
                        continue;
                    }
                    let (elem, bytes) = self.array_info(ty);
                    s.local_get(a).if_(BlockType::Empty);
                    self.array_own(s, a, elem, false, bytes);
                    s.end();
                    inner.owned[inner.owned_n] = a;
                    inner.owned_n += 1;
                }
                let branch = self.why_branch(e, "while", crate::why::reads(cond), Types::BOOL);
                let rounds = |s: &mut InstructionSink<'_>, inner: &Ctx<'_>| {
                    s.block(BlockType::Empty).loop_(BlockType::Empty);
                    self.enter_loop();
                    inner.expr(s, cond);
                    self.why_value(s, branch, Types::BOOL);
                    s.i32_eqz().br_if(1);
                    inner.stmt(s, body);
                    s.br(0).end().end();
                    self.leave_loop();
                };
                // A counted loop whose reads are all in bounds runs without
                // their checks (see [`in_bounds_of`]); the other copy is
                // the loop as it is written.
                let plain = !self.every_span && self.why.is_none();
                let counted = plain
                    .then(|| in_bounds_of(e))
                    .flatten()
                    .filter(|c| inner.inside_n + c.reads.len() <= INSIDE_MAX);
                // A loop that pushes to an array at most once a round, and
                // runs at most `end - at` rounds, has room for them all when
                // the array is its own and has that much capacity left; the
                // copy for then pushes without checking (see [`reserved_in`]).
                let reserve = plain
                    .then(|| reserved_in(e, kept))
                    .flatten()
                    .filter(|_| inner.reserved == u32::MAX && counted.is_none());
                if let Some(r) = reserve.filter(|r| {
                    let ty = self
                        .params
                        .get(r.array as usize)
                        .copied()
                        .unwrap_or_else(|| self.locals[r.array as usize - self.params.len()]);
                    !self.rc.unwrap().pairs.contains(&self.array_info(ty).0)
                }) {
                    let (a, len, at) = (self.local(r.array), r.len, self.local(r.at));
                    let end = |s: &mut InstructionSink<'_>| {
                        match r.end {
                            End::Local(x) => s.local_get(self.local(x)),
                            End::Len(x) => s
                                .local_get(self.local(x))
                                .i32_load(mem(ARR_LEN, 2))
                                .i64_extend_i32_u(),
                            End::Int(n) => s.i64_const(n),
                        };
                    };
                    if r.every {
                        // A loop that pushes in every round and stops only
                        // at its condition pushes `end - at` times (one
                        // more for `<=`): room for them all is made once,
                        // where it begins, rather than as it fills, and the
                        // copy below without checks runs. The room asked for
                        // is the length it ends with; growing would have
                        // given at least that.
                        let rounds = self.rc_scratch + 4;
                        let rc = self.rc.expect("arrays are reference counted");
                        let ty = match self.params.get(r.array as usize) {
                            Some(t) => *t,
                            None => self.locals[r.array as usize - self.params.len()],
                        };
                        let (elem, bytes) = self.array_info(ty);
                        s.local_get(at).i64_const(0).i64_ge_s();
                        s.local_get(a).i32_const(0).i32_ne().i32_and();
                        s.if_(BlockType::Empty);
                        end(s);
                        s.local_get(at).i64_sub();
                        if r.through {
                            s.i64_const(1).i64_add();
                        }
                        s.local_tee(rounds).i64_const(0).i64_gt_s();
                        s.local_get(rounds)
                            .i64_const(RESERVE_AHEAD)
                            .i64_le_s()
                            .i32_and();
                        s.local_get(a)
                            .i32_load(mem(ARR_CAP, 2))
                            .local_get(len)
                            .i32_sub()
                            .i64_extend_i32_u()
                            .local_get(rounds)
                            .i64_lt_s()
                            .i32_and();
                        s.if_(BlockType::Empty);
                        s.local_get(a)
                            .local_get(len)
                            .local_get(rounds)
                            .i32_wrap_i64()
                            .i32_add()
                            .i32_const(self.elem_kind(elem))
                            .i32_const(shift(bytes))
                            .call(rc.array_own_index())
                            .local_set(a);
                        s.end();
                        s.end();
                    }
                    // `at >= 0`, so that `end - at` is what it says; the array
                    // is there; and then the checks a `push` makes, once.
                    s.local_get(at).i64_const(0).i64_ge_s();
                    s.local_get(a).i32_const(0).i32_ne().i32_and();
                    s.if_(BlockType::Result(ValType::I32));
                    s.local_get(a).i32_const(HEADER as i32).i32_sub();
                    if self.threaded {
                        s.i32_atomic_load(mem(HDR_RC, 2));
                    } else {
                        s.i32_load(mem(HDR_RC, 2));
                    }
                    s.i32_const(1).i32_eq();
                    // `cap - len >= end - at` (`>` for `<=`): `cap - len` is
                    // below 2^32, and `end - at` cannot overflow with `at >= 0`.
                    s.local_get(a)
                        .i32_load(mem(ARR_CAP, 2))
                        .local_get(len)
                        .i32_sub()
                        .i64_extend_i32_u();
                    end(s);
                    s.local_get(at).i64_sub();
                    if r.through {
                        s.i64_gt_s();
                    } else {
                        s.i64_ge_s();
                    }
                    s.i32_and();
                    s.else_().i32_const(0).end();
                    let mut fast = inner;
                    fast.reserved = a;
                    s.if_(BlockType::Empty);
                    self.labels.open(1);
                    rounds(s, &fast);
                    s.else_();
                    self.unsaid(|| rounds(s, &inner));
                    self.labels.close(1);
                    s.end();
                } else if let Some(c) = counted {
                    let (at, end) = (self.local(c.at), self.local(c.end));
                    s.local_get(at).i64_const(0).i64_ge_s();
                    let mut seen: Vec<(u32, Option<u32>)> = Vec::new();
                    for &(_, a, k) in &c.reads {
                        if seen.contains(&(a, k)) {
                            continue;
                        }
                        seen.push((a, k));
                        // `end <= len - k`, and `k >= 0`: a length is
                        // below 2^32, so the difference is what it says.
                        s.local_get(end);
                        s.local_get(self.local(a))
                            .i32_load(mem(ARR_LEN, 2))
                            .i64_extend_i32_u();
                        if let Some(k) = k {
                            s.local_get(self.local(k)).i64_sub();
                        }
                        s.i64_le_s().i32_and();
                        if let Some(k) = k {
                            s.local_get(self.local(k)).i64_const(0).i64_ge_s().i32_and();
                        }
                    }
                    let mut fast = inner;
                    for (read, _, _) in &c.reads {
                        fast.inside[fast.inside_n] = *read as *const TExpr;
                        fast.inside_n += 1;
                    }
                    s.if_(BlockType::Empty);
                    self.labels.open(1);
                    rounds(s, &fast);
                    s.else_();
                    self.unsaid(|| rounds(s, &inner));
                    self.labels.close(1);
                    s.end();
                } else {
                    rounds(s, &inner);
                }
                for (a, len, _) in kept.iter().filter(|k| k.2) {
                    let a = self.local(*a);
                    s.local_get(a).if_(BlockType::Empty);
                    s.local_get(a).local_get(*len).i32_store(mem(ARR_LEN, 2));
                    s.end();
                }
                self.why_mark(s, branch);
            }
            TExprKind::Match { .. } => self.match_expr(s, e, None, false),
            TExprKind::Hole(site) => self.fail(s, *site),
            TExprKind::Unreachable => {
                s.unreachable();
            }
            TExprKind::Spawn { callee, args, tmp } => {
                let tmp = self.local(*tmp);
                let Callee::Func(fi) = callee else {
                    unreachable!("spawn of a builtin")
                };
                let case = self.spawn_targets.iter().position(|t| t == fi).unwrap();
                let list = self.school.expect("spawn outside a school");
                s.local_get(list)
                    .call(self.helper(SCHOOL_PRUNE))
                    .local_set(list);
                let size = (TASK_ARGS + SLOT * args.len() as u32) as i32;
                s.i32_const(size).call(self.alloc_index).local_set(tmp);
                // The task's state, result and links start at zero, and the
                // memory may be a freed object's.
                s.local_get(tmp).i32_const(0).i32_const(size).memory_fill(0);
                if self.rc.is_some() {
                    // References: the spawn's value, the school's list, and the
                    // thread running the task, until it finishes.
                    s.local_get(tmp)
                        .i32_const(HEADER as i32)
                        .i32_sub()
                        .i32_const(3)
                        .i32_store(mem(HDR_RC, 2));
                }
                // The task that spawns it (0 in the main thread), which a
                // cancellation reaches it through. The new task holds a
                // reference to it, which its own drop gives back.
                s.local_get(tmp)
                    .global_get(self.me())
                    .i32_store(mem(TASK_PARENT, 2));
                if let Some(rc) = self.rc.filter(|r| r.task_drop_index().is_some()) {
                    s.global_get(self.me()).call(rc.dup_index()).drop();
                }
                if self.deadlines() {
                    s.local_get(tmp)
                        .global_get(self.deadline_global())
                        .i64_store(mem(TASK_DEADLINE, 3));
                }
                if let Some(g) = self.log_global {
                    s.local_get(tmp).global_get(g).i32_store(mem(TASK_LOG, 2));
                }
                s.local_get(tmp)
                    .i32_const(case as i32)
                    .i32_store(mem(TASK_CASE, 2));
                for (i, a) in args.iter().enumerate() {
                    s.local_get(tmp);
                    self.expr(s, a);
                    self.store(s, a.ty, TASK_ARGS + SLOT * i as u32);
                    self.why_arg(s, *callee, i, a);
                }
                self.why_chan(s, crate::why::Kind::Spawn, e.span, None, tmp);
                // The list's first task says when the school walks it next
                // (`ayu.school_prune`), and this one is the first now: one
                // spawn fewer to go. A list that was empty has no failed task.
                s.local_get(list);
                s.if_(BlockType::Empty);
                s.local_get(tmp)
                    .local_get(list)
                    .i32_load(mem(TASK_BUDGET, 2))
                    .local_get(list)
                    .i32_load(mem(TASK_BUDGET, 2))
                    .i32_const(0)
                    .i32_ne()
                    .i32_sub()
                    .i32_store(mem(TASK_BUDGET, 2));
                s.local_get(tmp)
                    .local_get(list)
                    .i32_load(mem(TASK_SEEN, 2))
                    .i32_store(mem(TASK_SEEN, 2));
                s.else_();
                s.local_get(tmp)
                    .i32_const(PRUNE_EVERY)
                    .i32_store(mem(TASK_BUDGET, 2));
                s.local_get(tmp)
                    .i32_const(0)
                    .i32_atomic_load(mem(FAILURES, 2))
                    .i32_store(mem(TASK_SEEN, 2));
                s.end();
                s.local_get(tmp)
                    .local_get(list)
                    .i32_store(mem(TASK_NEXT, 2));
                s.local_get(tmp).local_set(list);
                let spawn = self
                    .thread_spawn
                    .expect("spawn in a module without threads");
                self.waits().ask(s);
                // A negative thread id means the host could not start a thread.
                s.local_get(tmp).call(spawn).i32_const(0).i32_lt_s();
                s.if_(BlockType::Empty).unreachable().end();
                emit_yield(s, self.sched);
                s.local_get(tmp);
            }
            TExprKind::ChanNew {
                capacity,
                site,
                cap,
                tmp,
            } => {
                let (cap, tmp) = (self.local(*cap), self.local(*tmp));
                self.expr(s, capacity);
                s.local_tee(cap).i64_const(0).i64_lt_s();
                s.local_get(cap)
                    .i64_const(crate::typeck::MAX_CHAN_CAPACITY)
                    .i64_gt_s()
                    .i32_or();
                s.if_(BlockType::Empty);
                self.fail(s, *site);
                s.end();
                // An unbuffered channel has one slot.
                let slots = |s: &mut InstructionSink<'_>| {
                    s.local_get(cap).i64_eqz();
                    s.if_(BlockType::Result(ValType::I32));
                    s.i32_const(1);
                    s.else_();
                    s.local_get(cap).i32_wrap_i64();
                    s.end();
                };
                slots(s);
                s.i32_const(3)
                    .i32_shl()
                    .i32_const(CHAN_BUF as i32)
                    .i32_add()
                    .call(self.alloc_index)
                    .local_set(tmp);
                // The lock, the state and the counters start at zero, and
                // the memory may be a freed object's.
                s.local_get(tmp).i32_const(0);
                slots(s);
                s.i32_const(3)
                    .i32_shl()
                    .i32_const(CHAN_BUF as i32)
                    .i32_add()
                    .memory_fill(0);
                s.local_get(tmp);
                slots(s);
                s.i32_store(mem(CHAN_SLOTS, 2));
                s.local_get(tmp)
                    .local_get(cap)
                    .i64_eqz()
                    .i32_store(mem(CHAN_UNBUFFERED, 2)); // closed = 0
                s.local_get(tmp)
                    .i32_const(0)
                    .i32_store(mem(CHAN_CHANGES, 2));
                if let Some(r) = self.replay {
                    s.local_get(tmp).call(r.chan);
                }
                s.local_get(tmp);
            }
            TExprKind::Send {
                chan,
                value,
                tmps,
                site,
                cancel,
            } => {
                let [ch, val, n] = tmps.map(|t| self.local(t));
                let has_value = self.vt(value.ty).is_some();
                let drop_val = |s: &mut InstructionSink<'_>| {
                    if self.managed(value.ty) {
                        s.local_get(val);
                        self.drop_value(s, value.ty);
                    }
                };
                self.expr(s, chan);
                s.local_set(ch);
                self.expr(s, value);
                if has_value {
                    s.local_set(val);
                }
                emit_yield(s, self.sched);
                // The result; inside it, the block a cancelled send leaves.
                s.block(self.chan_block(e));
                s.block(BlockType::Empty);
                s.block(BlockType::Empty).loop_(BlockType::Empty);
                self.lock(s, ch);
                s.local_get(ch).i32_load8_u(mem(CHAN_CLOSED, 0));
                s.if_(BlockType::Empty);
                self.unlock(s, ch);
                self.fail(s, *site);
                s.end();
                // sent - received < slots: there is room
                s.local_get(ch)
                    .i64_atomic_load(mem(CHAN_TAIL, 3))
                    .local_get(ch)
                    .i64_atomic_load(mem(CHAN_HEAD, 3))
                    .i64_sub()
                    .local_get(ch)
                    .i64_load32_u(mem(CHAN_SLOTS, 2))
                    .i64_lt_u();
                s.if_(BlockType::Empty);
                self.slot(s, ch, CHAN_TAIL);
                if has_value {
                    s.local_get(val);
                }
                self.store(s, value.ty, CHAN_BUF);
                self.why_chan(s, crate::why::Kind::Send, e.span, Some(value), ch);
                self.bump_counter(s, ch, CHAN_TAIL, n);
                self.unlock(s, ch);
                self.notify(s, ch, CHAN_TAIL);
                self.wake_selects(s);
                s.br(2);
                s.end();
                // Full: sleep until something is received or the channel is
                // closed, unless the task is cancelled.
                s.local_get(ch)
                    .i64_atomic_load(mem(CHAN_STATE, 3))
                    .local_set(n);
                self.unlock(s, ch);
                self.cancel_check(s, CANCEL_CHECK, &|s| {
                    s.local_get(ch).i32_const(CHAN_STATE as i32).i32_add();
                });
                s.if_(BlockType::Empty);
                drop_val(s);
                s.br(3); // to the cancelled path
                s.end();
                self.wait_counter(s, ch, CHAN_HEAD, n);
                s.br(0);
                s.end().end();
                // Unbuffered: wait until this value (number n) has been received.
                s.local_get(ch).i32_load8_u(mem(CHAN_UNBUFFERED, 0));
                s.if_(BlockType::Empty);
                // Cancelled: take the value back if nobody has taken it, so
                // that `Err` means it was not sent. `depth` is the label of
                // the unbuffered `if`'s end, from the `if` this is in, and
                // `counted` says the sender is counted as a sleeper: either
                // way out, it no longer is.
                let handoffs = |s: &mut InstructionSink<'_>| {
                    s.local_get(ch).i32_const(CHAN_HANDOFFS as i32).i32_add();
                };
                let take_back = |s: &mut InstructionSink<'_>, depth: u32, counted: bool| {
                    self.lock(s, ch);
                    s.local_get(ch)
                        .i64_atomic_load(mem(CHAN_HEAD, 3))
                        .local_get(n)
                        .i64_lt_u();
                    s.if_(BlockType::Empty);
                    s.local_get(ch)
                        .local_get(n)
                        .i64_const(1)
                        .i64_sub()
                        .i64_atomic_store(mem(CHAN_TAIL, 3));
                    self.bump_changes(s, ch);
                    self.unlock(s, ch);
                    self.notify(s, ch, CHAN_TAIL);
                    drop_val(s);
                    if counted {
                        self.count_sleeper(s, &handoffs, -1);
                    }
                    s.br(depth + 2); // to the cancelled path
                    s.end();
                    self.unlock(s, ch);
                    if counted {
                        self.count_sleeper(s, &handoffs, -1);
                    }
                    s.br(depth); // received meanwhile: sent
                };
                // In a replay, the recording decides whether the wait is
                // cancelled, as it starts (`CANCEL_WAIT`).
                if let Some(r) = self.replay {
                    emit_wait_decided(s, self.me(), r.cancelled);
                    s.if_(BlockType::Empty);
                    take_back(s, 1, false);
                    s.end();
                }
                // Counted as a sleeper for as long as it waits; `head` is
                // what it saw, so a receive after that ends the wait.
                let head = self.scratch + SCRATCH_I32;
                self.count_sleeper(s, &handoffs, 1);
                s.block(BlockType::Empty).loop_(BlockType::Empty);
                s.local_get(ch)
                    .i64_atomic_load(mem(CHAN_HEAD, 3))
                    .local_tee(head)
                    .local_get(n)
                    .i64_ge_u()
                    .br_if(1);
                self.cancel_check(s, CANCEL_WAIT, &|s| {
                    s.local_get(ch).i32_const(CHAN_HEAD as i32).i32_add();
                });
                s.if_(BlockType::Empty);
                take_back(s, 3, true);
                s.end();
                s.local_get(ch).local_get(head);
                self.waits().timeout(s, true);
                emit_wait(s, self.sched, CHAN_HEAD, true, WaitFor::Handoff);
                s.drop().br(0);
                s.end().end();
                self.count_sleeper(s, &handoffs, -1);
                s.end();
                self.chan_ok(s, e, None, cancel);
                s.br(1);
                s.end();
                self.chan_err(s, e, cancel);
                s.end();
                s.local_get(ch);
                self.drop_value(s, chan.ty);
            }
            TExprKind::Recv {
                chan,
                tmps,
                site,
                cancel,
            } => {
                let [ch, val, n] = tmps.map(|t| self.local(t));
                let TyKind::Adt(_, xs) = self.types.kind(e.ty) else {
                    unreachable!("recv gives a Result")
                };
                let ty = xs[0];
                let has_value = self.vt(ty).is_some();
                self.expr(s, chan);
                s.local_set(ch);
                emit_yield(s, self.sched);
                // The result; inside it, the block a cancelled receive leaves.
                s.block(self.chan_block(e));
                s.block(BlockType::Empty);
                self.receive(
                    s,
                    ch,
                    n,
                    ty,
                    &|s| {
                        if has_value {
                            s.local_set(val);
                        }
                        self.why_chan(s, crate::why::Kind::Recv, e.span, None, ch);
                    },
                    &|s| self.fail(s, *site),
                    &|s| {
                        s.br(3);
                    },
                );
                self.chan_ok(s, e, Some(tmps[1]), cancel);
                s.br(1);
                s.end();
                self.chan_err(s, e, cancel);
                s.end();
                s.local_get(ch);
                self.drop_value(s, chan.ty);
            }
            TExprKind::Select {
                arms,
                default,
                cancelled,
                tmps,
            } => {
                let [chosen, seen] = tmps.map(|t| self.local(t));
                for a in arms {
                    self.expr(s, &a.chan);
                    s.local_set(self.local(a.tmps[0]));
                }
                emit_yield(s, self.sched);
                // Try the arms in order; with none ready, run `else` or sleep
                // until the next send anywhere and try again. Which arm it
                // is goes in `seen` on the way out, and `chosen` says until
                // then whether this `select` is counted as a sleeper
                // (`COUNTED`): it counts itself after the first round, and
                // goes round once more before it sleeps, as a send bumps the
                // count only for a `select` it finds counted (see
                // [`Ctx::wake_selects`]).
                const UNCOUNTED: i32 = -2;
                const COUNTED: i32 = -3;
                s.i32_const(UNCOUNTED).local_set(chosen);
                s.block(BlockType::Empty).loop_(BlockType::Empty);
                s.i32_const(0)
                    .i32_atomic_load(mem(SEND_COUNT, 2))
                    .local_set(seen);
                for (i, a) in arms.iter().enumerate() {
                    let [ch, _, n] = a.tmps.map(|t| self.local(t));
                    let TyKind::Adt(_, xs) = self.types.kind(a.chan.ty) else {
                        unreachable!("select on a non-channel")
                    };
                    let ty = xs[0];
                    self.lock(s, ch);
                    if a.closed {
                        s.local_get(ch)
                            .i64_atomic_load(mem(CHAN_TAIL, 3))
                            .local_get(ch)
                            .i64_atomic_load(mem(CHAN_HEAD, 3))
                            .i64_eq()
                            .local_get(ch)
                            .i32_load8_u(mem(CHAN_CLOSED, 0))
                            .i32_and();
                        s.if_(BlockType::Empty);
                        self.unlock(s, ch);
                        s.i32_const(i as i32).local_set(seen);
                        s.br(2);
                        s.end();
                        self.unlock(s, ch);
                        continue;
                    }
                    s.local_get(ch)
                        .i64_atomic_load(mem(CHAN_TAIL, 3))
                        .local_get(ch)
                        .i64_atomic_load(mem(CHAN_HEAD, 3))
                        .i64_ne();
                    s.if_(BlockType::Empty);
                    self.slot(s, ch, CHAN_HEAD);
                    self.load(s, ty, CHAN_BUF);
                    if self.vt(ty).is_some() {
                        self.release_local(s, a.tmps[1]);
                        s.local_set(self.local(a.tmps[1]));
                    }
                    self.why_chan(s, crate::why::Kind::Recv, a.chan.span, None, ch);
                    self.why_bind_local(s, a.tmps[1], Vec::new(), a.chan.span);
                    self.bump_counter(s, ch, CHAN_HEAD, n);
                    self.unlock(s, ch);
                    self.notify(s, ch, CHAN_HEAD);
                    s.i32_const(i as i32).local_set(seen);
                    s.br(2); // out of the `if`, the loop and its block
                    s.end();
                    self.unlock(s, ch);
                }
                // With no arm ready: a `cancelled()` arm in a cancelled task
                // (`cancel` wakes the select, as it waits at the send count).
                if cancelled.is_some() {
                    self.cancel_check(s, CANCEL_CHECK, &|s| {
                        s.i32_const(SEND_COUNT as i32);
                    });
                    s.if_(BlockType::Empty);
                    s.i32_const(arms.len() as i32).local_set(seen).br(2);
                    s.end();
                }
                if default.is_some() {
                    s.i32_const(-1).local_set(seen).br(1);
                }
                let selects = |s: &mut InstructionSink<'_>| {
                    s.i32_const(SELECT_SLEEPERS as i32);
                };
                // Under the deterministic scheduler nothing is counted, and
                // every send bumps the count and wakes.
                if self.sched.is_none() {
                    s.local_get(chosen).i32_const(UNCOUNTED).i32_eq();
                    s.if_(BlockType::Empty);
                    self.count_sleeper(s, &selects, 1);
                    s.i32_const(COUNTED).local_set(chosen);
                    s.br(1);
                    s.end();
                }
                s.i32_const(0).local_get(seen);
                self.waits().timeout(s, true);
                emit_wait(s, self.sched, SEND_COUNT, false, WaitFor::Select);
                s.drop();
                s.br(0);
                s.end().end();
                if self.sched.is_none() {
                    s.local_get(chosen).i32_const(COUNTED).i32_eq();
                    s.if_(BlockType::Empty);
                    self.count_sleeper(s, &selects, -1);
                    s.end();
                }
                s.local_get(seen).local_set(chosen);
                for a in arms {
                    s.local_get(self.local(a.tmps[0]));
                    self.drop_value(s, a.chan.ty);
                }
                // Run the chosen arm's body.
                let bt = block_type(self.types, e.ty);
                let mut bodies: Vec<&TExpr> = arms.iter().map(|a| &a.body).collect();
                bodies.extend(cancelled.as_deref());
                if let Some(d) = default {
                    bodies.push(d);
                }
                let last = bodies.len() - 1;
                for (i, body) in bodies.iter().enumerate() {
                    if i < last {
                        s.local_get(chosen).i32_const(i as i32).i32_eq();
                        s.if_(bt);
                        self.labels.open(1);
                    }
                    self.branch(s, body, e.ty);
                    if i < last {
                        s.else_();
                    }
                }
                for _ in 0..last {
                    s.end();
                }
                self.labels.close(last as u32);
            }
            TExprKind::ForChan {
                chan,
                var,
                tmps,
                body,
            } => {
                let [ch, n] = tmps.map(|t| self.local(t));
                self.expr(s, chan);
                s.local_set(ch);
                s.block(BlockType::Empty).loop_(BlockType::Empty);
                emit_yield(s, self.sched);
                // Closed and empty: out of the `if`, the receive loop and its
                // block, then this loop and its block.
                self.receive(
                    s,
                    ch,
                    n,
                    self.local_ty(*var),
                    &|s| {
                        if self.vt(self.local_ty(*var)).is_some() {
                            self.release_local(s, *var);
                            s.local_set(self.local(*var));
                        }
                        self.why_chan(s, crate::why::Kind::Recv, e.span, None, ch);
                        self.why_bind_local(s, *var, Vec::new(), e.span);
                    },
                    &|s| {
                        s.br(4);
                    },
                    // A cancelled task stops waiting, and the loop ends.
                    &|s| {
                        s.br(4);
                    },
                );
                self.enter_loop();
                self.stmt(s, body);
                self.leave_loop();
                s.br(0);
                s.end().end();
                s.local_get(ch);
                self.drop_value(s, chan.ty);
            }
            TExprKind::Close { chan, site, tmp } => {
                let ch = self.local(*tmp);
                self.expr(s, chan);
                s.local_set(ch);
                emit_yield(s, self.sched);
                self.lock(s, ch);
                s.local_get(ch).i32_load8_u(mem(CHAN_CLOSED, 0));
                s.if_(BlockType::Empty);
                self.unlock(s, ch);
                self.fail(s, *site);
                s.end();
                s.local_get(ch).i32_const(1).i32_store8(mem(CHAN_CLOSED, 0));
                self.bump_changes(s, ch);
                self.unlock(s, ch);
                // Wake receivers, senders waiting for room, and selects.
                self.notify(s, ch, CHAN_TAIL);
                self.wake_selects(s);
                s.local_get(ch);
                self.drop_value(s, chan.ty);
            }
            TExprKind::Join { task, tmp, cancel } => {
                let tmp = self.local(*tmp);
                self.expr(s, task);
                emit_yield(s, self.sched);
                if let Some(cancel) = cancel {
                    let TyKind::Adt(_, xs) = self.types.kind(e.ty) else {
                        unreachable!("join gives a Result")
                    };
                    let ty = xs[0];
                    s.local_tee(tmp).call(self.helper(TASK_JOIN));
                    s.if_(BlockType::Result(ValType::I32));
                    s.local_get(tmp);
                    self.drop_value(s, task.ty);
                    self.expr(s, &cancel.err);
                    s.else_();
                    s.local_get(tmp);
                    self.load(s, ty, TASK_RESULT);
                    // The task keeps its result, so `join` may be called again.
                    self.dup(s, ty);
                    s.local_get(tmp);
                    self.drop_value(s, task.ty);
                    if self.is_task(ty) {
                        self.adopt(s);
                    }
                    if self.vt(ty).is_some() {
                        s.local_set(self.local(cancel.value));
                    }
                    self.wrap_ok(s, e.ty, Some(cancel.value), cancel);
                    s.end();
                } else {
                    s.local_tee(tmp).call(self.helper(TASK_WAIT));
                    s.local_get(tmp);
                    self.load(s, e.ty, TASK_RESULT);
                    // The task keeps its result, so `join` may be called again.
                    self.dup(s, e.ty);
                    s.local_get(tmp);
                    self.drop_value(s, task.ty);
                    if self.is_task(e.ty) {
                        self.adopt(s);
                    }
                }
            }
            TExprKind::Cancel { task, tmp } => {
                let tmp = self.local(*tmp);
                self.expr(s, task);
                s.local_tee(tmp).call(self.helper(CANCEL));
                s.local_get(tmp);
                self.drop_value(s, task.ty);
            }
            TExprKind::DebugOutput => {
                s.global_get(self.debug.expect("the module has the debug switch"));
            }
            // Marks the site reached, then compares it with the mutant the
            // host runs.
            TExprKind::Mutant(k) => {
                let (active, reached) = self.mutants.expect("the module has mutation sites");
                let bits = reached + k / 64;
                s.global_get(bits)
                    .i64_const(1i64 << (k % 64))
                    .i64_or()
                    .global_set(bits);
                s.global_get(active).i64_const(i64::from(*k)).i64_eq();
            }
            TExprKind::HashSeed => {
                s.global_get(self.hash_seed.expect("the module has the hash seed"));
            }
            TExprKind::LogLevel => {
                s.global_get(self.log_global.expect("the module has the log level"))
                    .i64_extend_i32_s();
            }
            TExprKind::TzData => {
                s.i32_const(self.strings.zones.expect("the module carries its zones") as i32);
            }
            TExprKind::Cancelled(idle) => {
                if self.threaded {
                    // A loop that only checks `cancelled()` must let the
                    // deterministic scheduler run the task that cancels it,
                    // or, if no other can run, let its deadline come.
                    match self.sched {
                        Some(sc) if *idle => {
                            s.call(sc.idle);
                        }
                        _ => emit_yield(s, self.sched),
                    }
                    s.call(self.helper(CANCELLED));
                    if let Some(r) = self.replay {
                        s.i32_const(CANCEL_CHECK).call(r.cancelled);
                    }
                } else {
                    s.i32_const(0);
                }
            }
            TExprKind::School {
                body,
                list,
                deadline,
            } => {
                let list = self.local(*list);
                // With a deadline, the tasks spawned in the block (and those
                // they spawn) take the earlier of it and the one the thread
                // had, until the block ends.
                let saved = deadline.as_ref().map(|d| {
                    let [saved, at] = d.tmps.map(|t| self.local(t));
                    let g = self.deadline_global();
                    s.global_get(g).local_set(saved);
                    self.expr(s, &d.at);
                    s.local_set(at);
                    s.local_get(saved).local_get(at);
                    s.local_get(saved).i64_eqz().i32_eqz();
                    s.local_get(saved).local_get(at).i64_lt_s().i32_and();
                    s.select().global_set(g);
                    saved
                });
                s.i32_const(0).local_set(list);
                let inner = Ctx {
                    school: Some(list),
                    ..*self
                };
                inner.expr(s, body);
                self.end_school(s, list, body.ty);
                if let Some(saved) = saved {
                    s.local_get(saved).global_set(self.deadline_global());
                }
                if self.is_task(body.ty) {
                    self.adopt(s);
                }
            }
            TExprKind::Assert { site, cond, values } => {
                self.expr(s, cond);
                s.i32_eqz();
                s.if_(BlockType::Empty);
                self.labels.open(1);
                for (v, global) in values.iter().zip(FAIL_VALUES) {
                    self.expr(s, v);
                    match self.vt(v.ty) {
                        Some(ValType::I32) => {
                            s.i64_extend_i32_u();
                        }
                        Some(ValType::F64) => {
                            s.i64_reinterpret_f64();
                        }
                        Some(ValType::F32) => {
                            s.f64_promote_f32().i64_reinterpret_f64();
                        }
                        _ => {}
                    }
                    s.global_set(global);
                }
                self.fail(s, *site);
                self.labels.close(1);
                s.end();
            }
            TExprKind::Break | TExprKind::Continue => {
                // Reuse memory taken for a value not built on the way out: an
                // arm still running without it allocates instead.
                if let Some(rc) = self.rc {
                    for &token in self.reuse_locals {
                        let token = self.local(token);
                        s.local_get(token);
                        s.if_(BlockType::Empty);
                        s.local_get(token).call(rc.free_index());
                        s.i32_const(0).local_set(token);
                        s.end();
                    }
                }
                let (block, loop_) = *self.labels.loops.borrow().last().expect("a loop");
                let target = if matches!(e.kind, TExprKind::Break) {
                    block
                } else {
                    loop_
                };
                s.br(self.labels.to(target));
            }
            TExprKind::Return(Some(v)) if self.ret_unboxed || self.cons.is_some() => {
                self.tail(s, v)
            }
            // In a body of numbers expanded in place: to the end of the
            // block that holds it, with the value.
            TExprKind::Return(Some(v)) if self.inline_ret.is_some() => {
                self.expr(s, v);
                s.br(self.labels.to(self.inline_ret.unwrap()));
            }
            TExprKind::Return(v) => {
                if let Some(v) = v {
                    self.expr(s, v);
                }
                match v {
                    Some(v) => self.why_return(s, v, v.ty),
                    None => self.why_return(s, e, Types::UNIT),
                }
                if self.school.is_some() {
                    let ty = v.as_ref().map_or(Types::UNIT, |v| v.ty);
                    self.end_school(s, self.scratch, ty);
                }
                self.drop_owners(s);
                self.log_leave(s);
                self.trace_point(s, false);
                if self.why.is_some_and(|w| w.exit) {
                    self.why_exit(s);
                }
                s.return_();
            }
        }
        if e.ty == Types::NEVER {
            // Makes the operand stack polymorphic after diverging code.
            s.unreachable();
        }
    }

    // ------------------------------------------------- `ayu why` hooks

    /// A site of the function being instrumented, with the fields every
    /// kind has.
    fn why_base(
        &self,
        kind: crate::why::Kind,
        span: crate::error::Span,
        name: String,
        reads: Vec<u32>,
    ) -> crate::why::Site {
        let func = self
            .why
            .map_or(String::new(), |w| self.funcs[w.func].name.clone());
        crate::why::Site {
            kind,
            func,
            file: span.file,
            line: span.line,
            col: span.col,
            name,
            reads,
            shape: 0,
            a: 0,
            b: 0,
            text: String::new(),
        }
    }

    /// The source name of local `i`, or "" for a compiler temporary.
    fn why_local_name(&self, i: u32) -> String {
        let Some(w) = self.why else {
            return String::new();
        };
        match self.funcs[w.func].local_names.get(i as usize) {
            Some((Some(n), _, _)) if !n.starts_with('?') => n.clone(),
            _ => String::new(),
        }
    }

    /// Where local `i` is declared, or `at` if it is not known.
    fn why_local_span(&self, i: u32, at: crate::error::Span) -> crate::error::Span {
        self.why
            .and_then(|w| self.funcs[w.func].local_names.get(i as usize))
            .map_or(at, |(_, span, _)| *span)
    }

    /// `ayu:why.val(site, v)` with the value of type `ty` on the stack,
    /// which stays there.
    fn why_value(&self, s: &mut InstructionSink<'_>, site: u32, ty: Ty) {
        let Some(w) = self.why else { return };
        let (x32, x64, xf) = (w.scratch, w.scratch + 1, w.scratch + 2);
        match self.vt(ty) {
            Some(ValType::I64) => {
                s.local_tee(x64).i32_const(site as i32).local_get(x64);
            }
            Some(ValType::F64) => {
                s.local_tee(xf)
                    .i32_const(site as i32)
                    .local_get(xf)
                    .i64_reinterpret_f64();
            }
            // A `Float32` is reported as the `Float` that is the same number.
            Some(ValType::F32) => {
                s.f64_promote_f32()
                    .local_tee(xf)
                    .f32_demote_f64()
                    .i32_const(site as i32)
                    .local_get(xf)
                    .i64_reinterpret_f64();
            }
            Some(_) => {
                s.local_tee(x32)
                    .i32_const(site as i32)
                    .local_get(x32)
                    .i64_extend_i32_u();
            }
            None => {
                s.i32_const(site as i32).i64_const(0);
            }
        }
        s.call(w.imports.val);
    }

    /// `ayu:why.mark(site)`.
    fn why_mark(&self, s: &mut InstructionSink<'_>, site: u32) {
        if let Some(w) = self.why
            && site != 0
        {
            s.i32_const(site as i32).call(w.imports.mark);
        }
    }

    /// At a function's start: `enter`, then each parameter.
    fn why_enter(&self, s: &mut InstructionSink<'_>, f: &TFunc) {
        let Some(w) = self.why else { return };
        let name = if f.closure { "closure" } else { "" };
        let site = w.sites.site(crate::why::Site {
            a: w.func as u32,
            b: f.params.len() as u32,
            ..self.why_base(crate::why::Kind::Fn, f.span, name.into(), Vec::new())
        });
        s.i32_const(site as i32).call(w.imports.enter);
        for (p, ty) in f.params.iter().enumerate() {
            if self.vt(*ty).is_none() {
                continue;
            }
            let p = p as u32;
            let name = self.why_local_name(p);
            let span = self.why_local_span(p, f.span);
            let site = w.sites.site(crate::why::Site {
                shape: w.sites.shape(*ty),
                a: p,
                b: p,
                ..self.why_base(crate::why::Kind::Param, span, name, Vec::new())
            });
            s.local_get(self.local(p));
            self.why_value(s, site, *ty);
            s.drop();
        }
    }

    /// The value `body` returns, of type `ty`, on the stack.
    fn why_return(&self, s: &mut InstructionSink<'_>, body: &TExpr, ty: Ty) {
        let Some(w) = self.why else { return };
        let span = match &body.kind {
            TExprKind::Block(_, Some(tail)) => tail.span,
            _ => body.span,
        };
        let site = w.sites.site(crate::why::Site {
            shape: w.sites.shape(ty),
            ..self.why_base(
                crate::why::Kind::Ret,
                span,
                String::new(),
                crate::why::reads(body),
            )
        });
        self.why_value(s, site, ty);
    }

    /// At a function's end: `exit`.
    fn why_exit(&self, s: &mut InstructionSink<'_>) {
        if let Some(w) = self.why {
            s.call(w.imports.exit);
        }
    }

    /// A branch's site: `if`, `while` or `match`, on a condition that reads
    /// `reads`.
    /// `whole` is the branch expression: if it has a value, that value
    /// depends on the condition.
    fn why_branch(&self, whole: &TExpr, keyword: &str, reads: Vec<u32>, ty: Ty) -> u32 {
        let Some(w) = self.why else { return 0 };
        w.sites.site(crate::why::Site {
            shape: w.sites.shape(ty),
            b: u32::from(self.vt(whole.ty).is_some()),
            ..self.why_base(crate::why::Kind::Branch, whole.span, keyword.into(), reads)
        })
    }

    /// After argument `k` of a call of `callee`, if it is instrumented.
    fn why_arg(&self, s: &mut InstructionSink<'_>, callee: Callee, k: usize, arg: &TExpr) {
        let (Some(w), Callee::Func(g)) = (self.why, callee) else {
            return;
        };
        if !why_instrumented(&self.funcs[g]) {
            return;
        }
        let site = w.sites.site(crate::why::Site {
            a: g as u32,
            b: k as u32,
            ..self.why_base(
                crate::why::Kind::Arg,
                arg.span,
                String::new(),
                crate::why::reads(arg),
            )
        });
        s.i32_const(site as i32).call(w.imports.mark);
    }

    /// What `print` prints, on the stack: its argument `arg`.
    fn why_out(&self, s: &mut InstructionSink<'_>, arg: &TExpr, at: crate::error::Span) {
        let Some(w) = self.why else { return };
        let site = w.sites.site(crate::why::Site {
            shape: w.sites.shape(arg.ty),
            ..self.why_base(
                crate::why::Kind::Out,
                at,
                String::new(),
                crate::why::reads(arg),
            )
        });
        self.why_value(s, site, arg.ty);
    }

    /// A send or a receive on the channel in local `ch` (a Wasm local),
    /// while its lock is held. A send's value is `value`.
    fn why_chan(
        &self,
        s: &mut InstructionSink<'_>,
        kind: crate::why::Kind,
        at: crate::error::Span,
        value: Option<&TExpr>,
        ch: u32,
    ) {
        let Some(w) = self.why else { return };
        let reads = value.map(crate::why::reads).unwrap_or_default();
        let site = w.sites.site(self.why_base(kind, at, String::new(), reads));
        s.i32_const(site as i32).local_get(ch).call(w.imports.chan);
    }

    /// The binding of local `l` (a variable of the type checker), from
    /// what the locals `reads` hold, after its value was stored.
    fn why_bind_local(
        &self,
        s: &mut InstructionSink<'_>,
        l: u32,
        reads: Vec<u32>,
        at: crate::error::Span,
    ) {
        let Some(w) = self.why else { return };
        let ty = self.local_ty(l);
        if self.vt(ty).is_none() {
            return;
        }
        let name = self.why_local_name(l);
        let span = if name.is_empty() {
            at
        } else {
            self.why_local_span(l, at)
        };
        let site = w.sites.site(crate::why::Site {
            shape: w.sites.shape(ty),
            a: l,
            ..self.why_base(crate::why::Kind::Bind, span, name, reads)
        });
        s.local_get(self.local(l));
        self.why_value(s, site, ty);
        s.drop();
    }

    /// Whether the array `e` is a variable that a loop around this made its
    /// own.
    fn owned_here(&self, e: &TExpr) -> bool {
        let (TExprKind::Local(a) | TExprKind::Move(a)) = e.kind else {
            return false;
        };
        self.owned[..self.owned_n].contains(&self.local(a))
    }

    /// The local that holds the length of the array `e` is, when `e` is a
    /// variable whose length a loop around this keeps in one.
    fn kept_len(&self, e: &TExpr) -> Option<u32> {
        let (TExprKind::Local(a) | TExprKind::Move(a)) = e.kind else {
            return None;
        };
        let a = self.local(a);
        self.lens[..self.lens_n]
            .iter()
            .find(|(array, _)| *array == a)
            .map(|(_, len)| *len)
    }

    /// After the `block` and `loop` of a loop: `break` and `continue` in its
    /// body branch to them.
    fn enter_loop(&self) {
        let d = self.labels.depth.get();
        self.labels.loops.borrow_mut().push((d + 1, d + 2));
        self.labels.open(2);
    }

    fn leave_loop(&self) {
        self.labels.loops.borrow_mut().pop();
        self.labels.close(2);
    }

    /// Emits a branch body whose result must have the Wasm shape of `ty`.
    fn branch(&self, s: &mut InstructionSink<'_>, body: &TExpr, ty: Ty) {
        if self.vt(ty).is_none() {
            self.stmt(s, body);
        } else {
            self.expr(s, body);
        }
    }

    /// A call of a function, with what it returns as it returns it: for one
    /// that returns without the cell, the tag and the fields.
    /// Adds each part of `e`, a string made with `+`, to the string on
    /// the stack, in order.
    fn append_parts(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            TExprKind::Binary(BinOp::Add, l, r) if l.ty == Types::STRING => {
                self.append_parts(s, l);
                self.append_parts(s, r);
            }
            _ => self.append(s, e),
        }
    }

    /// The parts of `e`, a string made with `+` (an interpolation is one) of
    /// three parts or more, if the length of each can be read before it is
    /// added: a literal, a variable or a field of one, or such an `Int`
    /// written out. They are then added to one string made with room for
    /// them all (see [`Ctx::room_for`]), each where it goes, where each `+`
    /// would make a string of its own: `"${a} ${b} ${id}"` makes one, not
    /// four. Reading a variable twice changes nothing, so the parts are
    /// still evaluated once each, in order.
    fn sized_parts<'e>(&self, e: &'e TExpr) -> Option<Vec<&'e TExpr>> {
        if self.rc.is_none() || self.why.is_some() {
            return None;
        }
        fn flatten<'e>(e: &'e TExpr, out: &mut Vec<&'e TExpr>) {
            match &e.kind {
                TExprKind::Binary(BinOp::Add, l, r) if l.ty == Types::STRING => {
                    flatten(l, out);
                    flatten(r, out);
                }
                _ => out.push(e),
            }
        }
        let mut parts = Vec::new();
        flatten(e, &mut parts);
        let sized = |p: &TExpr| match &p.kind {
            TExprKind::Str(_) => true,
            TExprKind::ToStr(x) if x.ty == Types::INT => {
                matches!(x.kind, TExprKind::Int(_)) || peekable(x)
            }
            _ => p.ty == Types::STRING && peekable(p),
        };
        (parts.len() >= 3 && parts.iter().all(|p| sized(p))).then_some(parts)
    }

    /// An empty string with room for `parts` (see [`Ctx::sized_parts`]): the
    /// sum of their lengths, read where they are, and seven bytes more where
    /// a short literal is added with a store of eight.
    fn room_for(&self, s: &mut InstructionSink<'_>, parts: &[&TExpr]) {
        let literal: usize = parts
            .iter()
            .map(|p| match &p.kind {
                TExprKind::Str(t) => t.len(),
                TExprKind::ToStr(x) => match x.kind {
                    TExprKind::Int(n) => n.to_string().len(),
                    _ => 0,
                },
                _ => 0,
            })
            .sum();
        let short = parts
            .iter()
            .any(|p| matches!(&p.kind, TExprKind::Str(t) if (1..=8).contains(&t.len())));
        s.i32_const((literal + if short { 7 } else { 0 }) as i32);
        for p in parts {
            match &p.kind {
                TExprKind::Str(_) => {}
                TExprKind::ToStr(x) => {
                    if !matches!(x.kind, TExprKind::Int(_)) {
                        self.peek(s, x);
                        s.call(self.str_base + INT_LEN).i32_add();
                    }
                }
                _ => {
                    self.peek(s, p);
                    s.i32_load(mem(STR_LEN, 2)).i32_add();
                }
            }
        }
        s.call(self.str_base + STR_ROOM);
    }

    /// Pushes the value of `e`, a variable or a field of one (see
    /// [`peekable`]), without taking a reference to it or moving it.
    fn peek(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            TExprKind::Local(w) | TExprKind::Move(w) => {
                s.local_get(self.local(*w));
            }
            TExprKind::Load { obj, offset, .. } => {
                self.peek(s, obj);
                self.load(s, e.ty, self.load_place(obj, *offset));
            }
            _ => unreachable!("peekable"),
        }
    }

    /// Adds `e` to the string on the stack. An `Int` written out goes
    /// straight after it (see [`str_append_int_function`]).
    fn append(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            // A literal of up to eight bytes: written in one store where the
            // string has room (see [`str_append_short_function`]).
            TExprKind::Str(text) if (1..=8).contains(&text.len()) && self.why.is_none() => {
                let mut word = [0u8; 8];
                word[..text.len()].copy_from_slice(text.as_bytes());
                self.expr(s, e);
                s.i64_const(i64::from_le_bytes(word))
                    .i32_const(text.len() as i32)
                    .call(self.str_base + STR_APPEND_SHORT);
            }
            TExprKind::ToStr(x) if x.ty == Types::INT && self.why.is_none() => {
                self.expr(s, x);
                s.call(self.str_base + STR_APPEND_INT);
            }
            _ => {
                self.expr(s, e);
                s.call(self.str_base + STR_CONCAT);
            }
        }
    }

    /// A constructor's or a struct's value in a cell of its own. With
    /// `open`, its last field is left empty (see [`tail_cons`]).
    fn cell(&self, s: &mut InstructionSink<'_>, e: &TExpr, open: bool) {
        let TExprKind::Alloc { tmp, tag, fields } = &e.kind else {
            unreachable!("a constructor")
        };
        let header = if tag.is_some() { ENUM_HEADER } else { 0 };
        let parts = || fields.iter().map(|x| x.ty);
        let size = crate::layout::size(self.types, e.ty, header, parts());
        let at = |i| crate::layout::place(self.types, e.ty, header, parts(), i);
        let t = self.local(*tmp);
        // Inline the page path only for directly recursive cells. Lists
        // and trees build many at one site, amortizing the extra code.
        let recursive = fields.iter().any(|f| f.ty == e.ty);
        let shell = self.shells.get(&(e as *const TExpr)).copied();
        // Of a struct built of the fields of the variable whose memory it
        // takes: the fields, worked out before the memory is taken. One
        // that keeps the value it has there (`text: s.text`) is read after:
        // where the memory is taken it is left alone, and needs no
        // reference. So `p.x = 1` writes `x` and nothing else.
        let mut inner = *self;
        let mut stays = vec![false; fields.len()];
        let early = match shell {
            Some((x, Some(first))) if !open && self.inline_base.is_none() => {
                inner.kept = Some(x);
                inner.stays = 0;
                let left = fields.len() <= 64 && {
                    // (Those read as they are leave `x` alone too.)
                    fields.iter().all(|f| self.leaves(f, x))
                };
                for (i, f) in fields.iter().enumerate() {
                    stays[i] = left
                        && matches!(&f.kind, TExprKind::Load { obj, offset, .. }
                            if *offset == i as u32 * SLOT
                                && matches!(obj.kind, TExprKind::Local(y) | TExprKind::Move(y) if y == x));
                    inner.stays |= u64::from(stays[i] && self.managed(f.ty)) << i.min(63);
                }
                for (i, f) in fields.iter().enumerate() {
                    if !stays[i] {
                        inner.expr(s, f);
                        s.local_set(first + i as u32);
                    }
                }
                Some(first)
            }
            _ => None,
        };
        // The fields that stay, where the memory is not taken: read as any.
        let read_rest = |s: &mut InstructionSink<'_>| {
            for (i, f) in fields.iter().enumerate() {
                if let Some(first) = early
                    && stays[i]
                {
                    inner.expr(s, f);
                    s.local_set(first + i as u32);
                }
            }
        };
        // The memory of a uniquely owned scrutinee, if there is one.
        let scrutinee_or_new = |s: &mut InstructionSink<'_>| match self.reuse {
            Some((token, n)) if size == n => {
                let token = self.local(token);
                s.local_get(token).i32_eqz();
                s.if_(BlockType::Result(ValType::I32));
                self.alloc_cell(s, size, t, recursive);
                s.else_();
                s.local_get(token).i32_const(0).local_set(token);
                s.end();
            }
            _ => self.alloc_cell(s, size, t, recursive),
        };
        match shell {
            Some((x, _)) if self.inline_base.is_none() => {
                // The memory of a variable of this type that nothing
                // reads again, if nothing else holds it: what is left
                // in its fields is let go (`take` has emptied those
                // read out of it), and the new value is written over
                // them (see [`shells_in`]).
                let rc = self.rc.expect("reference counting");
                let x = self.local(x);
                s.local_get(x).if_(BlockType::Result(ValType::I32));
                s.local_get(x).i32_const(HEADER as i32).i32_sub();
                if rc.atomic {
                    s.i32_atomic_load(mem(HDR_RC, 2));
                } else {
                    s.i32_load(mem(HDR_RC, 2));
                }
                s.i32_const(1).i32_eq();
                s.else_().i32_const(0).end();
                s.if_(BlockType::Result(ValType::I32));
                for (i, f) in fields.iter().enumerate() {
                    if !self.managed(f.ty) || stays[i] {
                        continue;
                    }
                    s.local_get(x);
                    self.load(s, f.ty, at(i));
                    if self.vt(f.ty) == Some(ValType::I32) {
                        // Most are empty, read out by `take`: no call.
                        s.local_tee(t).if_(BlockType::Empty);
                        s.local_get(t);
                        self.drop_value(s, f.ty);
                        s.end();
                    } else {
                        self.drop_value(s, f.ty);
                    }
                }
                s.local_get(x).i32_const(0).local_set(x);
                s.else_();
                read_rest(s);
                if self.counted {
                    s.local_get(x).if_(BlockType::Empty);
                    missed_shared(s, x);
                    s.else_();
                    missed(s, Missed::Empty);
                    s.end();
                }
                scrutinee_or_new(s);
                // New memory has none of the fields that stay.
                if let Some(first) = early
                    && stays.contains(&true)
                {
                    s.local_set(t);
                    for (i, f) in fields.iter().enumerate().filter(|(i, _)| stays[*i]) {
                        s.local_get(t).local_get(first + i as u32);
                        self.store(s, f.ty, at(i));
                    }
                    s.local_get(t);
                }
                s.end();
            }
            _ => scrutinee_or_new(s),
        }
        s.local_set(self.local(*tmp));
        if let Some(tag) = tag {
            s.local_get(self.local(*tmp))
                .i32_const(*tag)
                .i32_store(mem(0, 2));
        }
        for (i, f) in fields.iter().enumerate() {
            if stays[i] {
                continue;
            }
            s.local_get(self.local(*tmp));
            if let Some(first) = early {
                s.local_get(first + i as u32);
            } else if open && i + 1 == fields.len() {
                self.empty(s, f.ty);
            } else {
                self.expr(s, f);
            }
            self.store(s, f.ty, at(i));
        }
        if let Some(rc) = self.rc
            && is_secret(self.types, self.adts, e.ty)
        {
            s.local_get(self.local(*tmp)).call(rc.mark_index(e.ty));
        }
        s.local_get(self.local(*tmp));
    }

    fn call(&self, s: &mut InstructionSink<'_>, e: &TExpr, callee: Callee, args: &[TExpr]) {
        self.call_into(s, e, callee, args, None);
    }

    /// The slots of the body `e`, a call, is expanded to in place, if it is
    /// one that returns without a cell.
    fn expanded(&self, e: &TExpr) -> Option<u32> {
        match &e.kind {
            TExprKind::Call(Callee::Func(g), _) if self.unboxed[*g] => {
                self.inline_slots.get(&(e as *const TExpr)).copied()
            }
            _ => None,
        }
    }

    /// [`Ctx::call`], and with `arms`, for a body expanded in place: where
    /// it goes when it returns a variant it names (see [`Ctx::arms`]).
    fn call_into(
        &self,
        s: &mut InstructionSink<'_>,
        e: &TExpr,
        callee: Callee,
        args: &[TExpr],
        arms: Option<[u32; ARMS_MAX]>,
    ) {
        if let Callee::Func(g) = callee
            && let Some(why) = self.refused.get(&(e as *const TExpr))
        {
            self.remark(Remark::Call(g as u32, *why));
        }
        // A call whose answers a recording seals: the recorder is told when
        // it starts and when it ends. It returns here, as a sealed call is
        // never one whose body goes to a `match`'s arms (see `threaded`).
        match self.seal_hook(e) {
            Some(seal) => {
                debug_assert!(arms.is_none());
                s.i32_const(1);
                s.call(seal);
                self.call_unsealed(s, e, callee, args, arms);
                s.i32_const(0);
                s.call(seal);
            }
            None => self.call_unsealed(s, e, callee, args, arms),
        }
    }

    /// [`Ctx::call_into`], without telling the recorder.
    fn call_unsealed(
        &self,
        s: &mut InstructionSink<'_>,
        e: &TExpr,
        callee: Callee,
        args: &[TExpr],
        arms: Option<[u32; ARMS_MAX]>,
    ) {
        // A small function that returns without a cell (see [`inlinable`]):
        // its body, in a block that takes what it returns.
        if let Callee::Func(g) = callee
            && let Some(base) = self.expanded(e)
        {
            // A parameter that is not a number gets the caller's variable,
            // lent without a reference (see `Expanded::find`).
            for a in args {
                match a.kind {
                    TExprKind::Local(i) if self.managed(a.ty) => {
                        s.local_get(self.local(i));
                    }
                    _ => self.expr(s, a),
                }
            }
            for k in (0..args.len() as u32).rev() {
                s.local_set(base + k);
            }
            let f = &self.funcs[g];
            // Its variables start empty each time, as a call's do: what
            // they held the time before was dropped on the way out.
            for (k, ty) in f.locals.iter().enumerate() {
                if self.managed(*ty) {
                    self.empty(s, *ty);
                    s.local_set(base + (f.params.len() + k) as u32);
                }
            }
            let slots = self.variants(f.ret).iter().map(Vec::len).max().unwrap_or(0);
            s.block(BlockType::FunctionType(self.ub_blocks[slots]));
            let depth = self.labels.depth.get() + 1;
            self.labels.open(1);
            let ranges = self.ranges_in(f, e);
            let body = Ctx {
                ranges: &ranges,
                params: &f.params,
                locals: &f.locals,
                owners: &self.all_owners[g],
                reuse_locals: &[],
                borrowed: &f.borrowed,
                reuse: None,
                school: None,
                inline_base: Some(base),
                kept: None,
                cons: None,
                why: None,
                ret: f.ret,
                ret_unboxed: true,
                inline_ret: Some(depth),
                arms,
                closures: None,
                called: &[],
                ..*self
            };
            self.marked_body(f, || body.tail(s, &f.body));
            s.end();
            self.labels.close(1);
            return;
        }
        let borrowed = crate::perceus::borrowed_params(callee, self.borrowed_params, self.types);
        // A borrowed parameter gets the variable's value without a
        // reference (`perceus::borrow` made each such argument a
        // variable). One read for the last time is dropped after the
        // call, as the callee would have dropped it.
        let mut after = Vec::new();
        for (k, a) in args.iter().enumerate() {
            if borrowed.get(k) != Some(&true) {
                self.expr(s, a);
                self.why_arg(s, callee, k, a);
                continue;
            }
            match a.kind {
                TExprKind::Local(i) => {
                    s.local_get(self.local(i));
                }
                TExprKind::Move(i) => {
                    s.local_get(self.local(i));
                    after.push((i, a.ty));
                }
                _ => unreachable!("an argument for a borrowed parameter is a variable"),
            }
            self.why_arg(s, callee, k, a);
        }
        if let (Callee::Builtin(Builtin::Print | Builtin::PrintStr | Builtin::Eprint), Some(a)) =
            (callee, args.first())
        {
            self.why_out(s, a, e.span);
        }
        if self.threaded && !self.paged && matches!(callee, Callee::Builtin(b) if b.parks()) {
            s.call(self.helper(GIVE_BACK));
        }
        s.call(self.call_target(callee, args));
        for (i, ty) in after {
            s.local_get(self.local(i));
            self.drop_value(s, ty);
            self.empty(s, ty);
            s.local_set(self.local(i));
        }
        if self.is_task(e.ty) {
            self.adopt(s);
        }
    }

    /// The statements of a block, and its value. With `ret`, the value is
    /// what the function returns (see [`Self::tail`]).
    /// Whether `{ ...; row = a.?take(i); a.set(i, Row { x: v, y: row.y }) }`
    /// only writes fields of the element, each a variable or a literal that
    /// holds no reference (`src/nested_writes.rs` works them out before).
    fn element_write<'e>(&self, stmts: &'e [TExpr], tail: &'e TExpr) -> Option<ElementWrite<'e>> {
        let TExprKind::ArrayOp(ArrayOp::Set(_), to, tmps) = &tail.kind else {
            return None;
        };
        let TExprKind::SetLocal(row, take) = &stmts.last()?.kind else {
            return None;
        };
        let TExprKind::ArrayOp(ArrayOp::TakeAt(site), from, _) = &take.kind else {
            return None;
        };
        let ([array, index, made], [lent, at]) = (to.as_slice(), from.as_slice()) else {
            return None;
        };
        let same = match (&index.kind, &at.kind) {
            (TExprKind::Local(x), TExprKind::Local(y)) => x == y,
            (TExprKind::Int(x), TExprKind::Int(y)) => x == y,
            _ => false,
        };
        let (TExprKind::Move(a), TExprKind::Local(b)) = (&array.kind, &lent.kind) else {
            return None;
        };
        let made = match &made.kind {
            TExprKind::Block(none, Some(x)) if none.is_empty() => x,
            _ => made,
        };
        let TExprKind::Alloc {
            tmp,
            tag: None,
            fields,
        } = &made.kind
        else {
            return None;
        };
        let (_, slot) = self.array_info(array.ty);
        let whole = same
            && a == b
            && self.why.is_none()
            && self.borrowed.get(*a as usize) != Some(&true)
            && slot == Slot::Eight
            && self.managed(made.ty)
            && self.vt(made.ty) == Some(ValType::I32)
            && !self.rc?.pairs.contains(&made.ty)
            && !is_secret(self.types, self.adts, made.ty)
            && fields.iter().enumerate().all(|(i, f)| {
                kept_field(f, *row, i)
                    || !self.managed(f.ty)
                        && matches!(
                            f.kind,
                            TExprKind::Local(_)
                                | TExprKind::Int(_)
                                | TExprKind::Float(_)
                                | TExprKind::Bool(_)
                                | TExprKind::Char(_)
                        )
            });
        whole.then_some(ElementWrite {
            array,
            index,
            made,
            tmps,
            row: *row,
            tmp: *tmp,
            fields,
            site: (!self.is_inside(take) && !self.is_inside(tail)).then_some(*site),
        })
    }

    /// Writes the fields of `w` where the element is, in the array: first
    /// the array, and then the element, is made one that nothing else holds.
    fn write_fields(&self, s: &mut InstructionSink<'_>, w: &ElementWrite<'_>) {
        let rc = self.rc.expect("arrays are reference counted");
        let (TExprKind::Move(a), ty) = (&w.array.kind, w.made.ty) else {
            unreachable!("a variable")
        };
        let (a, ti) = (self.local(*a), self.local(w.tmps[1]));
        let (row, new) = (self.local(w.row), self.local(w.tmp));
        let parts = || w.fields.iter().map(|x| x.ty);
        let at = |i| crate::layout::place(self.types, ty, 0, parts(), i);
        self.expr(s, w.index);
        s.local_set(ti);
        if let Some(site) = w.site {
            self.array_bounds(s, a, ti, site, self.kept_len(w.array));
        }
        if !self.owned_here(w.array) {
            self.array_own(s, a, ty, false, Slot::Eight);
        }
        self.array_slot(s, a, ti, Slot::Eight);
        self.elem_load(s, ty, Slot::Eight);
        s.local_tee(row).i32_const(HEADER as i32).i32_sub();
        if rc.atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_ne().if_(BlockType::Empty);
        if self.counted {
            missed_shared(s, row);
        }
        self.alloc_cell(
            s,
            crate::layout::size(self.types, ty, 0, parts()),
            new,
            false,
        );
        s.local_set(new);
        for (i, f) in w.fields.iter().enumerate() {
            if kept_field(f, w.row, i) {
                s.local_get(new).local_get(row);
                self.load(s, f.ty, at(i));
                self.dup(s, f.ty);
                self.store(s, f.ty, at(i));
            }
        }
        s.local_get(row);
        self.drop_value(s, ty);
        self.array_slot(s, a, ti, Slot::Eight);
        s.local_get(new);
        self.elem_store(s, ty, Slot::Eight);
        s.local_get(new).local_set(row);
        s.end();
        for (i, f) in w.fields.iter().enumerate() {
            if !kept_field(f, w.row, i) {
                s.local_get(row);
                self.expr(s, f);
                self.store(s, f.ty, at(i));
            }
        }
        // The element is the array's: the variable holds nothing.
        s.i32_const(0).local_set(row);
    }

    fn block(&self, s: &mut InstructionSink<'_>, stmts: &[TExpr], tail: Option<&TExpr>, ret: bool) {
        // The call a `let` kept for the `match` that follows it.
        let mut call: Option<&TExpr> = None;
        for (k, st) in stmts.iter().enumerate() {
            if let Some(c) = call.take() {
                self.match_expr(s, st, Some(c), false);
                if st.ty == Types::NEVER {
                    s.unreachable();
                } else if self.managed(st.ty) {
                    self.drop_value(s, st.ty);
                } else if self.vt(st.ty).is_some() {
                    s.drop();
                }
                continue;
            }
            if let Some(next) = stmts.get(k + 1).or(tail) {
                call = self.fuses(s, st, next);
                if call.is_some() {
                    continue;
                }
            }
            self.stmt(s, st);
            // What its calls returned flows nowhere.
            if let Some(w) = self.why
                && !matches!(st.kind, TExprKind::SetLocal(..))
                && crate::why::calls(st)
            {
                let site = w.sites.site(self.why_base(
                    crate::why::Kind::Clear,
                    st.span,
                    String::new(),
                    Vec::new(),
                ));
                self.why_mark(s, site);
            }
        }
        let Some(t) = tail else {
            return;
        };
        match call {
            Some(c) => {
                self.match_expr(s, t, Some(c), ret);
                if ret || t.ty == Types::NEVER {
                    s.unreachable();
                }
            }
            None if ret => self.tail(s, t),
            None => self.expr(s, t),
        }
    }

    // ------------------------------------- values returned without a cell

    /// Whether `e` calls a function that returns without the cell.
    fn unboxed_callee(&self, e: &TExpr) -> bool {
        match &e.kind {
            TExprKind::Call(Callee::Func(g), _) => self.unboxed[*g],
            // (A struct in it stays one: a channel's value is not taken
            // apart.)
            TExprKind::Send { .. } | TExprKind::Recv { .. } => {
                self.chan_ub
                    && unboxed_layout(self.types, self.adts, self.provenance, e.ty)
                        .is_some_and(|l| l.iter().flatten().all(|f| matches!(f, UbField::One(_))))
            }
            _ => false,
        }
    }

    /// Emits `e`, which [`Ctx::unboxed_callee`] accepts, leaving its tag
    /// and its fields: a call, or a `send` or a `recv`, whose `Ok` is then
    /// never in memory.
    fn unboxed_value(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        match &e.kind {
            TExprKind::Call(callee, args) => self.call(s, e, *callee, args),
            _ => Ctx {
                ub_at: e as *const TExpr,
                ..*self
            }
            .expr(s, e),
        }
    }

    /// The type of the block that holds a `send` or a `recv` `e`: its
    /// `Result`, as a cell or as its tag and fields.
    fn chan_block(&self, e: &TExpr) -> BlockType {
        if !std::ptr::eq(self.ub_at, e) {
            return BlockType::Result(ValType::I32);
        }
        let slots = self.variants(e.ty).iter().map(Vec::len).max().unwrap_or(0);
        BlockType::FunctionType(self.ub_blocks[slots])
    }

    /// `Ok` of a `send` or a `recv` `e`, with the value in local `value`
    /// (of the type checker's numbering), if it has one: a cell, or tag 0
    /// and the value.
    fn chan_ok(
        &self,
        s: &mut InstructionSink<'_>,
        e: &TExpr,
        value: Option<u32>,
        cancel: &Cancellable,
    ) {
        if !std::ptr::eq(self.ub_at, e) {
            return self.wrap_ok(s, e.ty, value, cancel);
        }
        let variants = self.variants(e.ty);
        let slots = variants.iter().map(Vec::len).max().unwrap_or(0);
        s.i32_const(0);
        for k in 0..slots {
            match (k, value, variants[0].first()) {
                (0, Some(v), Some(ty)) if self.vt(*ty).is_some() => {
                    s.local_get(self.local(v));
                    self.widen(s, *ty);
                }
                _ => {
                    s.i64_const(0);
                }
            }
        }
    }

    /// The `Err` of a cancelled `send` or `recv` `e`: as it is made, or
    /// taken out of its cell.
    fn chan_err(&self, s: &mut InstructionSink<'_>, e: &TExpr, cancel: &Cancellable) {
        self.expr(s, &cancel.err);
        if std::ptr::eq(self.ub_at, e) {
            self.unbox(s, e.ty);
        }
    }

    /// The fields of each variant of `ty`, which is returned without the cell.
    fn variants(&self, ty: Ty) -> Vec<Vec<Ty>> {
        unboxed_variants(self.types, self.adts, self.provenance, ty)
            .expect("a type that is returned without its cell")
    }

    /// [`Self::variants`], with which slots are a struct's fields.
    fn layout(&self, ty: Ty) -> Vec<Vec<UbField>> {
        unboxed_layout(self.types, self.adts, self.provenance, ty)
            .expect("a type that is returned without its cell")
    }

    /// The local that holds field `k` of a value without its cell.
    fn field_local(&self, k: usize) -> u32 {
        self.ub + 2 + k as u32
    }

    /// The local that holds the address of a struct returned as its fields
    /// while it is made or taken apart.
    fn inner_local(&self) -> u32 {
        self.ub + 2 + UB_SLOTS as u32
    }

    /// With the struct of type `ty` in [`Self::inner_local`], owned: its
    /// fields `fields` in the field locals from `first`, each with a
    /// reference of its own, and the struct let go. When nothing else holds
    /// it, the fields' references move out and its memory is freed.
    fn explode(&self, s: &mut InstructionSink<'_>, ty: Ty, fields: &[Ty], first: usize) {
        let inner = self.inner_local();
        for (k, f) in fields.iter().enumerate() {
            s.local_get(inner);
            self.load(s, *f, SLOT * k as u32);
            self.widen(s, *f);
            s.local_set(self.field_local(first + k));
        }
        if !fields.iter().any(|f| self.managed(*f)) {
            s.local_get(inner);
            self.drop_value(s, ty);
            return;
        }
        let rc = self.rc.expect("reference counting");
        s.local_get(inner).i32_const(HEADER as i32).i32_sub();
        if rc.atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_eq();
        s.if_(BlockType::Empty);
        s.local_get(inner).call(rc.free_index());
        s.else_();
        for (k, f) in fields.iter().enumerate() {
            if self.managed(*f) {
                s.local_get(self.field_local(first + k));
                self.narrow(s, *f);
                self.dup(s, *f);
                s.drop();
            }
        }
        s.local_get(inner);
        self.drop_value(s, ty);
        s.end();
    }

    /// A new struct of type `fields` whose fields are the field locals from
    /// `first`, whose references it takes: its address on the stack. (Its
    /// fields were a struct's, so a `where` on it holds: no check is made.)
    fn build_struct(&self, s: &mut InstructionSink<'_>, fields: &[Ty], first: usize) {
        let inner = self.inner_local();
        self.alloc(s, SLOT * fields.len() as u32, inner);
        s.local_set(inner);
        for k in 0..fields.len() {
            // All eight bytes of the field, whatever its type.
            s.local_get(inner)
                .local_get(self.field_local(first + k))
                .i64_store(mem(SLOT * k as u32, 3));
        }
        s.local_get(inner);
    }

    /// The value of type `ty` on the stack, if it has one, as the i64 it is
    /// returned as.
    fn widen(&self, s: &mut InstructionSink<'_>, ty: Ty) {
        match self.vt(ty) {
            Some(ValType::I64) => {}
            Some(ValType::F64) => {
                s.i64_reinterpret_f64();
            }
            Some(ValType::F32) => {
                s.i32_reinterpret_f32().i64_extend_i32_u();
            }
            Some(_) => {
                s.i64_extend_i32_u();
            }
            None => {
                s.i64_const(0);
            }
        }
    }

    /// The reverse of [`Self::widen`].
    fn narrow(&self, s: &mut InstructionSink<'_>, ty: Ty) {
        match self.vt(ty) {
            Some(ValType::I64) => {}
            Some(ValType::F64) => {
                s.f64_reinterpret_i64();
            }
            Some(ValType::F32) => {
                s.i32_wrap_i64().f32_reinterpret_i32();
            }
            Some(_) => {
                s.i32_wrap_i64();
            }
            None => {
                s.drop();
            }
        }
    }

    /// Code for the variant whose tag is in the tag local: there are two.
    fn by_tag<T>(
        &self,
        s: &mut InstructionSink<'_>,
        ty: BlockType,
        variants: &[Vec<T>],
        mut code: impl FnMut(&mut InstructionSink<'_>, i32, &[T]),
    ) {
        s.local_get(self.ub).if_(ty);
        code(s, 1, &variants[1]);
        s.else_();
        code(s, 0, &variants[0]);
        s.end();
    }

    /// With a tag and the fields on the stack, as a call returned them: the
    /// cell that holds them, as any other code reads the value.
    fn box_unboxed(&self, s: &mut InstructionSink<'_>, ty: Ty) {
        let layout = self.layout(ty);
        let slots = layout
            .iter()
            .map(|v| v.iter().map(|f| f.slots().len()).sum::<usize>())
            .max()
            .unwrap_or(0);
        for k in (0..slots).rev() {
            s.local_set(self.field_local(k));
        }
        s.local_set(self.ub);
        let cell = self.ub + 1;
        self.by_tag(
            s,
            BlockType::Result(ValType::I32),
            &layout,
            |s, tag, fields| {
                if fields.is_empty() {
                    s.i32_const(self.strings.nullary[&Some(tag)] as i32);
                    return;
                }
                // A struct returned as its fields is made again first (only
                // the first field can be one: `unboxed_layout`).
                if let Some(UbField::Struct(_, fs)) = fields.first() {
                    self.build_struct(s, fs, 0);
                    s.drop();
                }
                self.alloc(s, ENUM_HEADER + SLOT * fields.len() as u32, cell);
                s.local_set(cell);
                s.local_get(cell).i32_const(tag).i32_store(mem(0, 2));
                let mut slot = 0;
                for (k, f) in fields.iter().enumerate() {
                    s.local_get(cell);
                    match f {
                        UbField::Struct(_, fs) => {
                            s.local_get(self.inner_local())
                                .i32_store(mem(ENUM_HEADER + SLOT * k as u32, 2));
                            slot += fs.len();
                        }
                        // All eight bytes of the field, whatever its type.
                        UbField::One(_) => {
                            s.local_get(self.field_local(slot))
                                .i64_store(mem(ENUM_HEADER + SLOT * k as u32, 3));
                            slot += 1;
                        }
                    }
                }
                s.local_get(cell);
            },
        );
    }

    /// With a cell of type `ty` on the stack, which this owns: its tag and
    /// fields, as a function returns them. The fields take over the cell's
    /// references to them if it had the only reference to the cell.
    fn unbox(&self, s: &mut InstructionSink<'_>, ty: Ty) {
        let rc = self.rc.expect("reference counting");
        let layout = self.layout(ty);
        let slots = self.variants(ty).iter().map(Vec::len).max().unwrap_or(0);
        let (tag, cell, inner) = (self.ub, self.ub + 1, self.inner_local());
        s.local_set(cell);
        s.local_get(cell).i32_load(mem(0, 2)).local_set(tag);
        // What the cell holds: each field in its slot, and a struct that is
        // returned as its fields in `inner` (its slots are filled below).
        self.by_tag(s, BlockType::Empty, &layout, |s, _, fields| {
            let mut slot = 0;
            for (k, f) in fields.iter().enumerate() {
                let at = ENUM_HEADER + SLOT * k as u32;
                match f {
                    UbField::One(t) => {
                        if self.vt(*t).is_some() {
                            s.local_get(cell);
                            self.load(s, *t, at);
                            self.widen(s, *t);
                        } else {
                            s.i64_const(0);
                        }
                        s.local_set(self.field_local(slot));
                        slot += 1;
                    }
                    UbField::Struct(_, fs) => {
                        s.local_get(cell).i32_load(mem(at, 2)).local_set(inner);
                        slot += fs.len();
                    }
                }
            }
            for k in slot..slots {
                s.i64_const(0).local_set(self.field_local(k));
            }
        });
        let managed = |f: &UbField| match f {
            UbField::One(t) => self.managed(*t),
            UbField::Struct(..) => true,
        };
        if layout.iter().flatten().any(managed) {
            s.local_get(cell).i32_const(HEADER as i32).i32_sub();
            if rc.atomic {
                s.i32_atomic_load(mem(HDR_RC, 2));
            } else {
                s.i32_load(mem(HDR_RC, 2));
            }
            s.i32_const(1).i32_eq();
            s.if_(BlockType::Empty);
            s.local_get(cell).call(rc.free_index());
            s.else_();
            self.by_tag(s, BlockType::Empty, &layout, |s, _, fields| {
                let mut slot = 0;
                for f in fields {
                    match f {
                        UbField::One(t) => {
                            if self.managed(*t) {
                                s.local_get(self.field_local(slot));
                                self.narrow(s, *t);
                                self.dup(s, *t);
                                s.drop();
                            }
                            slot += 1;
                        }
                        UbField::Struct(t, fs) => {
                            s.local_get(inner);
                            self.dup(s, *t);
                            s.drop();
                            slot += fs.len();
                        }
                    }
                }
            });
            s.local_get(cell);
            self.drop_value(s, ty);
            s.end();
        } else {
            s.local_get(cell);
            self.drop_value(s, ty);
        }
        // The struct, now owned here, taken apart into its slots.
        if layout
            .iter()
            .flatten()
            .any(|f| matches!(f, UbField::Struct(..)))
        {
            self.by_tag(s, BlockType::Empty, &layout, |s, _, fields| {
                if let Some(UbField::Struct(t, fs)) = fields.first() {
                    self.explode(s, *t, fs, 0);
                }
            });
        }
        s.local_get(tag);
        for k in 0..slots {
            s.local_get(self.field_local(k));
        }
    }

    /// In a function that returns without the cell: emits `e`, whose value
    /// the function returns, and returns it. A constructor's fields are
    /// returned as they are, and so is what another such function returns;
    /// any other value is a cell, taken apart. Nothing runs after it.
    fn tail(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        self.marked(s, e.span, |s| self.tail_inner(s, e));
    }

    fn tail_inner(&self, s: &mut InstructionSink<'_>, e: &TExpr) {
        if self.cons.is_some() {
            return self.cons_tail(s, e);
        }
        match &e.kind {
            TExprKind::Block(stmts, Some(t)) => self.block(s, stmts, Some(t), true),
            TExprKind::If(_, then, Some(els)) if let Some(yes) = self.decided(e) => {
                self.tail(s, if yes { then } else { els });
            }
            TExprKind::If(cond, then, Some(els)) => {
                self.expr(s, cond);
                s.if_(BlockType::Empty);
                self.labels.open(1);
                self.tail(s, then);
                s.else_();
                self.tail(s, els);
                s.end();
                self.labels.close(1);
            }
            TExprKind::Match { .. } => self.match_expr(s, e, None, true),
            // It does not come back: a `return`, a failure.
            _ if self.vt(e.ty).is_none() => self.expr(s, e),
            _ => {
                let mut arm = None;
                match &e.kind {
                    TExprKind::Alloc {
                        tag: Some(tag),
                        fields,
                        ..
                    } => {
                        arm = self
                            .arms
                            .and_then(|arms| arms.get(*tag as usize).copied())
                            .filter(|depth| *depth != 0);
                        let slots = self.variants(self.ret).iter().map(Vec::len).max();
                        let layout = self.layout(self.ret);
                        s.i32_const(*tag);
                        let mut slot = 0;
                        for (f, at) in fields.iter().zip(&layout[*tag as usize]) {
                            match (at, &f.kind) {
                                (UbField::One(_), _) => {
                                    self.expr(s, f);
                                    self.widen(s, f.ty);
                                    slot += 1;
                                }
                                // `Some(Got { value: v, next: n })`: `v`
                                // and `n`, and no struct is made.
                                (
                                    UbField::Struct(..),
                                    TExprKind::Alloc {
                                        tag: None,
                                        fields: inner,
                                        ..
                                    },
                                ) => {
                                    for x in inner {
                                        self.expr(s, x);
                                        self.widen(s, x.ty);
                                    }
                                    slot += inner.len();
                                }
                                // Any other struct: taken apart.
                                (UbField::Struct(t, fs), _) => {
                                    self.expr(s, f);
                                    s.local_set(self.inner_local());
                                    self.explode(s, *t, fs, slot);
                                    for k in 0..fs.len() {
                                        s.local_get(self.field_local(slot + k));
                                    }
                                    slot += fs.len();
                                }
                            }
                        }
                        for _ in slot..slots.unwrap_or(0) {
                            s.i64_const(0);
                        }
                    }
                    _ if self.unboxed_callee(e) => self.unboxed_value(s, e),
                    _ => {
                        self.expr(s, e);
                        self.unbox(s, self.ret);
                    }
                }
                match (self.inline_ret, arm) {
                    // Expanded in place for a `match`, and this is one of
                    // its variants: to that arm, which reads the tag and
                    // the fields where the `match` would have put them.
                    (Some(_), Some(depth)) => {
                        self.drop_owners(s);
                        let slots = self.variants(self.ret).iter().map(Vec::len).max();
                        for k in (0..slots.unwrap_or(0)).rev() {
                            s.local_set(self.field_local(k));
                        }
                        s.local_set(self.ub);
                        s.br(self.labels.to(depth));
                    }
                    // Expanded in place: the block takes it.
                    (Some(depth), None) => {
                        self.drop_owners(s);
                        s.br(self.labels.to(depth));
                    }
                    (None, _) => {
                        self.drop_owners(s);
                        self.log_leave(s);
                        self.trace_point(s, false);
                        s.return_();
                    }
                }
            }
        }
        s.unreachable();
    }

    /// Whether a `match` with these arms can take a value without its cell
    /// apart: each arm is a variant with its fields bound or ignored, or `_`.
    /// A struct returned as its fields ([`unboxed_layout`]) may be taken
    /// apart too, one level: `Ok(Parsed { value, next })`.
    fn unboxed_arms(&self, arms: &[TArm], ty: Ty) -> bool {
        let simple = |p: &TPat, ty: Ty| match p {
            TPat::Wild => true,
            TPat::Bind(l) => !self.managed(ty) || self.owners.get(*l as usize) == Some(&true),
            _ => false,
        };
        let Some(layout) = unboxed_layout(self.types, self.adts, self.provenance, ty) else {
            return false;
        };
        arms.iter().all(|a| {
            a.guard.is_none()
                && a.restore.is_none()
                && a.put_back.is_none()
                && match &a.pat {
                    TPat::Wild => true,
                    TPat::Ctor {
                        tag: Some(tag),
                        fields,
                    } => fields.iter().enumerate().all(|(k, (p, ty))| {
                        match (p, layout.get(*tag as usize).and_then(|v| v.get(k))) {
                            (
                                TPat::Ctor {
                                    tag: None,
                                    fields: inner,
                                },
                                Some(UbField::Struct(..)),
                            ) => inner.iter().all(|(p, ty)| simple(p, *ty)),
                            _ => simple(p, *ty),
                        }
                    }),
                    _ => false,
                }
        })
    }

    /// Whether `set` keeps what a call returns without the cell in a
    /// variable only for `next`, a `match` that takes it apart (`f(x)?` is
    /// that): then the call is the `match`'s scrutinee, which this gives,
    /// and the variable is left empty, as the `match` would have left it.
    fn fuses<'e>(
        &self,
        s: &mut InstructionSink<'_>,
        set: &'e TExpr,
        next: &TExpr,
    ) -> Option<&'e TExpr> {
        let (var, call) = self.fusable(set, next)?;
        let ty = self.local_ty(var);
        if self.owners.get(var as usize) == Some(&true) && self.managed(ty) {
            let l = self.local(var);
            s.local_get(l);
            if self.types.is_word(ty) {
                is_cell(s);
            }
            s.if_(BlockType::Empty);
            s.local_get(l);
            self.drop_value(s, ty);
            self.empty(s, ty);
            s.local_set(l);
            s.end();
        }
        Some(call)
    }

    /// What [`Self::fuses`] takes: the variable and the call, when `set`
    /// keeps the call's value only for `next` to take apart.
    fn fusable<'e>(&self, set: &'e TExpr, next: &TExpr) -> Option<(u32, &'e TExpr)> {
        let TExprKind::SetLocal(var, call) = &set.kind else {
            return None;
        };
        let TExprKind::Match { scrut, arms, .. } = &next.kind else {
            return None;
        };
        let moved = matches!(scrut.kind, TExprKind::Move(m) if m == *var);
        if !moved
            || self.borrowed.get(*var as usize) == Some(&true)
            || !self.unboxed_callee(call)
            || !self.unboxed_arms(arms, call.ty)
        {
            return None;
        }
        Some((*var, call))
    }

    /// `owners` of `f`, this context's function, less the variables that
    /// never hold an object: one written only where [`Self::fuses`] keeps a
    /// call for the `match` after it (the call's value goes to the arms,
    /// never to the variable), and the own variable of a `match` that takes
    /// such a call apart ([`Self::match_unboxed`] does not write it). They
    /// are empty at every return, where a check of each was made, in each
    /// copy of the body a call is expanded to: four or five for every `?`.
    fn holding(&self, f: &TFunc) -> Vec<bool> {
        // The `let`s fused with the `match` after them, and the `match`es
        // on a call without the cell.
        fn unboxed(
            ctx: &Ctx<'_>,
            e: &TExpr,
            sets: &mut HashSet<*const TExpr>,
            matches: &mut HashSet<*const TExpr>,
        ) {
            match &e.kind {
                TExprKind::Block(stmts, tail) => {
                    for (k, st) in stmts.iter().enumerate() {
                        if let Some(next) = stmts.get(k + 1).or(tail.as_deref())
                            && ctx.fusable(st, next).is_some()
                        {
                            sets.insert(st as *const TExpr);
                            matches.insert(next as *const TExpr);
                        }
                    }
                }
                TExprKind::Match { scrut, arms, .. }
                    if ctx.unboxed_callee(scrut) && ctx.unboxed_arms(arms, scrut.ty) =>
                {
                    matches.insert(e as *const TExpr);
                }
                _ => {}
            }
            for_each_child_ref(e, &mut |c| unboxed(ctx, c, sets, matches));
        }
        // The variables written anywhere else, which `owners` makes owners.
        fn written(
            e: &TExpr,
            sets: &HashSet<*const TExpr>,
            matches: &HashSet<*const TExpr>,
            out: &mut [bool],
        ) {
            fn pat(p: &TPat, out: &mut [bool]) {
                match p {
                    TPat::Bind(l) => out[*l as usize] = true,
                    TPat::Ctor { fields, .. } => fields.iter().for_each(|(p, _)| pat(p, out)),
                    _ => {}
                }
            }
            let at = e as *const TExpr;
            match &e.kind {
                TExprKind::SetLocal(i, _) if !sets.contains(&at) => out[*i as usize] = true,
                TExprKind::Select { arms, .. } => {
                    for a in arms.iter().filter(|a| !a.closed) {
                        out[a.tmps[1] as usize] = true;
                    }
                }
                TExprKind::ForChan { var, .. } => out[*var as usize] = true,
                TExprKind::Match { local, arms, .. } => {
                    if !matches.contains(&at) {
                        out[*local as usize] = true;
                    }
                    arms.iter().for_each(|a| pat(&a.pat, out));
                }
                _ => {}
            }
            for_each_child_ref(e, &mut |c| written(c, sets, matches, out));
        }
        let (mut sets, mut matches) = (HashSet::new(), HashSet::new());
        let mut held = vec![false; self.owners.len()];
        held[..f.params.len()].fill(true);
        if let Some(r) = f.result_local {
            held[r as usize] = true;
        }
        for e in std::iter::once(&f.body).chain(f.requires.iter().chain(&f.ensures).map(|(_, c)| c))
        {
            unboxed(self, e, &mut sets, &mut matches);
            written(e, &sets, &matches, &mut held);
        }
        self.owners
            .iter()
            .zip(held)
            .map(|(owner, held)| *owner && held)
            .collect()
    }

    /// A `match` on what `call` returns without the cell: the tag chooses
    /// the arm, and the fields go to the variables its pattern binds, with
    /// the references they hold. The fields no variable takes are dropped.
    fn match_unboxed(
        &self,
        s: &mut InstructionSink<'_>,
        e: &TExpr,
        call: &TExpr,
        arms: &[TArm],
        body: &dyn Fn(&Ctx<'_>, &mut InstructionSink<'_>, &TExpr),
    ) {
        let variants = self.variants(call.ty);
        let layout = self.layout(call.ty);
        let slots = variants.iter().map(Vec::len).max().unwrap_or(0);
        let release = |s: &mut InstructionSink<'_>, k: usize, ty: Ty| {
            if self.managed(ty) {
                s.local_get(self.field_local(k));
                self.narrow(s, ty);
                self.drop_value(s, ty);
            }
        };
        // The arm each tag takes: the first of its variant, or `_`.
        let arm_of = |tag: usize| {
            arms.iter().position(|a| match &a.pat {
                TPat::Ctor { tag: Some(t), .. } => *t as usize == tag,
                _ => true,
            })
        };
        // A body expanded in place goes from where it returns a variant it
        // names to that variant's arm, with no tag made and then tested: a
        // block for each arm, innermost the first, each ending where its
        // arm starts.
        // A sealed call's body does not jump to the arms: the recorder is
        // told when it ends, after it (see [`Ctx::call_into`]).
        let threaded = self.expanded(call).is_some()
            && variants.len() <= ARMS_MAX
            && self.seal_hook(call).is_none();
        s.block(block_type(self.types, e.ty)); // $done
        self.labels.open(1);
        let done = self.labels.depth.get();
        if threaded {
            let TExprKind::Call(callee, args) = &call.kind else {
                unreachable!("a call expanded in place")
            };
            for _ in arms {
                s.block(BlockType::Empty);
            }
            self.labels.open(arms.len() as u32);
            // Arm `i`'s block is `i` in from the outermost of them.
            let depth = |i: usize| done + (arms.len() - i) as u32;
            let mut to = [0; ARMS_MAX];
            for (tag, depth_of) in to.iter_mut().enumerate().take(variants.len()) {
                if let Some(i) = arm_of(tag) {
                    *depth_of = depth(i);
                }
            }
            self.call_into(s, call, *callee, args, Some(to));
            // What it returns any other way: by its tag.
            for k in (0..slots).rev() {
                s.local_set(self.field_local(k));
            }
            s.local_set(self.ub);
            for (tag, depth_of) in to.iter().enumerate().take(variants.len()) {
                if *depth_of != 0 {
                    s.local_get(self.ub).i32_const(tag as i32).i32_eq();
                    s.br_if(self.labels.to(*depth_of));
                }
            }
            s.unreachable();
        } else {
            self.unboxed_value(s, call);
            for k in (0..slots).rev() {
                s.local_set(self.field_local(k));
            }
            s.local_set(self.ub);
        }
        for arm in arms {
            if threaded {
                s.end();
                self.labels.close(1);
            } else {
                s.block(BlockType::Empty); // $next
                self.labels.open(1);
            }
            match &arm.pat {
                TPat::Ctor {
                    tag: Some(tag),
                    fields,
                } => {
                    if !threaded {
                        s.local_get(self.ub).i32_const(*tag).i32_ne().br_if(0);
                    }
                    let bind =
                        |s: &mut InstructionSink<'_>, k: usize, ty: Ty, p: Option<&TPat>| match p {
                            Some(TPat::Bind(l)) => {
                                if self.vt(ty).is_some() {
                                    s.local_get(self.field_local(k));
                                    self.narrow(s, ty);
                                    self.release_local(s, *l);
                                    s.local_set(self.local(*l));
                                }
                            }
                            _ => release(s, k, ty),
                        };
                    let mut slot = 0;
                    for (k, f) in layout[*tag as usize].iter().enumerate() {
                        let p = fields.get(k).map(|(p, _)| p);
                        match (f, p) {
                            (UbField::One(ty), _) => {
                                bind(s, slot, *ty, p);
                                slot += 1;
                            }
                            // `Ok(Parsed { value, next })`: each slot.
                            (
                                UbField::Struct(_, fs),
                                Some(TPat::Ctor {
                                    tag: None,
                                    fields: inner,
                                }),
                            ) => {
                                for (i, ty) in fs.iter().enumerate() {
                                    bind(s, slot + i, *ty, inner.get(i).map(|(p, _)| p));
                                }
                                slot += fs.len();
                            }
                            // `Ok(p)`: the struct, made again.
                            (UbField::Struct(_, fs), Some(TPat::Bind(l))) => {
                                self.build_struct(s, fs, slot);
                                self.release_local(s, *l);
                                s.local_set(self.local(*l));
                                slot += fs.len();
                            }
                            (UbField::Struct(_, fs), _) => {
                                for (i, ty) in fs.iter().enumerate() {
                                    release(s, slot + i, *ty);
                                }
                                slot += fs.len();
                            }
                        }
                    }
                }
                _ => {
                    if variants.iter().flatten().any(|f| self.managed(*f)) {
                        self.by_tag(s, BlockType::Empty, &variants, |s, _, fields| {
                            for (k, ty) in fields.iter().enumerate() {
                                release(s, k, *ty);
                            }
                        });
                    }
                }
            }
            body(self, s, &arm.body);
            s.br(self.labels.to(done));
            if !threaded {
                s.end();
                self.labels.close(1);
            }
        }
        // The type checker proved the match exhaustive.
        s.unreachable();
        s.end();
        self.labels.close(1);
    }

    /// A `match`. With `ret`, in a function that returns its value without
    /// the cell (see [`unboxed_variants`]), the value of each arm is what
    /// the function returns. `call` is the scrutinee in place of the
    /// `match`'s own: a call that [`Self::fuses`] found.
    fn match_expr(&self, s: &mut InstructionSink<'_>, e: &TExpr, call: Option<&TExpr>, ret: bool) {
        let TExprKind::Match {
            scrut,
            local,
            arms,
            reuse,
        } = &e.kind
        else {
            unreachable!("a match")
        };
        let body = |ctx: &Ctx<'_>, s: &mut InstructionSink<'_>, b: &TExpr| {
            if ret {
                ctx.tail(s, b);
            } else {
                ctx.branch(s, b, e.ty);
            }
        };
        let call = call.or_else(|| {
            (self.unboxed_callee(scrut) && self.unboxed_arms(arms, scrut.ty)).then_some(&**scrut)
        });
        if let Some(call) = call {
            return self.match_unboxed(s, e, call, arms, &body);
        }
        // A borrowed scrutinee is read without a reference, and the
        // match does not own it (see `owners`).
        match scrut.kind {
            TExprKind::Local(w) | TExprKind::Move(w)
                if crate::perceus::borrows_scrutinee(
                    self.types,
                    scrut,
                    *local,
                    arms,
                    self.borrowed,
                ) =>
            {
                s.local_get(self.local(w));
            }
            _ => {
                self.expr(s, scrut);
                self.release_local(s, *local);
            }
        }
        s.local_set(self.local(*local));
        // The scrutinee is a temporary that what the arms bind
        // reads; the arm chosen depends on it.
        self.why_bind_local(s, *local, crate::why::reads(scrut), e.span);
        // A match with one arm that always matches (a `for` loop's
        // pattern) chooses nothing.
        let chooses = arms.len() > 1
            || arms
                .iter()
                .any(|a| !a.pat.is_irrefutable() || a.guard.is_some());
        let branch = if chooses {
            self.why_branch(e, "match", vec![*local], scrut.ty)
        } else {
            0
        };
        if branch != 0 && self.vt(scrut.ty).is_some() {
            s.local_get(self.local(*local));
            self.why_value(s, branch, scrut.ty);
            s.drop();
        }
        let owned = self.owners.get(*local as usize) == Some(&true) && self.managed(scrut.ty);
        s.block(block_type(self.types, e.ty)); // $done
        self.labels.open(1);
        // The arms a string is looked up among, which the lookup jumps to
        // (see [`Ctx::str_choose`]); the arms after them are tried in turn.
        let mut chosen = self.chosen_arms(scrut.ty, arms);
        // Arms that are all constants: the value is read from a table of
        // them (see [`ValueTable`]), and only a scrutinee outside it goes
        // on to the last arm.
        if let Some(table) = ValueTable::of(e)
            && let Some(addr) = self.strings.tables.get(&(e as *const TExpr as usize))
            && self.why.is_none()
        {
            let v = self.local(*local);
            let wide = scrut.ty == Types::INT;
            let index = |s: &mut InstructionSink<'_>| {
                s.local_get(v);
                if wide {
                    s.i64_const(table.min).i64_sub();
                } else {
                    s.i32_const(table.min as i32).i32_sub();
                }
            };
            s.block(BlockType::Empty); // $outside
            index(s);
            if wide {
                s.i64_const(table.values.len() as i64).i64_ge_u();
            } else {
                s.i32_const(table.values.len() as i32).i32_ge_u();
            }
            s.br_if(0);
            index(s);
            if wide {
                s.i32_wrap_i64();
            }
            if table.eight {
                s.i32_const(3).i32_shl();
                if e.ty == Types::FLOAT {
                    s.f64_load(mem(*addr, 3));
                } else {
                    s.i64_load(mem(*addr, 3));
                }
            } else {
                s.i32_const(2).i32_shl().i32_load(mem(*addr, 2));
            }
            s.br(1);
            s.end();
            chosen = arms.len() - 1;
        } else if chosen > 0 {
            let run = &arms[..chosen];
            // $after, then a block for each arm that ends where the arm
            // starts, the first innermost.
            for _ in 0..=chosen {
                s.block(BlockType::Empty);
            }
            let targets = self.choose(s, scrut.ty, run, self.local(*local));
            s.br_table(targets, chosen as u32);
            self.labels.open(chosen as u32 + 1);
            for (i, arm) in run.iter().enumerate() {
                s.end();
                self.labels.close(1);
                if let Some(v) = arm.restore {
                    let ty = self.local_ty(v);
                    s.local_get(self.local(v));
                    self.drop_value(s, ty);
                    s.local_get(self.local(*local));
                    self.dup(s, ty);
                    s.local_set(self.local(v));
                }
                self.put_back(s, arm, *local, scrut.ty, owned);
                body(self, s, &arm.body);
                // Out of the blocks of the arms after this one, and $after.
                s.br((chosen - 1 - i) as u32 + 1);
            }
            s.end(); // $after
            self.labels.close(1);
        }
        // The arms tried in turn. Where they name the variants of an enum,
        // the tag chooses the one to start at (see [`Ctx::first_arms`]): a
        // block for each arm, the first innermost, ends where the arm
        // starts, so an arm that does not match goes on to the next as it
        // does without the table.
        let rest = &arms[chosen..];
        let entered = self.first_arms(rest);
        if let Some((first, other)) = &entered {
            for _ in 0..=rest.len() {
                s.block(BlockType::Empty);
            }
            if self.types.is_word(scrut.ty) {
                s.local_get(self.local(*local)).local_set(self.word + 2);
                self.word_tag(s, scrut.ty);
            } else {
                s.local_get(self.local(*local)).i32_load(mem(0, 2));
            }
            s.br_table(first.iter().copied(), *other);
            self.labels.open(rest.len() as u32 + 1);
        }
        // The tag of a word, worked out once for the arms that are tried.
        let tagged = self.types.is_word(scrut.ty) && rest.iter().all(|a| a.guard.is_none());
        if tagged && entered.is_none() && rest.iter().any(|a| !a.pat.is_irrefutable()) {
            s.local_get(self.local(*local)).local_set(self.word + 2);
            self.word_tag(s, scrut.ty);
            s.local_set(self.word + 1);
        }
        for (i, arm) in rest.iter().enumerate() {
            if entered.is_some() {
                s.end();
                self.labels.close(1);
            } else {
                s.block(BlockType::Empty); // $next
                self.labels.open(1);
            }
            // To `$done`: past `$next`, or the blocks of the arms after
            // this one and the one after them all.
            let done = match entered {
                Some(_) => (rest.len() - i) as u32,
                None => 1,
            };
            if let TPat::Ctor {
                tag: Some(tag),
                fields,
            } = &arm.pat
                && tagged
                && entered.is_none()
                && fields.iter().all(|(p, _)| p.is_irrefutable())
            {
                s.local_get(self.word + 1).i32_const(*tag).i32_ne().br_if(0);
            } else if !arm.pat.is_irrefutable() {
                self.test(s, &arm.pat, *local, &mut Vec::new(), scrut.ty);
                s.i32_eqz().br_if(0);
            }
            // The scrutinee moved here from a variable this arm
            // still reads: give the variable a reference back. It
            // may hold one already, if an earlier arm's guard failed.
            if let Some(v) = arm.restore {
                let ty = self.local_ty(v);
                s.local_get(self.local(v));
                self.drop_value(s, ty);
                s.local_get(self.local(*local));
                self.dup(s, ty);
                s.local_set(self.local(v));
            }
            // Drop specialization: an arm that takes the owned
            // scrutinee apart (with no guard, which could still send
            // it to the next arm) releases it right away.
            // An arm that puts the value back keeps it whole.
            let owned_here = owned && arm.put_back.is_none();
            let special = match &arm.pat {
                TPat::Ctor { tag, fields }
                    if owned_here && arm.guard.is_none() && !self.in_word(scrut.ty, *tag) =>
                {
                    Some((TPat::field_base(*tag), fields))
                }
                _ => None,
            };
            // The object in the word goes to the variable, with the reference.
            let moved = match &arm.pat {
                TPat::Ctor { tag, fields }
                    if owned_here
                        && arm.guard.is_none()
                        && self.step(scrut.ty, *tag, 0) & STEP_HELD != 0
                        && matches!(fields[..], [(TPat::Bind(_), _)]) =>
                {
                    Some((self.step(scrut.ty, *tag, 0), fields))
                }
                _ => None,
            };
            // An arm that binds the whole owned scrutinee to a name (`x =>`,
            // and `for x in xs`) moves it there: a reference more, with the
            // scrutinee holding its own to the end of the `match`, would
            // keep the value shared through the arm, and nothing in it
            // could reuse its memory.
            let whole = match &arm.pat {
                TPat::Bind(l)
                    if owned_here
                        && arm.guard.is_none()
                        && arm.restore.is_none()
                        && self.managed(scrut.ty)
                        && self.vt(scrut.ty).is_some()
                        && self.owners.get(*l as usize) == Some(&true)
                        && !crate::perceus::names(&arm.body, *local) =>
                {
                    Some(*l)
                }
                _ => None,
            };
            match special {
                _ if let Some(l) = whole => {
                    s.local_get(self.local(*local));
                    self.release_local(s, l);
                    s.local_set(self.local(l));
                    self.empty(s, scrut.ty);
                    s.local_set(self.local(*local));
                }
                _ if let Some((step, fields)) = moved => {
                    self.bind_moving(s, step, fields, *local);
                    self.empty(s, scrut.ty);
                    s.local_set(self.local(*local));
                }
                Some((base, fields)) => {
                    let tag = match &arm.pat {
                        TPat::Ctor { tag, .. } => *tag,
                        _ => None,
                    };
                    self.bind_moving(s, self.step(scrut.ty, tag, base), fields, *local)
                }
                None => self.bind(s, &arm.pat, *local, &mut Vec::new(), scrut.ty),
            }
            // An arm that takes nothing of the owned scrutinee lets go of
            // it first: the value it was read from may be given away in the
            // arm (`_ => rewrite(e)` after `match e.kind`), and its parts
            // are then shared no longer.
            if owned_here
                && matches!(arm.pat, TPat::Wild)
                && arm.guard.is_none()
                && arm.restore.is_none()
                && !crate::perceus::names(&arm.body, *local)
            {
                let w = self.local(*local);
                s.local_get(w);
                self.drop_value(s, scrut.ty);
                self.empty(s, scrut.ty);
                s.local_set(w);
            }
            if self.why.is_some() {
                let mut bound = Vec::new();
                crate::why::pattern_binds(&arm.pat, &mut bound);
                for l in bound {
                    self.why_bind_local(s, l, vec![*local], arm.body.span);
                }
            }
            if let Some(g) = &arm.guard {
                self.expr(s, g);
                s.i32_eqz();
                // What the arm bound is let go where its guard fails: the
                // names would keep their references to the end of the
                // function, and the arm that does run would find those
                // parts shared, and copy them.
                let mut held = Vec::new();
                crate::why::pattern_binds(&arm.pat, &mut held);
                held.extend(arm.restore);
                held.retain(|&l| {
                    let ty = self.local_ty(l);
                    self.owners.get(l as usize) == Some(&true) && self.managed(ty)
                });
                if held.is_empty() {
                    s.br_if(0);
                } else {
                    s.if_(BlockType::Empty);
                    for l in held {
                        self.release_local(s, l);
                        self.empty(s, self.local_ty(l));
                        s.local_set(self.local(l));
                    }
                    s.br(1).end();
                }
            }
            self.put_back(s, arm, *local, scrut.ty, owned);
            let token = match (reuse, crate::perceus::reuse_size(self.types, arm, scrut.ty)) {
                (Some(t), Some(_)) => Some(*t),
                _ => None,
            };
            if let Some((base, fields)) = special {
                self.release_scrutinee(s, *local, base, fields, token);
            }
            match (
                reuse,
                crate::perceus::reuse_size(self.types, arm, scrut.ty),
                &arm.pat,
            ) {
                (Some(token), Some(n), TPat::Ctor { tag, fields }) if self.rc.is_some() => {
                    if special.is_none() && !self.in_word(scrut.ty, *tag) {
                        self.take_for_reuse(s, *local, *token, TPat::field_base(*tag), fields);
                    }
                    let inner = Ctx {
                        reuse: Some((*token, n)),
                        ..*self
                    };
                    body(&inner, s, &arm.body);
                    // Not used on this path: free the memory.
                    let token = self.local(*token);
                    s.local_get(token);
                    s.if_(BlockType::Empty);
                    s.local_get(token)
                        .call(self.rc.unwrap().free_index())
                        .i32_const(0)
                        .local_set(token);
                    s.end();
                }
                _ => body(self, s, &arm.body),
            }
            s.br(done);
            if entered.is_none() {
                s.end();
                self.labels.close(1);
            }
        }
        if entered.is_some() {
            s.end();
            self.labels.close(1);
        }
        // The type checker proved the match exhaustive.
        s.unreachable();
        s.end();
        self.labels.close(1);
        self.why_mark(s, branch);
    }

    /// Pushes the value at `path` below the scrutinee in `local`. Every step of
    /// the path except the last loads a pointer.
    fn value(&self, s: &mut InstructionSink<'_>, local: u32, path: &[u32], ty: Ty) {
        s.local_get(self.local(local));
        for (k, step) in path.iter().enumerate() {
            let offset = step & !STEPS;
            if step & STEP_FLOAT != 0 {
                s.i64_const(WORD_FLOAT).i64_sub().f64_reinterpret_i64();
                continue;
            }
            if step & STEP_HELD != 0 {
                s.i32_wrap_i64();
                continue;
            }
            if step & STEP_INT != 0 {
                let w = self.word + 2;
                s.local_tee(w).i64_const(WORD_INT).i64_ge_u();
                s.if_(BlockType::Result(ValType::I64));
                s.local_get(w)
                    .i64_const(13)
                    .i64_shl()
                    .i64_const(13)
                    .i64_shr_s();
                s.else_();
                s.local_get(w).i32_wrap_i64().i64_load(mem(offset, 3));
                s.end();
                continue;
            }
            if step & STEP_CELL != 0 {
                s.i32_wrap_i64();
            }
            match path.get(k + 1) {
                // What holds the next field is a word.
                Some(n) if n & STEPS != 0 => {
                    s.i64_load(mem(offset, 3));
                }
                Some(_) => {
                    s.i32_load(mem(offset, 2));
                }
                None => self.load(s, ty, offset),
            }
        }
    }

    /// For a `match` on an enum with [`LOOKUP_ARMS`] arms that name a variant
    /// (with fewer, trying them in turn is as fast: 12 million values drawn
    /// at random among 16 variants take 177 ms in turn and 181 by the table,
    /// among 32 197 and 190, among 64 233 and 185): for
    /// each tag, the first of `arms` that a value with it can take (one
    /// that names its variant, or one that names none), which is where
    /// trying them in turn starts for it; `arms.len()` where there is none.
    /// The tags go up to the largest an arm names: with it comes the arm
    /// for the tags past that, the first that names no variant.
    fn first_arms(&self, arms: &[TArm]) -> Option<(Vec<u32>, u32)> {
        let tag_of = |a: &TArm| match &a.pat {
            TPat::Ctor { tag: Some(t), .. } => Some(*t as usize),
            _ => None,
        };
        if self.why.is_some() || arms.iter().filter(|a| tag_of(a).is_some()).count() < LOOKUP_ARMS {
            return None;
        }
        let first = |tag: usize| {
            arms.iter()
                .position(|a| tag_of(a).is_none_or(|t| t == tag))
                .unwrap_or(arms.len()) as u32
        };
        let named = arms.iter().filter_map(tag_of).max()?;
        Some(((0..=named).map(first).collect(), first(usize::MAX)))
    }

    /// How many of the first arms of a `match` are looked up rather than
    /// tried in turn: those that are literals with no guard, when there are
    /// [`LOOKUP_ARMS`] of them.
    fn chosen_arms(&self, scrut: Ty, arms: &[TArm]) -> usize {
        if self.why.is_some() {
            return 0;
        }
        let literal = |p: &TPat| match p {
            TPat::Str(_) => scrut == Types::STRING,
            TPat::Int(_) => scrut == Types::INT,
            TPat::Char(_) => scrut == Types::CHAR,
            _ => false,
        };
        let run = arms
            .iter()
            .take_while(|a| literal(&a.pat) && a.guard.is_none())
            .count();
        if run >= LOOKUP_ARMS { run } else { 0 }
    }

    /// Pushes what a `br_table` takes to choose among `run`, the literal
    /// arms that [`Ctx::chosen_arms`] found, for the scrutinee in `local`,
    /// and gives the table: for each number pushed, the arm (`run.len()`
    /// for none of them, which is also what a number past the table means).
    ///
    /// Strings are looked up by [`Ctx::str_choose`]. Numbers and characters
    /// that lie close together are the table's own index, less the smallest;
    /// others are found by halving. The first of two equal literals is the
    /// one chosen, as the first arm that matches is the one taken.
    fn choose(&self, s: &mut InstructionSink<'_>, scrut: Ty, run: &[TArm], local: u32) -> Vec<u32> {
        let none = run.len() as u32;
        let each: Vec<u32> = (0..none).collect();
        if scrut == Types::STRING {
            let names: Vec<&str> = run
                .iter()
                .map(|a| match &a.pat {
                    TPat::Str(text) => text.as_str(),
                    _ => unreachable!("a string pattern"),
                })
                .collect();
            self.str_choose(s, &names, &|s| {
                s.local_get(local);
            });
            return each;
        }
        // An `Int` is an i64 and a `Char` an i32.
        let wide = scrut == Types::INT;
        let mut values: Vec<(i64, u32)> = Vec::new();
        for (i, arm) in run.iter().enumerate() {
            let v = match &arm.pat {
                TPat::Int(n) => *n,
                TPat::Char(c) => *c as i64,
                _ => unreachable!("a number or a character"),
            };
            if !values.iter().any(|(seen, _)| *seen == v) {
                values.push((v, i as u32));
            }
        }
        values.sort_unstable();
        let (min, max) = (values[0].0, values[values.len() - 1].0);
        // The values from the smallest to the largest, as many as a table
        // of twice the arms holds: the table is indexed by the value.
        let span = max.wrapping_sub(min) as u64;
        if span < 2 * values.len() as u64 + 8 {
            let span = span as u32 + 1;
            let offset = |s: &mut InstructionSink<'_>| {
                s.local_get(local);
                if wide {
                    s.i64_const(min).i64_sub();
                } else {
                    s.i32_const(min as i32).i32_sub();
                }
            };
            offset(s);
            if wide {
                // Past the table whatever its upper half says.
                s.i64_const(span as i64)
                    .i64_lt_u()
                    .if_(BlockType::Result(ValType::I32));
                offset(s);
                s.i32_wrap_i64().else_().i32_const(span as i32).end();
            }
            let mut table = vec![none; span as usize];
            for (v, i) in &values {
                table[v.wrapping_sub(min) as usize] = *i;
            }
            return table;
        }
        search(
            s,
            &values,
            none as i32,
            &|s, (v, _)| {
                s.local_get(local);
                if wide {
                    s.i64_const(*v).i64_eq();
                } else {
                    s.i32_const(*v as i32).i32_eq();
                }
            },
            &|s, (v, _)| {
                s.local_get(local);
                if wide {
                    s.i64_const(*v).i64_lt_s();
                } else {
                    s.i32_const(*v as i32).i32_lt_s();
                }
            },
            &|s, (_, i)| {
                s.i32_const(*i as i32);
            },
        );
        each
    }

    /// Pushes the index in `names` of the string that `push` pushes (each
    /// time it is called), or `names.len()` if it is none of them; the first
    /// of two equal names is the one found, as the first arm that matches
    /// is the one taken.
    ///
    /// A search, not a try of each name: by the length, then among the
    /// names of that length by a key, the number that a load of the first
    /// eight bytes gives (of all of them, for a shorter name), each by
    /// halving. Names longer than eight bytes with the same key are then
    /// compared whole, in turn. So a `match` on names costs by the logarithm
    /// of the number of its arms.
    fn str_choose(
        &self,
        s: &mut InstructionSink<'_>,
        names: &[&str],
        push: &dyn Fn(&mut InstructionSink<'_>),
    ) {
        let none = names.len() as i32;
        // For each length, for each key, the names with their indexes.
        type Keyed<'n> = Vec<(u64, Vec<(usize, &'n str)>)>;
        let mut by_len: Vec<(usize, Keyed<'_>)> = Vec::new();
        let mut seen = HashSet::new();
        for (i, name) in names.iter().enumerate() {
            if !seen.insert(*name) {
                continue;
            }
            let (len, key) = (name.len(), str_key(name.as_bytes()));
            let at = match by_len.binary_search_by_key(&len, |g| g.0) {
                Ok(at) => at,
                Err(at) => {
                    by_len.insert(at, (len, Vec::new()));
                    at
                }
            };
            let keys = &mut by_len[at].1;
            match keys.binary_search_by_key(&key, |k| k.0) {
                Ok(at) => keys[at].1.push((i, name)),
                Err(at) => keys.insert(at, (key, vec![(i, name)])),
            }
        }
        let result = BlockType::Result(ValType::I32);
        // The key of the string, for a name of `len` bytes: an i32 up to
        // four bytes, an i64 past them.
        let key = |s: &mut InstructionSink<'_>, len: usize| {
            let at = |off: usize| mem(STR_BYTES + off as u32, 0);
            push(s);
            match len {
                1 => {
                    s.i32_load8_u(at(0));
                }
                2 => {
                    s.i32_load16_u(at(0));
                }
                3 => {
                    s.i32_load16_u(at(0));
                    push(s);
                    s.i32_load8_u(at(2)).i32_const(16).i32_shl().i32_or();
                }
                4 => {
                    s.i32_load(at(0));
                }
                5..=7 => {
                    s.i64_load32_u(at(0));
                    push(s);
                    s.i64_load32_u(at(len - 4)).i64_const(32).i64_shl().i64_or();
                }
                _ => {
                    s.i64_load(at(0));
                }
            }
        };
        let compare = |s: &mut InstructionSink<'_>, len: usize, with: u64, less: bool| {
            key(s, len);
            match (len <= 4, less) {
                (true, false) => s.i32_const(with as i32).i32_eq(),
                (true, true) => s.i32_const(with as i32).i32_lt_u(),
                (false, false) => s.i64_const(with as i64).i64_eq(),
                (false, true) => s.i64_const(with as i64).i64_lt_u(),
            };
        };
        // The names with one key: the one there is, or for longer names
        // each compared whole.
        let leaf = |s: &mut InstructionSink<'_>, len: usize, same: &[(usize, &str)]| {
            if len <= 8 {
                s.i32_const(same[0].0 as i32);
                return;
            }
            for (i, name) in same {
                push(s);
                s.i32_const(self.strings.addr(name) as i32)
                    .call(self.str_base + STR_EQ)
                    .if_(result)
                    .i32_const(*i as i32)
                    .else_();
            }
            s.i32_const(none);
            for _ in same {
                s.end();
            }
        };
        let length = |s: &mut InstructionSink<'_>| {
            push(s);
            s.i32_load(mem(STR_LEN, 2));
        };
        search(
            s,
            &by_len,
            none,
            &|s, (len, _)| {
                length(s);
                s.i32_const(*len as i32).i32_eq();
            },
            &|s, (len, _)| {
                length(s);
                s.i32_const(*len as i32).i32_lt_u();
            },
            &|s, (len, keys)| {
                if *len == 0 {
                    return leaf(s, 0, &keys[0].1);
                }
                search(
                    s,
                    keys,
                    none,
                    &|s, (k, _)| compare(s, *len, *k, false),
                    &|s, (k, _)| compare(s, *len, *k, true),
                    &|s, (_, same)| leaf(s, *len, same),
                );
            },
        );
    }

    /// Pushes an i32 that is 1 if the string that `push` pushes (each time
    /// it is called, with nothing in between that could change it) is `text`.
    ///
    /// The length is compared first, without a call: most arms of a match
    /// on names fail there. Then the bytes: up to eight are one or two loads
    /// compared with constants, and more are the helper's to compare.
    fn str_is(
        &self,
        s: &mut InstructionSink<'_>,
        text: &str,
        push: &dyn Fn(&mut InstructionSink<'_>),
    ) {
        let bytes = text.as_bytes();
        push(s);
        s.i32_load(mem(STR_LEN, 2))
            .i32_const(bytes.len() as i32)
            .i32_eq();
        if bytes.is_empty() {
            return;
        }
        s.if_(BlockType::Result(ValType::I32));
        push(s);
        // `n` bytes at `at`, as the number a little-endian load of them
        // gives.
        let word = |at: usize, n: usize| {
            bytes[at..at + n]
                .iter()
                .rev()
                .fold(0u64, |acc, b| acc << 8 | *b as u64)
        };
        let at = |off: usize| mem(STR_BYTES + off as u32, 0);
        match bytes.len() {
            1 => {
                s.i32_load8_u(at(0)).i32_const(word(0, 1) as i32).i32_eq();
            }
            2 => {
                s.i32_load16_u(at(0)).i32_const(word(0, 2) as i32).i32_eq();
            }
            3 => {
                s.i32_load16_u(at(0)).i32_const(word(0, 2) as i32).i32_xor();
                push(s);
                s.i32_load8_u(at(2)).i32_const(word(2, 1) as i32).i32_xor();
                s.i32_or().i32_eqz();
            }
            4 => {
                s.i32_load(at(0)).i32_const(word(0, 4) as i32).i32_eq();
            }
            n @ 5..=7 => {
                // Two loads of four bytes that overlap in the middle.
                s.i32_load(at(0)).i32_const(word(0, 4) as i32).i32_xor();
                push(s);
                s.i32_load(at(n - 4))
                    .i32_const(word(n - 4, 4) as i32)
                    .i32_xor();
                s.i32_or().i32_eqz();
            }
            8 => {
                s.i64_load(at(0)).i64_const(word(0, 8) as i64).i64_eq();
            }
            _ => {
                s.i32_const(self.strings.addr(text) as i32)
                    .call(self.str_base + STR_EQ);
            }
        }
        s.else_().i32_const(0).end();
    }

    /// Pushes an i32 that is 1 if the value at `path` matches `pat`.
    fn test(
        &self,
        s: &mut InstructionSink<'_>,
        pat: &TPat,
        local: u32,
        path: &mut Vec<u32>,
        ty: Ty,
    ) {
        match pat {
            TPat::Wild | TPat::Bind(_) => {
                s.i32_const(1);
            }
            TPat::Int(n) => {
                self.value(s, local, path, ty);
                s.i64_const(*n).i64_eq();
            }
            TPat::Char(c) => {
                self.value(s, local, path, ty);
                s.i32_const(*c as i32).i32_eq();
            }
            TPat::Str(text) => {
                self.str_is(s, text, &|s| self.value(s, local, path, ty));
            }
            TPat::Bool(b) => {
                self.value(s, local, path, ty);
                if !b {
                    s.i32_eqz();
                }
            }
            TPat::Ctor { tag, fields } => {
                match tag {
                    Some(tag) => {
                        self.value(s, local, path, ty);
                        if self.types.is_word(ty) {
                            s.local_set(self.word + 2);
                            self.word_tag(s, ty);
                            s.i32_const(*tag).i32_eq();
                        } else {
                            s.i32_load(mem(0, 2)).i32_const(*tag).i32_eq();
                        }
                    }
                    // A struct: only its fields can fail to match.
                    None => {
                        s.i32_const(1);
                    }
                }
                let base = self.step(ty, *tag, TPat::field_base(*tag));
                for (i, (sub, fty)) in fields.iter().enumerate() {
                    if sub.is_irrefutable() {
                        continue;
                    }
                    // Only look inside the fields once the tag is known to match.
                    s.if_(BlockType::Result(ValType::I32));
                    path.push(self.part_place(ty, base, fields, i));
                    self.test(s, sub, local, path, *fty);
                    path.pop();
                    s.else_().i32_const(0).end();
                }
            }
        }
    }

    /// Stores the values bound by `pat` (which is known to match) into their locals.
    fn bind(
        &self,
        s: &mut InstructionSink<'_>,
        pat: &TPat,
        local: u32,
        path: &mut Vec<u32>,
        ty: Ty,
    ) {
        match pat {
            TPat::Bind(l) => {
                if self.vt(ty).is_some() {
                    self.value(s, local, path, ty);
                    // A borrowed binding holds a part of a borrowed value.
                    if self.owners.get(*l as usize) == Some(&true) {
                        if !path.is_empty() {
                            let held = self.local_ty(local);
                            self.through(s, true, &|s| self.address(s, self.local(local), held));
                        }
                        self.dup(s, ty);
                    }
                    self.release_local(s, *l);
                    s.local_set(self.local(*l));
                }
            }
            TPat::Ctor { tag, fields } => {
                let base = self.step(ty, *tag, TPat::field_base(*tag));
                for (i, (sub, fty)) in fields.iter().enumerate() {
                    path.push(self.part_place(ty, base, fields, i));
                    self.bind(s, sub, local, path, *fty);
                    path.pop();
                }
            }
            TPat::Wild | TPat::Int(_) | TPat::Char(_) | TPat::Bool(_) | TPat::Str(_) => {}
        }
    }
}

/// The builtins `e` calls, added to `used`.
fn builtins_used(e: &TExpr, used: &mut BTreeSet<Builtin>) {
    if let TExprKind::Call(Callee::Builtin(b), _) = &e.kind {
        used.insert(*b);
    }
    for_each_child_ref(e, &mut |c| builtins_used(c, used));
}

/// Whether `e` reads the debug switch.
/// The mutation sites in `e` (`?mutant(k)`).
fn mutant_sites(e: &TExpr, out: &mut Vec<u32>) {
    if let TExprKind::Mutant(k) = e.kind {
        out.push(k);
    }
    crate::typeck::for_each_child_ref(e, &mut |c| mutant_sites(c, out));
}

fn reads_debug(e: &TExpr) -> bool {
    let mut found = matches!(e.kind, TExprKind::DebugOutput);
    crate::typeck::for_each_child_ref(e, &mut |c| found = found || reads_debug(c));
    found
}

/// Whether `e` says `run case`.
fn runs_a_case(e: &TExpr) -> bool {
    let mut found = matches!(e.kind, TExprKind::CaseRun { .. });
    crate::typeck::for_each_child_ref(e, &mut |c| found = found || runs_a_case(c));
    found
}

/// What `run case` calls (see [`Options::plain_cases`]).
#[derive(Clone, Copy)]
enum CaseRun<'a> {
    /// The import `ayu:test.run_case`.
    Host(u32),
    /// The case's function, by (test, case): its place in the program's.
    Direct(&'a HashMap<(u32, u32), u32>),
}

/// The globals that hold the value of `run case(v)` while the case runs:
/// one for each Wasm type a case's value has, and its index.
#[derive(Default)]
struct CaseCells(Vec<(ValType, u32)>);

impl CaseCells {
    fn new<'f>(types: &Types, funcs: impl Iterator<Item = &'f TFunc>, first: u32) -> Self {
        fn walk(types: &Types, e: &TExpr, out: &mut Vec<ValType>) {
            if let TExprKind::CaseValue = e.kind
                && let Some(v) = val_type(types, e.ty)
                && !out.contains(&v)
            {
                out.push(v);
            }
            crate::typeck::for_each_child_ref(e, &mut |c| walk(types, c, out));
        }
        let mut found = Vec::new();
        for f in funcs {
            walk(types, &f.body, &mut found);
        }
        Self(found.into_iter().zip(first..).collect())
    }

    /// The global for a value of type `ty`, if it has a Wasm type.
    fn of(&self, types: &Types, ty: Ty) -> Option<u32> {
        let v = val_type(types, ty)?;
        self.0.iter().find(|(w, _)| *w == v).map(|(_, g)| *g)
    }
}

/// Whether `f` reads the task's log level (`log_level()`).
fn reads_log_level(f: &TFunc) -> bool {
    fn reads(e: &TExpr) -> bool {
        let mut found = matches!(e.kind, TExprKind::LogLevel);
        crate::typeck::for_each_child_ref(e, &mut |c| found = found || reads(c));
        found
    }
    reads(&f.body)
}

/// Whether `f` reads the run's hash seed (`hash_seed()`), in its body or
/// its contracts.
fn reads_hash_seed(f: &TFunc) -> bool {
    fn reads(e: &TExpr) -> bool {
        let mut found = matches!(e.kind, TExprKind::HashSeed);
        crate::typeck::for_each_child_ref(e, &mut |c| found = found || reads(c));
        found
    }
    reads(&f.body) || f.requires.iter().chain(&f.ensures).any(|(_, c)| reads(c))
}

/// Calls `f` with the type of every closure called in `e`.
fn collect_closure_calls(e: &TExpr, f: &mut dyn FnMut(Ty)) {
    if let TExprKind::CallClosure { callee, .. } = &e.kind {
        f(callee.ty);
    }
    for_each_child_ref(e, &mut |c| collect_closure_calls(c, f));
}

/// A `match` on an `Int` or a `Char` that is a table of values: every arm
/// but the last is a literal with no guard whose value is a constant, the
/// last takes whatever is left, and the literals lie close together. The
/// value is then read from the table at the scrutinee less the smallest
/// literal, with no branch among the arms.
struct ValueTable {
    min: i64,
    /// The values from `min` up, as the bits stored: where no arm names a
    /// number between two that are named, the last arm's constant.
    values: Vec<u64>,
    /// Whether a value is 8 bytes (`Int`, `Float`) or 4 (`Char`, `Bool`).
    eight: bool,
}

impl ValueTable {
    /// The fewest literal arms a table is made for.
    const ARMS: usize = 4;

    fn of(e: &TExpr) -> Option<ValueTable> {
        let TExprKind::Match { scrut, arms, .. } = &e.kind else {
            return None;
        };
        let constant = |b: &TExpr| -> Option<u64> {
            if b.ty != e.ty {
                return None;
            }
            match &b.kind {
                TExprKind::Int(n) if e.ty == Types::INT => Some(*n as u64),
                TExprKind::Float(f) if e.ty == Types::FLOAT => Some(f.to_bits()),
                TExprKind::Char(c) if e.ty == Types::CHAR => Some(*c as u64),
                TExprKind::Bool(b) if e.ty == Types::BOOL => Some(*b as u64),
                // `-1` is the negation of a literal.
                TExprKind::Unary(UnOp::Neg, x) => match x.kind {
                    TExprKind::Int(n) if e.ty == Types::INT => Some(n.wrapping_neg() as u64),
                    TExprKind::Float(f) if e.ty == Types::FLOAT => Some((-f).to_bits()),
                    _ => None,
                },
                _ => None,
            }
        };
        let (last, literals) = arms.split_last()?;
        if literals.len() < Self::ARMS || !last.pat.is_irrefutable() || last.guard.is_some() {
            return None;
        }
        let mut named: Vec<(i64, u64)> = Vec::new();
        for arm in literals {
            let key = match arm.pat {
                TPat::Int(n) if scrut.ty == Types::INT => n,
                TPat::Char(c) if scrut.ty == Types::CHAR => c as i64,
                _ => return None,
            };
            if arm.guard.is_some() || arm.restore.is_some() || arm.put_back.is_some() {
                return None;
            }
            let value = constant(&arm.body)?;
            // The first of two arms for one number is the one taken.
            if !named.iter().any(|(k, _)| *k == key) {
                named.push((key, value));
            }
        }
        let min = named.iter().map(|(k, _)| *k).min()?;
        let max = named.iter().map(|(k, _)| *k).max()?;
        let span = max.wrapping_sub(min) as u64;
        if span >= 2 * named.len() as u64 + 8 {
            return None;
        }
        let span = span as usize + 1;
        // Numbers between that no arm names take the last arm, which must
        // then be a constant too.
        let fill = match constant(&last.body) {
            Some(v) => v,
            None if span == named.len() => 0,
            None => return None,
        };
        let mut values = vec![fill; span];
        for (k, v) in named {
            values[k.wrapping_sub(min) as usize] = v;
        }
        Some(ValueTable {
            min,
            values,
            eight: e.ty == Types::INT || e.ty == Types::FLOAT,
        })
    }
}

/// The string literals of a program, laid out in a data segment.
struct Strings {
    /// Whether the program uses strings at all; then the helpers are emitted.
    used: bool,
    addrs: HashMap<String, u32>,
    /// Constructors without fields (`Nil`, `None`), by tag, or `None` for a
    /// struct without fields: one static object each, whatever the type, as
    /// such a value is only its tag. So building one allocates nothing.
    nullary: HashMap<Option<i32>, u32>,
    /// The empty array, whatever its elements: a static object without room,
    /// so that the first `push` makes the array.
    no_items: u32,
    /// Closures without captured values, by function: one static object
    /// each, as such a value is only its function. So making one allocates
    /// nothing, and dropping it frees nothing.
    closures: HashMap<usize, u32>,
    /// The tables of the matches that are one (see [`ValueTable`]), by the
    /// address of the `match`.
    tables: HashMap<usize, u32>,
    /// The segment, placed at [`STATIC_START`].
    data: Vec<u8>,
    /// The address of the first mock slot (see `MockOp`), 4 bytes each.
    mocks: u32,
    heap_start: i32,
    /// For `try_join`: the address of a table of the texts that describe
    /// failures (`failure_text`), indexed by site id; entry 0 is a general one.
    failures: Option<u32>,
    /// The number of sites in that table.
    failure_count: u32,
    /// The address of the time zones the program carries (`tz_data()`).
    zones: Option<u32>,
    /// The arrays, structs and constructors that constants are made of,
    /// laid out as static objects: by the address of the expression that
    /// would build one, the object's.
    statics: HashMap<usize, u32>,
    word_cells: HashMap<(i32, i64), u32>,
}

/// A value of a constant worked out at compile time: what goes in a slot.
#[derive(Clone, Copy)]
enum StaticValue {
    I32(u32),
    I64(i64),
    F32(f32),
    F64(f64),
    /// A value of type `()`, which takes no slot.
    Unit,
}

impl StaticValue {
    fn bytes(self, out: &mut Vec<u8>, width: usize) {
        let mut b = match self {
            StaticValue::I32(v) => v.to_le_bytes().to_vec(),
            StaticValue::I64(v) => v.to_le_bytes().to_vec(),
            StaticValue::F32(v) => v.to_le_bytes().to_vec(),
            StaticValue::F64(v) => v.to_le_bytes().to_vec(),
            StaticValue::Unit => Vec::new(),
        };
        b.resize(width, 0);
        out.extend_from_slice(&b);
    }
}

/// Lays out the values of constants as static objects: a string is its
/// literal's, and an array, a struct or a constructor whose parts are
/// literals or such values is written to the data segment with a negative
/// count, as a string literal is, so reading it allocates nothing and
/// nothing ever frees it. A value with any other part (an operator, a call
/// of anything but a constant) is left to be built when it is read.
struct StaticLayout<'a> {
    program: &'a TProgram,
    addrs: &'a HashMap<String, u32>,
    nullary: &'a HashMap<Option<i32>, u32>,
    data: &'a mut Vec<u8>,
    /// The values of the constants laid out so far, by function (`None`
    /// while one is being worked out, or when it cannot be).
    funcs: HashMap<usize, Option<StaticValue>>,
    exprs: &'a mut HashMap<usize, u32>,
}

impl StaticLayout<'_> {
    /// Lays out the cells that `e` makes for variants of a word (see
    /// [`crate::types::Word`]) whose field is a `Bool`, a `Char` or an `Int`
    /// literal: `cells` has those there are, by tag and field.
    fn word_cells(&mut self, e: &TExpr, cells: &mut HashMap<(i32, i64), u32>) {
        let types = &self.program.types;
        if let TExprKind::Alloc {
            tag: Some(tag),
            fields,
            ..
        } = &e.kind
            && let [x] = &fields[..]
            && let Some(w) = types.word(e.ty)
            && *tag != w.int
            && *tag != w.float
        {
            let literal = match x.kind {
                TExprKind::Bool(b) => Some(b as i64),
                TExprKind::Char(c) => Some(c as i64),
                TExprKind::Int(n) => Some(n),
                _ => None,
            };
            let mut address = |n: i64| {
                *cells.entry((*tag, n)).or_insert_with(|| {
                    let mut object = Vec::new();
                    StaticValue::I32(*tag as u32).bytes(&mut object, ENUM_HEADER as usize);
                    StaticValue::I64(n).bytes(&mut object, SLOT as usize);
                    self.static_object(object)
                })
            };
            if let Some(n) = literal {
                let at = address(n);
                self.exprs.insert(e as *const TExpr as usize, at);
            } else if x.ty == Types::BOOL {
                address(0);
                address(1);
            }
        }
        crate::typeck::for_each_child_ref(e, &mut |c| self.word_cells(c, cells));
    }

    /// The value of constant `i`, laid out if it is not yet.
    fn func(&mut self, i: usize) -> Option<StaticValue> {
        if let Some(v) = self.funcs.get(&i) {
            return *v;
        }
        self.funcs.insert(i, None);
        let f = &self.program.funcs[i];
        let v = if f.constant && f.params.is_empty() {
            self.value(&f.body)
        } else {
            None
        };
        self.funcs.insert(i, v);
        v
    }

    fn value(&mut self, e: &TExpr) -> Option<StaticValue> {
        let types = &self.program.types;
        let vt = val_type(types, e.ty);
        Some(match &e.kind {
            TExprKind::Block(xs, Some(x)) if xs.is_empty() => self.value(x)?,
            TExprKind::Unit => StaticValue::Unit,
            TExprKind::Int(v) => match vt? {
                ValType::I64 => StaticValue::I64(*v),
                ValType::I32 => StaticValue::I32(*v as u32),
                _ => return None,
            },
            TExprKind::Bool(b) if vt == Some(ValType::I32) => StaticValue::I32(*b as u32),
            TExprKind::Char(c) if vt == Some(ValType::I32) => StaticValue::I32(*c),
            TExprKind::Float(v) => match vt? {
                ValType::F64 => StaticValue::F64(*v),
                ValType::F32 => StaticValue::F32(*v as f32),
                _ => return None,
            },
            TExprKind::Str(t) => StaticValue::I32(*self.addrs.get(t)?),
            TExprKind::Call(Callee::Func(g), args) if args.is_empty() => self.func(*g)?,
            // Arithmetic on `Int`s, worked out as it is when it runs; one
            // that fails (an overflow, a division by zero) is left to fail
            // there.
            TExprKind::Unary(crate::ast::UnOp::Neg, x) if e.ty == Types::INT => {
                let StaticValue::I64(v) = self.value(x)? else {
                    return None;
                };
                StaticValue::I64(v.checked_neg()?)
            }
            TExprKind::Unary(crate::ast::UnOp::Neg, x) if e.ty == Types::FLOAT => {
                let StaticValue::F64(v) = self.value(x)? else {
                    return None;
                };
                StaticValue::F64(-v)
            }
            TExprKind::Unary(crate::ast::UnOp::Not, x) if e.ty == Types::BOOL => {
                let StaticValue::I32(v) = self.value(x)? else {
                    return None;
                };
                StaticValue::I32((v == 0) as u32)
            }
            TExprKind::Binary(op, l, r) if e.ty == Types::INT && l.ty == Types::INT => {
                let (StaticValue::I64(a), StaticValue::I64(b)) = (self.value(l)?, self.value(r)?)
                else {
                    return None;
                };
                use crate::ast::BinOp;
                StaticValue::I64(match op {
                    BinOp::Add => a.checked_add(b)?,
                    BinOp::Sub => a.checked_sub(b)?,
                    BinOp::Mul => a.checked_mul(b)?,
                    BinOp::Div => a.checked_div(b)?,
                    BinOp::Rem => a.checked_rem(b)?,
                    _ => return None,
                })
            }
            TExprKind::Alloc { tag, fields, .. } if fields.is_empty() => {
                let at = *self.nullary.get(tag)?;
                if types.is_word(e.ty) {
                    StaticValue::I64(at as i64)
                } else {
                    StaticValue::I32(at)
                }
            }
            // A number that a word holds is worked out where it is read.
            TExprKind::Alloc {
                tag: Some(tag),
                fields,
                ..
            } if let Some(w) = types.word(e.ty)
                && (*tag == w.int || *tag == w.float) =>
            {
                match self.value(&fields[0])? {
                    StaticValue::I64(v) if (v << 13) >> 13 == v => StaticValue::I64(v | WORD_INT),
                    StaticValue::F64(v) => {
                        let bits = if v.is_nan() {
                            WORD_NAN
                        } else {
                            v.to_bits() as i64
                        };
                        StaticValue::I64(bits.wrapping_add(WORD_FLOAT))
                    }
                    _ => return None,
                }
            }
            TExprKind::Alloc {
                tag: Some(tag),
                fields,
                ..
            } if let Some(high) = types.word(e.ty).and_then(|w| w.high(*tag)) => {
                match self.value(&fields[0])? {
                    StaticValue::I32(at) => StaticValue::I64((high as i64) << 32 | at as i64),
                    _ => return None,
                }
            }
            TExprKind::Alloc { tag, fields, .. } => {
                let mut parts = Vec::with_capacity(fields.len());
                for x in fields {
                    parts.push((self.value(x)?, x.ty));
                }
                let mut object = Vec::new();
                let tys = || fields.iter().map(|x| x.ty);
                let beside = tag.and_then(|_| crate::layout::beside_tag(types, e.ty, tys()));
                if let Some(tag) = tag {
                    let tag = StaticValue::I32(*tag as u32);
                    match beside {
                        Some(i) => {
                            tag.bytes(&mut object, BESIDE_TAG as usize);
                            parts.remove(i).0.bytes(&mut object, BESIDE_TAG as usize);
                        }
                        None => tag.bytes(&mut object, ENUM_HEADER as usize),
                    }
                }
                for (v, _) in parts {
                    v.bytes(&mut object, SLOT as usize);
                }
                let at = self.object(e, object);
                if types.is_word(e.ty) {
                    StaticValue::I64(at as i64)
                } else {
                    StaticValue::I32(at)
                }
            }
            TExprKind::ArrayOp(ArrayOp::New, args, _) => {
                let [count, items @ ..] = &args[..] else {
                    return None;
                };
                if !matches!(count.kind, TExprKind::Int(n) if n == items.len() as i64) {
                    return None;
                }
                let (elem, slot) = match types.kind(e.ty) {
                    TyKind::Adt(a, _) if *a == BYTES => (Types::INT, Slot::One),
                    TyKind::Adt(_, xs) if xs[0] == Types::BOOL => (xs[0], Slot::One),
                    TyKind::Adt(_, xs) if xs[0] == Types::FLOAT32 => (xs[0], Slot::Four),
                    TyKind::Adt(_, xs) => (xs[0], Slot::Eight),
                    _ => return None,
                };
                let mut parts = Vec::with_capacity(items.len());
                for x in items {
                    parts.push(self.value(x)?);
                }
                let mut object = Vec::new();
                object.extend_from_slice(&(items.len() as u32).to_le_bytes());
                object.extend_from_slice(&(items.len() as u32).to_le_bytes());
                for v in parts {
                    match (slot, v) {
                        (Slot::One, StaticValue::I64(b)) => object.push(b as u8),
                        (Slot::One, StaticValue::I32(b)) => object.push(b as u8),
                        (Slot::Four, v @ StaticValue::F32(_)) => v.bytes(&mut object, 4),
                        (Slot::Eight, v) if val_type(types, elem).is_some() => {
                            v.bytes(&mut object, SLOT as usize)
                        }
                        _ => return None,
                    }
                }
                StaticValue::I32(self.object(e, object))
            }
            _ => return None,
        })
    }

    /// Writes `object` as a static one, built by `e`: its size, a negative
    /// count, then the object. Its address.
    fn object(&mut self, e: &TExpr, object: Vec<u8>) -> u32 {
        let at = self.static_object(object);
        self.exprs.insert(e as *const TExpr as usize, at);
        at
    }

    fn static_object(&mut self, object: Vec<u8>) -> u32 {
        let size = object.len().max(8).next_multiple_of(8);
        self.data.extend_from_slice(&(size as u32).to_le_bytes());
        self.data.extend_from_slice(&(-1i32).to_le_bytes());
        let at = STATIC_START + self.data.len() as u32;
        self.data.extend_from_slice(&object);
        self.data.resize(self.data.len() + size - object.len(), 0);
        at
    }
}

impl Strings {
    fn collect(
        program: &TProgram,
        live: &[bool],
        idle: &HashSet<u32>,
        zones: Option<&[u8]>,
    ) -> Strings {
        let mut texts: Vec<String> = Vec::new();
        let mut used = false;
        let mut tags: std::collections::BTreeSet<Option<i32>> = Default::default();
        let mut matches: Vec<(usize, ValueTable)> = Vec::new();
        fn tables(e: &TExpr, out: &mut Vec<(usize, ValueTable)>) {
            if let Some(t) = ValueTable::of(e) {
                out.push((e as *const TExpr as usize, t));
            }
            crate::typeck::for_each_child_ref(e, &mut |c| tables(c, out));
        }
        let mut bare: std::collections::BTreeSet<usize> = Default::default();
        fn walk(
            e: &TExpr,
            texts: &mut Vec<String>,
            used: &mut bool,
            tags: &mut std::collections::BTreeSet<Option<i32>>,
            bare: &mut std::collections::BTreeSet<usize>,
        ) {
            if e.ty == Types::STRING {
                *used = true;
            }
            if let TExprKind::Match { arms, .. } = &e.kind {
                fn pat(p: &TPat, texts: &mut Vec<String>, used: &mut bool) {
                    match p {
                        TPat::Str(t) => {
                            texts.push(t.clone());
                            *used = true;
                        }
                        TPat::Ctor { fields, .. } => {
                            fields.iter().for_each(|(p, _)| pat(p, texts, used))
                        }
                        _ => {}
                    }
                }
                arms.iter().for_each(|a| pat(&a.pat, texts, used));
            }
            match &e.kind {
                TExprKind::Str(t) => texts.push(t.clone()),
                TExprKind::Alloc { tag, fields, .. } if fields.is_empty() => {
                    tags.insert(*tag);
                }
                TExprKind::List { nil, .. } => {
                    tags.insert(Some(*nil));
                }
                TExprKind::MakeClosure { func, captures, .. } if captures.is_empty() => {
                    bare.insert(*func);
                }
                TExprKind::ToStr(x) if x.ty == Types::BOOL => {
                    texts.push("true".into());
                    texts.push("false".into());
                }
                _ => {}
            }
            crate::typeck::for_each_child_ref(e, &mut |c| walk(c, texts, used, tags, bare));
        }
        // Only the functions compiled: a function nothing calls has a body
        // that is never run, and its texts would only make the module larger.
        let live_funcs = || {
            program
                .funcs
                .iter()
                .zip(live)
                .filter(|(_, l)| **l)
                .map(|(f, _)| f)
        };
        for f in live_funcs() {
            // A call that returns a `None` without its cell puts this one
            // in its place.
            let variants =
                unboxed_variants(&program.types, &program.adts, program.provenance, f.ret);
            for (tag, fields) in variants.iter().flatten().enumerate() {
                if fields.is_empty() {
                    tags.insert(Some(tag as i32));
                }
            }
            walk(&f.body, &mut texts, &mut used, &mut tags, &mut bare);
            tables(&f.body, &mut matches);
            for (_, c) in f.requires.iter().chain(&f.ensures) {
                walk(c, &mut texts, &mut used, &mut tags, &mut bare);
            }
        }
        // `try_join` describes failures with the texts of their sites.
        fn handles_failures(e: &TExpr) -> bool {
            let mut found = matches!(e.kind, TExprKind::TaskFailure(_));
            crate::typeck::for_each_child_ref(e, &mut |c| found |= handles_failures(c));
            found
        }
        let failure_texts: Option<Vec<String>> =
            live_funcs().any(|f| handles_failures(&f.body)).then(|| {
                std::iter::once(
                    "the task stopped on a Wasm trap (such as running out of stack)".to_string(),
                )
                .chain(program.sites.iter().enumerate().map(|(i, site)| {
                    if idle.contains(&(i as u32 + 1)) {
                        return "a site that is not compiled".to_string();
                    }
                    failure_text(
                        site_kind_name(site.kind),
                        &site.func,
                        site.span.line,
                        site.span.col,
                        &site.text,
                    )
                }))
                .collect()
            });
        texts.extend(failure_texts.iter().flatten().cloned());
        let mut addrs = HashMap::new();
        let mut data = Vec::new();
        for t in texts {
            if addrs.contains_key(&t) {
                continue;
            }
            let size = (STR_BYTES as usize + t.len()).next_multiple_of(8) as u32;
            data.extend_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&(-1i32).to_le_bytes());
            addrs.insert(t.clone(), STATIC_START + data.len() as u32);
            data.extend_from_slice(&(t.len() as u32).to_le_bytes());
            data.extend_from_slice(t.as_bytes());
            while data.len() % 8 != 0 {
                data.push(0);
            }
        }
        // As a static string: the size, a negative count, then the object.
        let mut nullary = HashMap::new();
        for tag in tags {
            data.extend_from_slice(&8u32.to_le_bytes());
            data.extend_from_slice(&(-1i32).to_le_bytes());
            nullary.insert(tag, STATIC_START + data.len() as u32);
            data.extend_from_slice(&(tag.unwrap_or(0) as i64).to_le_bytes());
        }
        // Its length and its capacity.
        data.extend_from_slice(&8u32.to_le_bytes());
        data.extend_from_slice(&(-1i32).to_le_bytes());
        let no_items = STATIC_START + data.len() as u32;
        data.extend_from_slice(&[0; 8]);
        // A closure's object is its function's table slot and, with
        // reference counting, the slot of the function that drops what it
        // captured (here nothing: a static object is never dropped).
        let first_closure = program
            .funcs
            .iter()
            .position(|f| f.closure)
            .unwrap_or(program.funcs.len());
        let count = program.funcs.len() - first_closure;
        let mut closures = HashMap::new();
        for func in bare {
            data.extend_from_slice(&CLOSURE_ENV.to_le_bytes());
            data.extend_from_slice(&(-1i32).to_le_bytes());
            closures.insert(func, STATIC_START + data.len() as u32);
            data.extend_from_slice(&((func - first_closure) as u32).to_le_bytes());
            data.extend_from_slice(&((count + func - first_closure) as u32).to_le_bytes());
            while data.len() % 8 != 0 {
                data.push(0);
            }
        }
        let failures = failure_texts.as_ref().map(|list| {
            let table = STATIC_START + data.len() as u32;
            for t in list {
                data.extend_from_slice(&addrs[t].to_le_bytes());
            }
            while data.len() % 8 != 0 {
                data.push(0);
            }
            table
        });
        let mut tables = HashMap::new();
        for (at, table) in matches {
            tables.insert(at, STATIC_START + data.len() as u32);
            for v in table.values {
                if table.eight {
                    data.extend_from_slice(&v.to_le_bytes());
                } else {
                    data.extend_from_slice(&(v as u32).to_le_bytes());
                }
            }
            while data.len() % 8 != 0 {
                data.push(0);
            }
        }
        // The time zones, as a static `Bytes`: the size, a negative count,
        // then the array (length, capacity, the bytes).
        let zones = zones.map(|z| {
            let size = (ARR_SLOTS as usize + z.len()).next_multiple_of(8) as u32;
            data.extend_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&(-1i32).to_le_bytes());
            let at = STATIC_START + data.len() as u32;
            data.extend_from_slice(&(z.len() as u32).to_le_bytes());
            data.extend_from_slice(&(z.len() as u32).to_le_bytes());
            data.extend_from_slice(z);
            while data.len() % 8 != 0 {
                data.push(0);
            }
            at
        });
        // The values of constants made of literals, laid out as static
        // objects (see [`StaticValue`]).
        let mut statics = HashMap::new();
        let mut cells = HashMap::new();
        {
            let mut lay = StaticLayout {
                program,
                addrs: &addrs,
                nullary: &nullary,
                data: &mut data,
                funcs: HashMap::new(),
                exprs: &mut statics,
            };
            for (i, f) in program.funcs.iter().enumerate() {
                if f.constant && f.params.is_empty() && live[i] {
                    lay.func(i);
                }
            }
            // And the cells of values held in a word that are the same each
            // time (`Bool(true)` of `json.Value`), one for all that are equal.
            for (f, _) in program.funcs.iter().zip(live).filter(|(_, live)| **live) {
                for e in std::iter::once(&f.body)
                    .chain(f.requires.iter().chain(&f.ensures).map(|(_, c)| c))
                {
                    lay.word_cells(e, &mut cells);
                }
            }
        }
        // The slots of the functions tests mock (see `MockOp`): after the
        // segment, which each thread writes again as it starts, and before
        // the heap, so that they start as 0 and stay as a test sets them.
        let mut mocks = STATIC_START + data.len() as u32;
        if program.mocks > 0 {
            mocks = mocks.next_multiple_of(8);
        }
        let heap_start = if program.mocks > 0 {
            (mocks + 4 * program.mocks).next_multiple_of(8) as i32
        } else {
            mocks as i32
        };
        Strings {
            mocks,
            zones,
            statics,
            word_cells: cells,
            tables,
            used,
            addrs,
            nullary,
            no_items,
            closures,
            data,
            heap_start,
            failures,
            failure_count: program.sites.len() as u32,
        }
    }

    fn addr(&self, text: &str) -> u32 {
        self.addrs[text]
    }
}

/// The length up to which [`copy_bytes`] does not use `memory.copy`.
const COPY_SMALL: i32 = 64;

/// Copies the bytes on the stack (to, from, how many), as `memory.copy` does
/// for two ranges that do not overlap, with `tmp` for those three and an
/// index. `memory.copy` is a call into the engine, which costs more than
/// the few bytes a part of a text is. So up to [`COPY_SMALL`] they are moved
/// here: 16 at a time, or as two words of 8 or of 4, or as the first, the
/// middle and the last byte. Parts may share bytes, which are then written
/// twice; none reads or writes outside the ranges.
fn copy_bytes(s: &mut InstructionSink<'_>, tmp: [u32; 4]) {
    let [to, from, len, i] = tmp;
    s.local_set(len).local_set(from).local_set(to);
    s.local_get(len).i32_const(16).i32_ge_u();
    s.if_(BlockType::Empty);
    {
        s.local_get(len).i32_const(COPY_SMALL).i32_le_u();
        s.if_(BlockType::Empty);
        // From the last 16 bytes down, and then the first ones.
        s.local_get(len).i32_const(16).i32_sub().local_set(i);
        s.loop_(BlockType::Empty);
        s.local_get(to).local_get(i).i32_add();
        s.local_get(from).local_get(i).i32_add();
        s.v128_load(mem(0, 0)).v128_store(mem(0, 0));
        s.local_get(i).i32_const(16).i32_sub().local_tee(i);
        s.i32_const(0).i32_gt_s().br_if(0).end();
        s.local_get(to).local_get(from);
        s.v128_load(mem(0, 0)).v128_store(mem(0, 0));
        s.else_();
        s.local_get(to).local_get(from).local_get(len);
        s.memory_copy(0, 0);
        s.end();
    }
    s.else_();
    for size in [8, 4] {
        s.local_get(len).i32_const(size).i32_ge_u();
        s.if_(BlockType::Empty);
        // The first word, and the last one.
        for last in [false, true] {
            for at in [to, from] {
                s.local_get(at);
                if last {
                    s.local_get(len).i32_add().i32_const(size).i32_sub();
                }
            }
            if size == 8 {
                s.i64_load(mem(0, 0)).i64_store(mem(0, 0));
            } else {
                s.i32_load(mem(0, 0)).i32_store(mem(0, 0));
            }
        }
        s.else_();
    }
    // At most 3 bytes: those at 0, len / 2 and len - 1 are all of them.
    s.local_get(len).if_(BlockType::Empty);
    s.local_get(to);
    s.local_get(from).i32_load8_u(mem(0, 0));
    s.i32_store8(mem(0, 0));
    for last in [false, true] {
        for at in [to, from] {
            s.local_get(at).local_get(len).i32_const(1);
            if last {
                s.i32_sub();
            } else {
                s.i32_shr_u();
            }
            s.i32_add();
        }
        s.i32_load8_u(mem(0, 0)).i32_store8(mem(0, 0));
    }
    s.end().end().end().end();
}

/// `ayu.str_concat(a, b) -> string`: `a` and then `b`. It owns both.
///
/// When `a` has no other owner and its memory has room for `b` too, `b` is
/// copied in after it, and `a` is the result: nobody else can see that it
/// changed. A new string that takes the place of such an `a` of
/// [`STR_GROWS`] bytes or more is given half as much room again as it
/// needs, so `s = s + t` in a loop copies each byte a constant number of
/// times, where it would copy all of `s` every time round.
///
/// With `wipes`, the result is marked [`WIPE`] if `a` or `b` is.
fn str_concat_function(alloc: u32, drop_str: Option<u32>, atomic: bool, wipes: bool) -> Function {
    let ([a, b], mut l) = Locals::params();
    let len_a = l.i32();
    let len_b = l.i32();
    let result = l.i32();
    let size = l.i32();
    let own = l.i32();
    let copy = [l.i32(), l.i32(), l.i32(), l.i32()];
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(a).i32_load(mem(STR_LEN, 2)).local_set(len_a);
    s.local_get(b).i32_load(mem(STR_LEN, 2)).local_set(len_b);
    // The bytes the result needs.
    s.local_get(len_a)
        .local_get(len_b)
        .i32_add()
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_set(size);
    // Whether `a` is this call's alone (a static string's count is
    // negative). A module that counts no references cannot tell.
    if drop_str.is_some() {
        s.local_get(a).i32_const(HEADER as i32).i32_sub();
        if atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_eq().local_set(own);
    }
    s.local_get(own);
    s.if_(BlockType::Empty);
    s.local_get(a)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_SIZE, 2));
    unmarked(&mut s, wipes);
    s.local_get(size).i32_ge_u();
    s.if_(BlockType::Empty);
    // memory.copy(a + 4 + len a, b + 4, len b)
    s.local_get(a)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(len_a)
        .i32_add()
        .local_get(b)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(len_b);
    copy_bytes(&mut s, copy);
    s.local_get(a)
        .local_get(len_a)
        .local_get(len_b)
        .i32_add()
        .i32_store(mem(STR_LEN, 2));
    if wipes {
        carry_mark(&mut s, b, a);
    }
    if let Some(d) = drop_str {
        s.local_get(b).call(d);
    }
    s.local_get(a).return_();
    s.end();
    // No room: room to grow into, if it is long enough to be worth it.
    s.local_get(len_a).i32_const(STR_GROWS).i32_ge_u();
    s.if_(BlockType::Empty);
    s.local_get(size)
        .local_get(size)
        .i32_const(1)
        .i32_shr_u()
        .i32_add()
        .local_set(size);
    s.end();
    s.end();
    s.local_get(size).call(alloc).local_set(result);
    s.local_get(result)
        .local_get(len_a)
        .local_get(len_b)
        .i32_add()
        .i32_store(mem(STR_LEN, 2));
    // memory.copy(result + 4, a + 4, len a)
    s.local_get(result)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(a)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(len_a);
    copy_bytes(&mut s, copy);
    // memory.copy(result + 4 + len a, b + 4, len b)
    s.local_get(result)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(len_a)
        .i32_add()
        .local_get(b)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(len_b);
    copy_bytes(&mut s, copy);
    if wipes {
        carry_mark(&mut s, a, result);
        carry_mark(&mut s, b, result);
    }
    // The arguments are owned references (SPEC §9).
    if let Some(d) = drop_str {
        s.local_get(a).call(d).local_get(b).call(d);
    }
    s.local_get(result).end();
    f
}

/// `ayu.str_eq(a, b) -> Bool`: same bytes. It only reads its arguments: the
/// caller drops one it owns.
///
/// Strings of one length are compared sixteen bytes an instruction, and
/// the bytes after the last sixteen by the sixteen that end the string
/// (which reads some bytes twice, and none past the end). Shorter ones the
/// same way with eight bytes, or four; up to three bytes, one by one.
fn str_eq_function() -> Function {
    let ([a, b], mut l) = Locals::params();
    let len = l.i32();
    let index = l.i32();
    let result = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    // The address of byte `index + back` from the start of string `x`,
    // less `STR_BYTES`; `end` counts from the string's end instead.
    let at = |s: &mut InstructionSink<'_>, x: u32, end: Option<i32>| {
        s.local_get(x);
        match end {
            Some(back) => s.local_get(len).i32_add().i32_const(back).i32_sub(),
            None => s.local_get(index).i32_add(),
        };
    };
    s.block(BlockType::Empty); // $done
    s.i32_const(1).local_set(result);
    s.local_get(a).local_get(b).i32_eq().br_if(0);
    s.i32_const(0).local_set(result);
    s.local_get(a).i32_load(mem(STR_LEN, 2)).local_tee(len);
    s.local_get(b).i32_load(mem(STR_LEN, 2)).i32_ne().br_if(0);
    s.local_get(len).i32_const(16).i32_ge_u();
    s.if_(BlockType::Empty);
    {
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(index)
            .i32_const(16)
            .i32_add()
            .local_get(len)
            .i32_gt_u()
            .br_if(1);
        at(&mut s, a, None);
        s.v128_load(mem(STR_BYTES, 0));
        at(&mut s, b, None);
        s.v128_load(mem(STR_BYTES, 0));
        // (To `$done`, past the loop, its block and the `if`.)
        s.i8x16_ne().v128_any_true().br_if(3);
        s.local_get(index).i32_const(16).i32_add().local_set(index);
        s.br(0).end().end();
        at(&mut s, a, Some(16));
        s.v128_load(mem(STR_BYTES, 0));
        at(&mut s, b, Some(16));
        s.v128_load(mem(STR_BYTES, 0));
        s.i8x16_ne().v128_any_true().i32_eqz().local_set(result);
        s.br(1);
    }
    s.end();
    s.local_get(len).i32_const(8).i32_ge_u();
    s.if_(BlockType::Empty);
    {
        at(&mut s, a, None);
        s.i64_load(mem(STR_BYTES, 0));
        at(&mut s, b, None);
        s.i64_load(mem(STR_BYTES, 0));
        s.i64_eq();
        at(&mut s, a, Some(8));
        s.i64_load(mem(STR_BYTES, 0));
        at(&mut s, b, Some(8));
        s.i64_load(mem(STR_BYTES, 0));
        s.i64_eq().i32_and().local_set(result);
        s.br(1);
    }
    s.end();
    s.local_get(len).i32_const(4).i32_ge_u();
    s.if_(BlockType::Empty);
    {
        at(&mut s, a, None);
        s.i32_load(mem(STR_BYTES, 0));
        at(&mut s, b, None);
        s.i32_load(mem(STR_BYTES, 0));
        s.i32_eq();
        at(&mut s, a, Some(4));
        s.i32_load(mem(STR_BYTES, 0));
        at(&mut s, b, Some(4));
        s.i32_load(mem(STR_BYTES, 0));
        s.i32_eq().i32_and().local_set(result);
        s.br(1);
    }
    s.end();
    s.loop_(BlockType::Empty);
    s.local_get(index).local_get(len).i32_ge_u();
    s.if_(BlockType::Empty)
        .i32_const(1)
        .local_set(result)
        .br(2)
        .end();
    at(&mut s, a, None);
    s.i32_load8_u(mem(STR_BYTES, 0));
    at(&mut s, b, None);
    s.i32_load8_u(mem(STR_BYTES, 0));
    s.i32_ne().br_if(1);
    s.local_get(index).i32_const(1).i32_add().local_set(index);
    s.br(0).end();
    s.end();
    s.local_get(result).end();
    f
}

/// Pushes byte `index` (an i32 on the stack is added to it) of string local `s`.
fn str_byte(s: &mut InstructionSink<'_>, string: u32) {
    s.local_get(string).i32_add().i32_load8_u(mem(STR_BYTES, 0));
}

/// `ayu.str_compare(a, b) -> Int`: negative, zero or positive as `a` sorts
/// before, with or after `b`, byte by byte: the difference of the first
/// bytes that differ, or of the lengths when one is the start of the other.
fn str_compare_function(drop_str: Option<u32>) -> Function {
    let ([a, b], mut l) = Locals::params();
    let len_a = l.i32();
    let len_b = l.i32();
    let shorter = l.i32();
    let index = l.i32();
    let result = l.i64();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(a).i32_load(mem(STR_LEN, 2)).local_set(len_a);
    s.local_get(b).i32_load(mem(STR_LEN, 2)).local_set(len_b);
    s.local_get(len_a)
        .local_get(len_b)
        .local_get(len_a)
        .local_get(len_b)
        .i32_lt_u()
        .select()
        .local_set(shorter);
    // The lengths decide, unless a byte differs first.
    s.local_get(len_a)
        .i64_extend_i32_u()
        .local_get(len_b)
        .i64_extend_i32_u()
        .i64_sub()
        .local_set(result);
    // Past the sixteens that are the same in both, an instruction each.
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(index)
        .i32_const(16)
        .i32_add()
        .local_get(shorter)
        .i32_gt_u()
        .br_if(1);
    s.local_get(a)
        .local_get(index)
        .i32_add()
        .v128_load(mem(STR_BYTES, 0));
    s.local_get(b)
        .local_get(index)
        .i32_add()
        .v128_load(mem(STR_BYTES, 0));
    s.i8x16_ne().v128_any_true().br_if(1);
    s.local_get(index).i32_const(16).i32_add().local_set(index);
    s.br(0).end().end();
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(index).local_get(shorter).i32_ge_u().br_if(1);
    s.local_get(index);
    str_byte(&mut s, a);
    s.local_get(index);
    str_byte(&mut s, b);
    s.i32_ne();
    s.if_(BlockType::Empty);
    s.local_get(index);
    str_byte(&mut s, a);
    s.local_get(index);
    str_byte(&mut s, b);
    s.i32_sub().i64_extend_i32_s().local_set(result);
    s.br(2);
    s.end();
    s.local_get(index).i32_const(1).i32_add().local_set(index);
    s.br(0).end().end();
    drop_str_params(&mut s, 2, drop_str);
    s.local_get(result).end();
    f
}

/// `ayu.str_byte(s, i) -> Int`: byte `i` of `s`, or 0 outside it.
fn str_byte_function(drop_str: Option<u32>) -> Function {
    let ([text, index], mut l) = Locals::params();
    let result = l.i64();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(index)
        .local_get(text)
        .i32_load(mem(STR_LEN, 2))
        .i64_extend_i32_u()
        .i64_lt_u(); // also false for negative i
    s.if_(BlockType::Empty);
    s.local_get(text)
        .local_get(index)
        .i32_wrap_i64()
        .i32_add()
        .i32_load8_u(mem(STR_BYTES, 0))
        .i64_extend_i32_u()
        .local_set(result);
    s.end();
    drop_str_params(&mut s, 1, drop_str);
    s.local_get(result);
    s.end();
    f
}

/// `ayu.char_to_str(c) -> String`: the UTF-8 encoding of code point `c`.
fn char_to_str_function(alloc: u32) -> Function {
    let ([code], mut l) = Locals::params();
    let len = l.i32();
    let text = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    // length: 1 below 0x80, 2 below 0x800, 3 below 0x10000, else 4
    s.i32_const(1)
        .local_get(code)
        .i32_const(0x80)
        .i32_ge_u()
        .i32_add()
        .local_get(code)
        .i32_const(0x800)
        .i32_ge_u()
        .i32_add()
        .local_get(code)
        .i32_const(0x10000)
        .i32_ge_u()
        .i32_add()
        .local_set(len);
    s.local_get(len)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .call(alloc)
        .local_set(text);
    s.local_get(text).local_get(len).i32_store(mem(STR_LEN, 2));
    // Continuation bytes, from the last: 0x80 | 6 bits each.
    let cont = |s: &mut InstructionSink<'_>, index: u32, shift: i32| {
        s.local_get(text)
            .local_get(code)
            .i32_const(shift)
            .i32_shr_u()
            .i32_const(0x3f)
            .i32_and()
            .i32_const(0x80)
            .i32_or()
            .i32_store8(mem(STR_BYTES + index, 0));
    };
    // The first byte: c, or a length marker and the top bits.
    let first = |s: &mut InstructionSink<'_>, marker: i32, shift: i32| {
        s.local_get(text)
            .local_get(code)
            .i32_const(shift)
            .i32_shr_u()
            .i32_const(marker)
            .i32_or()
            .i32_store8(mem(STR_BYTES, 0));
    };
    s.local_get(len).i32_const(1).i32_eq();
    s.if_(BlockType::Empty);
    first(&mut s, 0, 0);
    s.else_();
    s.local_get(len).i32_const(2).i32_eq();
    s.if_(BlockType::Empty);
    first(&mut s, 0xc0, 6);
    cont(&mut s, 1, 0);
    s.else_();
    s.local_get(len).i32_const(3).i32_eq();
    s.if_(BlockType::Empty);
    first(&mut s, 0xe0, 12);
    cont(&mut s, 1, 6);
    cont(&mut s, 2, 0);
    s.else_();
    first(&mut s, 0xf0, 18);
    cont(&mut s, 1, 12);
    cont(&mut s, 2, 6);
    cont(&mut s, 3, 0);
    s.end().end().end();
    s.local_get(text);
    s.end();
    f
}

/// Drops the string parameters `0..n` (they are owned references).
fn drop_str_params(s: &mut InstructionSink<'_>, n: u32, drop_str: Option<u32>) {
    if let Some(d) = drop_str {
        for i in 0..n {
            s.local_get(i).call(d);
        }
    }
}

/// `ayu.str_find(s, p) -> Int`: the offset of the first `p` in `s`, or -1.
fn str_find_function(drop_str: Option<u32>) -> Function {
    let ([text, pat, from], mut l) = Locals::params();
    let len_s = l.i32();
    let len_p = l.i32();
    let i = l.i32();
    let j = l.i32();
    let result = l.i32();
    let first = l.i32();
    let bits = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.i32_const(-1).local_set(result);
    s.local_get(text).i32_load(mem(STR_LEN, 2)).local_set(len_s);
    s.local_get(pat).i32_load(mem(STR_LEN, 2)).local_set(len_p);
    s.local_get(len_p).if_(BlockType::Empty);
    s.i32_const(0);
    str_byte(&mut s, pat);
    s.local_set(first);
    s.end();
    // i = from, clamped to 0..=len s
    s.local_get(from).i64_const(0).i64_gt_s();
    s.if_(BlockType::Empty);
    s.local_get(len_s)
        .local_get(from)
        .i32_wrap_i64()
        .local_get(from)
        .local_get(len_s)
        .i64_extend_i32_u()
        .i64_gt_s()
        .select()
        .local_set(i);
    s.end();
    s.block(BlockType::Empty); // $done
    s.local_get(len_p).local_get(len_s).i32_gt_u().br_if(0);
    s.loop_(BlockType::Empty); // $outer: each start i
    s.local_get(i)
        .local_get(len_s)
        .local_get(len_p)
        .i32_sub()
        .i32_gt_u()
        .br_if(1);
    // The pattern's first byte is looked for in 16 bytes of `s` at once
    // (Wasm's 128-bit vectors): none there, and the search goes on 16 bytes
    // later; one there, and it goes on at it. Near the end of `s` the 16
    // bytes run past it, into whatever memory follows: a byte found there
    // is past the last start, where the search ends anyway. So a string
    // shorter than 16 bytes, most names and words, is looked through at
    // once too; only at the very end of memory does it go byte by byte.
    s.local_get(len_p)
        .i32_const(0)
        .i32_ne()
        .local_get(text)
        .local_get(i)
        .i32_add()
        .i32_const((STR_BYTES + 16) as i32)
        .i32_add()
        .memory_size(0)
        .i32_const(16)
        .i32_shl()
        .i32_le_u()
        .i32_and();
    s.if_(BlockType::Empty);
    s.local_get(text)
        .local_get(i)
        .i32_add()
        .v128_load(mem(STR_BYTES, 0))
        .local_get(first)
        .i8x16_splat()
        .i8x16_eq()
        .i8x16_bitmask()
        .local_tee(bits)
        .i32_eqz();
    s.if_(BlockType::Empty);
    s.local_get(i).i32_const(16).i32_add().local_set(i);
    s.br(2);
    s.end();
    s.local_get(i)
        .local_get(bits)
        .i32_ctz()
        .i32_add()
        .local_tee(i)
        .local_get(len_s)
        .local_get(len_p)
        .i32_sub()
        .i32_gt_u()
        .br_if(2);
    s.end();
    s.i32_const(0).local_set(j);
    s.block(BlockType::Empty); // $mismatch
    s.loop_(BlockType::Empty); // $inner: each j
    s.local_get(j).local_get(len_p).i32_ge_u();
    s.if_(BlockType::Empty)
        .local_get(i)
        .local_set(result)
        .br(4)
        .end();
    s.local_get(i).local_get(j).i32_add();
    str_byte(&mut s, 0);
    s.local_get(j);
    str_byte(&mut s, 1);
    s.i32_ne().br_if(1);
    s.local_get(j).i32_const(1).i32_add().local_set(j);
    s.br(0).end();
    s.end();
    s.local_get(i).i32_const(1).i32_add().local_set(i);
    s.br(0).end();
    s.end();
    drop_str_params(&mut s, 2, drop_str);
    s.local_get(result).i64_extend_i32_s().end();
    f
}

/// `ayu.str_slice(s, from, to) -> string`: bytes `from..to`, both clamped to
/// `0..=len`, and `to` to at least `from`.
fn str_slice_function(alloc: u32, drop_str: Option<u32>) -> Function {
    let ([text, from, to], mut l) = Locals::params();
    let len = l.i64();
    let result = l.i32();
    let copy = [l.i32(), l.i32(), l.i32(), l.i32()];
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(text)
        .i32_load(mem(STR_LEN, 2))
        .i64_extend_i32_u()
        .local_set(len);
    // max(x, lo) then min(x, len), for x = from with lo = 0, then x = to with lo = from.
    for (x, lo) in [(1u32, None), (2, Some(1u32))] {
        match lo {
            None => s.i64_const(0),
            Some(l) => s.local_get(l),
        };
        s.local_get(x).local_get(x);
        match lo {
            None => s.i64_const(0),
            Some(l) => s.local_get(l),
        };
        s.i64_lt_s().select().local_set(x);
        s.local_get(len)
            .local_get(x)
            .local_get(x)
            .local_get(len)
            .i64_gt_s()
            .select()
            .local_set(x);
    }
    s.local_get(to)
        .local_get(from)
        .i64_sub()
        .i32_wrap_i64()
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .call(alloc)
        .local_tee(result);
    s.local_get(to)
        .local_get(from)
        .i64_sub()
        .i32_wrap_i64()
        .i32_store(mem(STR_LEN, 2));
    s.local_get(result)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(text)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(from)
        .i32_wrap_i64()
        .i32_add()
        .local_get(to)
        .local_get(from)
        .i64_sub()
        .i32_wrap_i64();
    copy_bytes(&mut s, copy);
    drop_str_params(&mut s, 1, drop_str);
    s.local_get(result).end();
    f
}

/// `ayu.str_case(s, low) -> String`: a new string of the bytes of `s`, each
/// of the 26 from `low` (`a` or `A`) as the letter's other case, which is
/// the byte with bit 0x20 turned over. Sixteen bytes an instruction while
/// sixteen are left; other bytes, those of longer characters among them,
/// stay as they are.
fn str_case_function(alloc: u32, drop_str: Option<u32>) -> Function {
    let ([text, low], mut l) = Locals::params();
    let len = l.i32();
    let result = l.i32();
    let i = l.i32();
    let byte = l.i32();
    let lows = l.add(ValType::V128);
    let v = l.add(ValType::V128);
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(text).i32_load(mem(STR_LEN, 2)).local_set(len);
    s.local_get(len)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .call(alloc)
        .local_tee(result)
        .local_get(len)
        .i32_store(mem(STR_LEN, 2));
    s.local_get(low)
        .i32_wrap_i64()
        .i8x16_splat()
        .local_set(lows);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(i)
        .i32_const(16)
        .i32_add()
        .local_get(len)
        .i32_gt_u()
        .br_if(1);
    s.local_get(result).local_get(i).i32_add();
    s.local_get(text)
        .local_get(i)
        .i32_add()
        .v128_load(mem(STR_BYTES, 0))
        .local_tee(v);
    // The bytes that are letters of the case: 0 to 25 above `low`.
    s.local_get(v)
        .local_get(lows)
        .i8x16_sub()
        .v128_const(i128::from_le_bytes([26; 16]))
        .i8x16_lt_u()
        .v128_const(i128::from_le_bytes([0x20; 16]))
        .v128_and()
        .v128_xor()
        .v128_store(mem(STR_BYTES, 0));
    s.local_get(i).i32_const(16).i32_add().local_set(i);
    s.br(0).end().end();
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(i).local_get(len).i32_ge_u().br_if(1);
    s.local_get(result).local_get(i).i32_add();
    s.local_get(text)
        .local_get(i)
        .i32_add()
        .i32_load8_u(mem(STR_BYTES, 0))
        .local_tee(byte);
    s.local_get(byte)
        .local_get(low)
        .i32_wrap_i64()
        .i32_sub()
        .i32_const(26)
        .i32_lt_u()
        .i32_const(5)
        .i32_shl()
        .i32_xor()
        .i32_store8(mem(STR_BYTES, 0));
    s.local_get(i).i32_const(1).i32_add().local_set(i);
    s.br(0).end().end();
    drop_str_params(&mut s, 1, drop_str);
    s.local_get(result).end();
    f
}

/// `ayu.str_split(s, byte) -> Array[String]`: the parts of `s` between the
/// bytes that are `byte`, each a new string. The bytes are counted first,
/// sixteen an instruction, so the array is allocated once with room for
/// every part; then they are found again, and each part copied out.
fn str_split_function(alloc: u32, drop_str: Option<u32>) -> Function {
    let ([text, byte], mut l) = Locals::params();
    let len = l.i32();
    let array = l.i32();
    let count = l.i32();
    let i = l.i32();
    let from = l.i32();
    let slot = l.i32(); // the address the next part's pointer goes to
    let bits = l.i32();
    let to = l.i32();
    let part = l.i32();
    let seps = l.add(ValType::V128);
    let copy = [l.i32(), l.i32(), l.i32(), l.i32()];
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(text).i32_load(mem(STR_LEN, 2)).local_set(len);
    s.local_get(byte)
        .i32_wrap_i64()
        .i8x16_splat()
        .local_set(seps);
    // The bits of the sixteen bytes at `i` that are the separator.
    let found = |s: &mut InstructionSink<'_>| {
        s.local_get(text)
            .local_get(i)
            .i32_add()
            .v128_load(mem(STR_BYTES, 0))
            .local_get(seps)
            .i8x16_eq()
            .i8x16_bitmask();
    };
    // Whether the byte at `i` is the separator.
    let is_sep = |s: &mut InstructionSink<'_>| {
        s.local_get(text)
            .local_get(i)
            .i32_add()
            .i32_load8_u(mem(STR_BYTES, 0))
            .local_get(byte)
            .i32_wrap_i64()
            .i32_eq();
    };
    let blocks = |s: &mut InstructionSink<'_>, body: &dyn Fn(&mut InstructionSink<'_>)| {
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(i)
            .i32_const(16)
            .i32_add()
            .local_get(len)
            .i32_gt_u()
            .br_if(1);
        body(s);
        s.local_get(i).i32_const(16).i32_add().local_set(i);
        s.br(0).end().end();
    };
    let bytes = |s: &mut InstructionSink<'_>, body: &dyn Fn(&mut InstructionSink<'_>)| {
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(i).local_get(len).i32_ge_u().br_if(1);
        body(s);
        s.local_get(i).i32_const(1).i32_add().local_set(i);
        s.br(0).end().end();
    };
    // How many parts: one more than there are separators.
    s.i32_const(1).local_set(count);
    blocks(&mut s, &|s| {
        found(s);
        s.i32_popcnt().local_get(count).i32_add().local_set(count);
    });
    bytes(&mut s, &|s| {
        is_sep(s);
        s.local_get(count).i32_add().local_set(count);
    });
    // (A slot is eight bytes, as for every element but a byte.)
    s.local_get(count)
        .i32_const(3)
        .i32_shl()
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .call(alloc)
        .local_tee(array)
        .local_get(count)
        .i32_store(mem(ARR_LEN, 2));
    s.local_get(array)
        .local_get(count)
        .i32_store(mem(ARR_CAP, 2));
    s.local_get(array)
        .i32_const(ARR_SLOTS as i32)
        .i32_add()
        .local_set(slot);
    // The part from `from` up to `to`, into the next slot; the next part
    // starts after the separator.
    let cut = |s: &mut InstructionSink<'_>| {
        s.local_get(to)
            .local_get(from)
            .i32_sub()
            .i32_const(STR_BYTES as i32)
            .i32_add()
            .call(alloc)
            .local_tee(part)
            .local_get(to)
            .local_get(from)
            .i32_sub()
            .i32_store(mem(STR_LEN, 2));
        s.local_get(part).i32_const(STR_BYTES as i32).i32_add();
        s.local_get(text)
            .local_get(from)
            .i32_add()
            .i32_const(STR_BYTES as i32)
            .i32_add();
        s.local_get(to).local_get(from).i32_sub();
        copy_bytes(s, copy);
        s.local_get(slot).local_get(part).i32_store(mem(0, 2));
        s.local_get(slot).i32_const(8).i32_add().local_set(slot);
        s.local_get(to).i32_const(1).i32_add().local_set(from);
    };
    s.i32_const(0).local_set(i);
    blocks(&mut s, &|s| {
        found(s);
        s.local_set(bits);
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(bits).i32_eqz().br_if(1);
        s.local_get(i)
            .local_get(bits)
            .i32_ctz()
            .i32_add()
            .local_set(to);
        cut(s);
        // Without its lowest bit.
        s.local_get(bits)
            .local_get(bits)
            .i32_const(1)
            .i32_sub()
            .i32_and()
            .local_set(bits);
        s.br(0).end().end();
    });
    bytes(&mut s, &|s| {
        is_sep(s);
        s.if_(BlockType::Empty);
        s.local_get(i).local_set(to);
        cut(s);
        s.end();
    });
    s.local_get(len).local_set(to);
    cut(&mut s);
    drop_str_params(&mut s, 1, drop_str);
    s.local_get(array).end();
    f
}

/// `ayu.str_starts_with(s, p)` or, with `suffix`, `ayu.str_ends_with(s, p)`.
fn str_affix_function(suffix: bool, drop_str: Option<u32>) -> Function {
    let ([text, pat], mut l) = Locals::params();
    let len_s = l.i32();
    let len_p = l.i32();
    let offset = l.i32(); // the offset in `text`
    let j = l.i32();
    let result = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(text).i32_load(mem(STR_LEN, 2)).local_set(len_s);
    s.local_get(pat).i32_load(mem(STR_LEN, 2)).local_set(len_p);
    s.block(BlockType::Empty); // $done
    s.local_get(len_p).local_get(len_s).i32_gt_u().br_if(0);
    if suffix {
        s.local_get(len_s)
            .local_get(len_p)
            .i32_sub()
            .local_set(offset);
    }
    s.loop_(BlockType::Empty);
    s.local_get(j).local_get(len_p).i32_ge_u();
    s.if_(BlockType::Empty)
        .i32_const(1)
        .local_set(result)
        .br(2)
        .end();
    s.local_get(offset).local_get(j).i32_add();
    str_byte(&mut s, 0);
    s.local_get(j);
    str_byte(&mut s, 1);
    s.i32_ne().br_if(1);
    s.local_get(j).i32_const(1).i32_add().local_set(j);
    s.br(0).end();
    s.end();
    drop_str_params(&mut s, 2, drop_str);
    s.local_get(result).end();
    f
}

/// `ayu.str_trim(s) -> string`: `s` without ASCII whitespace at either end.
fn str_trim_function(slice: u32) -> Function {
    let ([text], mut l) = Locals::params();
    let from = l.i32();
    let to = l.i32();
    let byte = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(text).i32_load(mem(STR_LEN, 2)).local_set(to);
    // Whether the byte on the stack is ' ' or \t \n \v \f \r.
    let space = |s: &mut InstructionSink<'_>| {
        s.local_tee(byte)
            .i32_const(b' ' as i32)
            .i32_eq()
            .local_get(byte)
            .i32_const(9)
            .i32_sub()
            .i32_const(4)
            .i32_le_u()
            .i32_or();
    };
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(from).local_get(to).i32_ge_u().br_if(1);
    s.local_get(from);
    str_byte(&mut s, 0);
    space(&mut s);
    s.i32_eqz().br_if(1);
    s.local_get(from).i32_const(1).i32_add().local_set(from);
    s.br(0).end().end();
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(to).local_get(from).i32_le_u().br_if(1);
    s.local_get(to).i32_const(1).i32_sub();
    str_byte(&mut s, 0);
    space(&mut s);
    s.i32_eqz().br_if(1);
    s.local_get(to).i32_const(1).i32_sub().local_set(to);
    s.br(0).end().end();
    // `slice` takes over the reference to `s`.
    s.local_get(text)
        .local_get(from)
        .i64_extend_i32_u()
        .local_get(to)
        .i64_extend_i32_u()
        .call(slice)
        .end();
    f
}

/// `ayu.str_is_int(s) -> Bool` or, with `value`, `ayu.str_parse_int(s) -> Int`:
/// an optional `-` or `+`, then one or more decimal digits, within `Int`.
fn str_parse_function(value: bool, drop_str: Option<u32>) -> Function {
    let ([text], mut l) = Locals::params();
    let len = l.i32();
    let i = l.i32();
    let negative = l.i32();
    let ok = l.i32();
    let digit = l.i32(); // a byte, then its digit
    let magnitude = l.i64(); // unsigned
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(text).i32_load(mem(STR_LEN, 2)).local_set(len);
    s.block(BlockType::Empty); // $done
    s.local_get(len).i32_eqz().br_if(0);
    s.local_get(text)
        .i32_load8_u(mem(STR_BYTES, 0))
        .local_tee(digit)
        .i32_const(b'-' as i32)
        .i32_eq();
    s.if_(BlockType::Empty);
    s.i32_const(1).local_set(negative).i32_const(1).local_set(i);
    s.else_();
    s.local_get(digit)
        .i32_const(b'+' as i32)
        .i32_eq()
        .local_set(i);
    s.end();
    s.local_get(i).local_get(len).i32_ge_u().br_if(0); // a sign alone
    s.loop_(BlockType::Empty);
    s.local_get(i).local_get(len).i32_ge_u();
    s.if_(BlockType::Empty)
        .i32_const(1)
        .local_set(ok)
        .br(2)
        .end();
    s.local_get(i);
    str_byte(&mut s, 0);
    s.i32_const(b'0' as i32)
        .i32_sub()
        .local_tee(digit)
        .i32_const(9)
        .i32_gt_u()
        .br_if(1);
    // Overflow: magnitude * 10 + digit must stay within 2^63.
    s.local_get(magnitude)
        .i64_const(922_337_203_685_477_580)
        .i64_gt_u()
        .br_if(1);
    s.local_get(magnitude)
        .i64_const(10)
        .i64_mul()
        .local_get(digit)
        .i64_extend_i32_u()
        .i64_add()
        .local_tee(magnitude)
        .i64_const(i64::MIN)
        .i64_gt_u()
        .br_if(1);
    s.local_get(i).i32_const(1).i32_add().local_set(i);
    s.br(0).end();
    s.end();
    drop_str_params(&mut s, 1, drop_str);
    if value {
        // 0 - magnitude wraps to i64::MIN for "-9223372036854775808".
        s.i64_const(0)
            .local_get(magnitude)
            .i64_sub()
            .local_get(magnitude)
            .local_get(negative)
            .select();
    } else {
        // 2^63 is in range only when negative.
        s.local_get(ok)
            .local_get(negative)
            .local_get(magnitude)
            .i64_const(i64::MIN)
            .i64_ne()
            .i32_or()
            .i32_and();
    }
    s.end();
    f
}

/// `ayu.int_to_str(n) -> string`: decimal digits, with `-` if negative.
/// A variable, or a field of one: read again without effect (see
/// [`Ctx::peek`]).
fn peekable(e: &TExpr) -> bool {
    match &e.kind {
        TExprKind::Local(_) | TExprKind::Move(_) => true,
        TExprKind::Load { obj, .. } => peekable(obj),
        _ => false,
    }
}

/// `ayu.str_room(n) -> string`: an empty string with room for `n` bytes, which
/// appends then fill in place (see [`Ctx::sized_parts`]).
fn str_room_function(alloc: u32) -> Function {
    let ([n], mut l) = Locals::params();
    let result = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(n)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .call(alloc)
        .local_tee(result)
        .i32_const(0)
        .i32_store(mem(STR_LEN, 2));
    s.local_get(result).end();
    f
}

/// `ayu.int_len(n) -> i32`: the bytes `n` takes written out, as
/// [`int_to_str_function`] writes it: its digits, and a sign if negative.
fn int_len_function() -> Function {
    let ([n], mut l) = Locals::params();
    let rest = l.i64(); // the magnitude, unsigned, divided down
    let len = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.i64_const(0)
        .local_get(n)
        .i64_sub()
        .local_get(n)
        .local_get(n)
        .i64_const(0)
        .i64_lt_s()
        .select()
        .local_set(rest);
    s.local_get(n)
        .i64_const(0)
        .i64_lt_s()
        .i32_const(1)
        .i32_add()
        .local_set(len);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(rest).i64_const(10).i64_lt_u().br_if(1);
    s.local_get(rest).i64_const(10).i64_div_u().local_set(rest);
    s.local_get(len).i32_const(1).i32_add().local_set(len);
    s.br(0).end().end();
    s.local_get(len).end();
    f
}

fn int_to_str_function(alloc: u32) -> Function {
    let ([n], mut l) = Locals::params();
    let magnitude = l.i64(); // unsigned
    let rest = l.i64(); // a copy, for counting digits
    let len = l.i32();
    let negative = l.i32();
    let result = l.i32();
    let pos = l.i32(); // the write position
    let mut f = l.function();
    let mut s = f.instructions();
    // magnitude = n < 0 ? 0 - n : n (as unsigned, so i64::MIN works)
    s.local_get(n).i64_const(0).i64_lt_s().local_set(negative);
    s.i64_const(0)
        .local_get(n)
        .i64_sub()
        .local_get(n)
        .local_get(negative)
        .select()
        .local_tee(magnitude)
        .local_set(rest);
    // length = digits + negative
    s.local_get(negative).i32_const(1).i32_add().local_set(len);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(rest).i64_const(10).i64_lt_u().br_if(1);
    s.local_get(rest).i64_const(10).i64_div_u().local_set(rest);
    s.local_get(len).i32_const(1).i32_add().local_set(len);
    s.br(0).end().end();
    s.local_get(len)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .call(alloc)
        .local_set(result);
    s.local_get(result)
        .local_get(len)
        .i32_store(mem(STR_LEN, 2));
    s.local_get(negative).if_(BlockType::Empty);
    s.local_get(result)
        .i32_const(b'-' as i32)
        .i32_store8(mem(STR_BYTES, 0));
    s.end();
    // Digits from the last one backwards.
    s.local_get(result)
        .local_get(len)
        .i32_add()
        .i32_const(STR_BYTES as i32 - 1)
        .i32_add()
        .local_set(pos);
    s.loop_(BlockType::Empty);
    s.local_get(pos)
        .local_get(magnitude)
        .i64_const(10)
        .i64_rem_u()
        .i32_wrap_i64()
        .i32_const(b'0' as i32)
        .i32_add()
        .i32_store8(mem(0, 0));
    s.local_get(pos).i32_const(1).i32_sub().local_set(pos);
    s.local_get(magnitude)
        .i64_const(10)
        .i64_div_u()
        .local_tee(magnitude);
    s.i64_const(0).i64_ne().br_if(0);
    s.end();
    s.local_get(result).end();
    f
}

/// `ayu.str_append_short(a, literal, bytes, k) -> string`: `a` with the
/// literal added, whose `k` bytes (1 to 8) are `bytes`, first byte lowest.
/// When `a` is this call's alone and has room for eight more bytes, they are
/// written with one store after its text (those past the `k` are beyond its
/// length, where nothing reads them) and its length grows by `k`: no copy
/// of the literal and no call to let it go, which a static string needs
/// none of. Otherwise `ayu.str_concat` adds it.
fn str_append_short_function(concat: u32, counted: bool, atomic: bool, wipes: bool) -> Function {
    let ([a, literal, bytes, k], mut l) = Locals::params();
    let len_a = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    if counted {
        s.block(BlockType::Empty); // $slow
        s.local_get(a).i32_const(HEADER as i32).i32_sub();
        if atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_ne().br_if(0);
        s.local_get(a).i32_load(mem(STR_LEN, 2)).local_set(len_a);
        s.local_get(a)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2));
        unmarked(&mut s, wipes);
        s.local_get(len_a)
            .i32_const((STR_BYTES + 8) as i32)
            .i32_add()
            .i32_lt_u()
            .br_if(0);
        s.local_get(a)
            .local_get(len_a)
            .i32_add()
            .local_get(bytes)
            .i64_store(mem(STR_BYTES, 0));
        s.local_get(a)
            .local_get(len_a)
            .local_get(k)
            .i32_add()
            .i32_store(mem(STR_LEN, 2));
        s.local_get(a).return_();
        s.end();
    }
    s.local_get(a).local_get(literal).call(concat).end();
    f
}

/// `ayu.str_append_int(a, n) -> string`: `a` and then `n` written out, as
/// `a + n.to_string()` gives. It owns `a`.
///
/// When `a` has no other owner and its memory has room for the digits, they
/// are written after it and `a` is the result, as [`str_concat_function`]
/// does with a string. Otherwise they are written into one new string with
/// `a`'s bytes (half as much room again for an `a` of [`STR_GROWS`] bytes or
/// more, as `str_concat` gives), and `a` is let go: `"w${n}"` from a literal
/// makes one string, where it made one for the digits, another for the
/// two, and freed the first.
fn str_append_int_function(
    alloc: u32,
    drop_str: Option<u32>,
    counted: bool,
    atomic: bool,
    wipes: bool,
) -> Function {
    let ([a, n], mut l) = Locals::params();
    let magnitude = l.i64(); // unsigned
    let rest = l.i64(); // a copy, for counting digits
    let len = l.i32();
    let negative = l.i32();
    let len_a = l.i32();
    let pos = l.i32(); // the write position
    let result = l.i32();
    let size = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    if counted {
        s.block(BlockType::Empty); // $slow
        s.local_get(a).i32_const(HEADER as i32).i32_sub();
        if atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(1).i32_ne().br_if(0);
        // As `int_to_str` counts: the magnitude (unsigned, so `MIN`
        // works), and its digits and the sign.
        s.local_get(n).i64_const(0).i64_lt_s().local_set(negative);
        s.i64_const(0)
            .local_get(n)
            .i64_sub()
            .local_get(n)
            .local_get(negative)
            .select()
            .local_tee(magnitude)
            .local_set(rest);
        s.local_get(negative).i32_const(1).i32_add().local_set(len);
        s.block(BlockType::Empty).loop_(BlockType::Empty);
        s.local_get(rest).i64_const(10).i64_lt_u().br_if(1);
        s.local_get(rest).i64_const(10).i64_div_u().local_set(rest);
        s.local_get(len).i32_const(1).i32_add().local_set(len);
        s.br(0).end().end();
        s.local_get(a).i32_load(mem(STR_LEN, 2)).local_set(len_a);
        // Room for them?
        s.local_get(a)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_load(mem(HDR_SIZE, 2));
        unmarked(&mut s, wipes);
        s.local_get(len_a)
            .local_get(len)
            .i32_add()
            .i32_const(STR_BYTES as i32)
            .i32_add()
            .i32_lt_u()
            .br_if(0);
        s.local_get(negative).if_(BlockType::Empty);
        s.local_get(a)
            .local_get(len_a)
            .i32_add()
            .i32_const(b'-' as i32)
            .i32_store8(mem(STR_BYTES, 0));
        s.end();
        s.local_get(a)
            .local_get(len_a)
            .local_get(len)
            .i32_add()
            .i32_store(mem(STR_LEN, 2));
        // Digits from the last one backwards.
        s.local_get(a)
            .local_get(len_a)
            .i32_add()
            .local_get(len)
            .i32_add()
            .i32_const(STR_BYTES as i32 - 1)
            .i32_add()
            .local_set(pos);
        s.loop_(BlockType::Empty);
        s.local_get(pos)
            .local_get(magnitude)
            .i64_const(10)
            .i64_rem_u()
            .i32_wrap_i64()
            .i32_const(b'0' as i32)
            .i32_add()
            .i32_store8(mem(0, 0));
        s.local_get(pos).i32_const(1).i32_sub().local_set(pos);
        s.local_get(magnitude)
            .i64_const(10)
            .i64_div_u()
            .local_tee(magnitude);
        s.i64_const(0).i64_ne().br_if(0);
        s.end();
        s.local_get(a).return_();
        s.end();
    }
    // Otherwise one new string with `a`'s bytes and the digits, given room
    // to grow as `str_concat` gives a long one, and `a` let go: the number
    // is never a string of its own.
    s.local_get(n).i64_const(0).i64_lt_s().local_set(negative);
    s.i64_const(0)
        .local_get(n)
        .i64_sub()
        .local_get(n)
        .local_get(negative)
        .select()
        .local_tee(magnitude)
        .local_set(rest);
    s.local_get(negative).i32_const(1).i32_add().local_set(len);
    s.block(BlockType::Empty).loop_(BlockType::Empty);
    s.local_get(rest).i64_const(10).i64_lt_u().br_if(1);
    s.local_get(rest).i64_const(10).i64_div_u().local_set(rest);
    s.local_get(len).i32_const(1).i32_add().local_set(len);
    s.br(0).end().end();
    s.local_get(a).i32_load(mem(STR_LEN, 2)).local_set(len_a);
    s.local_get(len_a)
        .local_get(len)
        .i32_add()
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_set(size);
    s.local_get(len_a).i32_const(STR_GROWS).i32_ge_u();
    s.if_(BlockType::Empty);
    s.local_get(size)
        .local_get(size)
        .i32_const(1)
        .i32_shr_u()
        .i32_add()
        .local_set(size);
    s.end();
    s.local_get(size).call(alloc).local_set(result);
    s.local_get(result)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(a)
        .i32_const(STR_BYTES as i32)
        .i32_add()
        .local_get(len_a)
        .memory_copy(0, 0);
    if wipes {
        carry_mark(&mut s, a, result);
    }
    if let Some(d) = drop_str {
        s.local_get(a).call(d);
    }
    s.local_get(negative).if_(BlockType::Empty);
    s.local_get(result)
        .local_get(len_a)
        .i32_add()
        .i32_const(b'-' as i32)
        .i32_store8(mem(STR_BYTES, 0));
    s.end();
    s.local_get(result)
        .local_get(len_a)
        .local_get(len)
        .i32_add()
        .i32_store(mem(STR_LEN, 2));
    s.local_get(result)
        .local_get(len_a)
        .i32_add()
        .local_get(len)
        .i32_add()
        .i32_const(STR_BYTES as i32 - 1)
        .i32_add()
        .local_set(pos);
    s.loop_(BlockType::Empty);
    s.local_get(pos)
        .local_get(magnitude)
        .i64_const(10)
        .i64_rem_u()
        .i32_wrap_i64()
        .i32_const(b'0' as i32)
        .i32_add()
        .i32_store8(mem(0, 0));
    s.local_get(pos).i32_const(1).i32_sub().local_set(pos);
    s.local_get(magnitude)
        .i64_const(10)
        .i64_div_u()
        .local_tee(magnitude);
    s.i64_const(0).i64_ne().br_if(0);
    s.end();
    s.local_get(result).end();
    f
}

/// Whether `ty` is the prelude's `Secret`, whose memory is filled with zeros
/// when it is freed (SPEC §4). In a program with a `Secret` of its own, the
/// prelude's has another name.
fn is_secret(types: &Types, adts: &[AdtDef], ty: Ty) -> bool {
    let TyKind::Adt(a, _) = types.kind(ty) else {
        return false;
    };
    secret_adt(adts, *a)
}

/// Whether ADT `a` is the prelude's `Secret`.
pub(crate) fn secret_adt(adts: &[AdtDef], a: usize) -> bool {
    let renamed = |name: &str| name.strip_prefix(crate::PRELUDE_PREFIX) == Some("Secret");
    let name = &adts[a].name;
    renamed(name) || (name == "Secret" && !adts.iter().any(|d| renamed(&d.name)))
}

/// Whether values of `ty` are reference-counted heap objects: strings,
/// closures, structs, enums, tasks and channels.
pub(crate) fn managed(types: &Types, ty: Ty) -> bool {
    match types.kind(ty) {
        TyKind::Str | TyKind::Fn(..) => true,
        // Listeners and connections are host handles, closed explicitly.
        TyKind::Adt(a, _) => *a != LISTENER && *a != CONN,
        _ => false,
    }
}

/// Which locals of `f` own their value: parameters (callers pass owned
/// references), variables, pattern bindings, `match` scrutinees and the
/// `ensures` result. Compiler temporaries only pass values along.
/// The reuse locals of the `match` expressions in `e`.
/// Calls `f` with the arithmetic site (division by zero, overflow, a shift
/// out of range) of each operator in `e` that has one.
fn arith_sites(
    e: &TExpr,
    arith: &HashMap<(SiteKind, u32, usize, usize), u32>,
    ranges: &Ranges,
    f: &mut dyn FnMut(u32),
) {
    // Only the operators that check: a comparison made by the compiler
    // may share its position with one (a `for` loop's `<` and `+`).
    let kinds: &[SiteKind] = match &e.kind {
        TExprKind::Binary(BinOp::Div | BinOp::Rem, l, _) if l.ty == Types::INT => {
            &[SiteKind::Divide, SiteKind::Overflow]
        }
        TExprKind::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul, l, _) if l.ty == Types::INT => {
            &[SiteKind::Overflow]
        }
        TExprKind::Unary(UnOp::Neg, x) if x.ty == Types::INT => &[SiteKind::Overflow],
        TExprKind::Num(op, _) if op.is_shift() => &[SiteKind::Shift],
        _ => &[],
    };
    for kind in kinds {
        if let Some(site) = arith_site(arith, ranges, *kind, e) {
            f(site);
        }
    }
    for_each_child_ref(e, &mut |c| arith_sites(c, arith, ranges, f));
}

/// The site of the `kind` check (division by zero, overflow, a shift out of
/// range) of the arithmetic `e`, unless it has none: none was made for it, or the range
/// analysis proved the check cannot fail.
fn arith_site(
    arith: &HashMap<(SiteKind, u32, usize, usize), u32>,
    ranges: &Ranges,
    kind: SiteKind,
    e: &TExpr,
) -> Option<u32> {
    let proved = match kind {
        SiteKind::Divide => ranges.nonzero_divisor(e),
        SiteKind::Shift => ranges.shift_in_range(e),
        _ => ranges.no_overflow(e),
    };
    if proved {
        return None;
    }
    arith
        .get(&(kind, e.span.file, e.span.line, e.span.col))
        .copied()
}

/// An `Int` known when compiling: a literal, or the negation of one.
/// `l && r` as `lo <= x && x <= hi`, for an `Int` variable `x` and
/// constants with `lo <= hi`: each side a comparison of `x` with a constant
/// (`>=`, `>`, `<=` or `<`, either way round), one a lower bound and the
/// other an upper.
fn int_range(l: &TExpr, r: &TExpr) -> Option<(u32, i64, i64)> {
    // The variable, and the bound: `Ok` a lower one, `Err` an upper.
    fn bound(e: &TExpr) -> Option<(u32, Result<i64, i64>)> {
        let TExprKind::Binary(op, a, b) = &e.kind else {
            return None;
        };
        let (var, c, op) = match (&a.kind, const_int(b), &b.kind, const_int(a)) {
            (TExprKind::Local(v), Some(c), _, _) if a.ty == Types::INT => (*v, c, *op),
            // `c op x` is `x op' c`.
            (_, _, TExprKind::Local(v), Some(c)) if b.ty == Types::INT => {
                let flipped = match op {
                    BinOp::Lt => BinOp::Gt,
                    BinOp::Le => BinOp::Ge,
                    BinOp::Gt => BinOp::Lt,
                    BinOp::Ge => BinOp::Le,
                    _ => return None,
                };
                (*v, c, flipped)
            }
            _ => return None,
        };
        let b = match op {
            BinOp::Ge => Ok(c),
            BinOp::Gt => Ok(c.checked_add(1)?),
            BinOp::Le => Err(c),
            BinOp::Lt => Err(c.checked_sub(1)?),
            _ => return None,
        };
        Some((var, b))
    }
    let ((v, a), (w, b)) = (bound(l)?, bound(r)?);
    let (lo, hi) = match (a, b) {
        (Ok(lo), Err(hi)) | (Err(hi), Ok(lo)) => (lo, hi),
        _ => return None,
    };
    (v == w && lo <= hi).then_some((v, lo, hi))
}

/// `l && r` as `0 <= x && x < a.len()`, or `l || r` as `x < 0 || x >=
/// a.len()` (either way round), for an `Int` variable `x` and the length of
/// an array that is a variable: `x`, and the length. Reading it is harmless
/// where `l` alone would have decided.
fn index_test<'a>(op: BinOp, l: &'a TExpr, r: &'a TExpr) -> Option<(u32, &'a TExpr)> {
    // `x op e`, whichever side `x` is on.
    fn sides(e: &TExpr) -> Option<(u32, BinOp, &TExpr)> {
        let TExprKind::Binary(op, a, b) = &e.kind else {
            return None;
        };
        if a.ty != Types::INT {
            return None;
        }
        match (&a.kind, &b.kind) {
            (TExprKind::Local(x), _) => Some((*x, *op, b)),
            (_, TExprKind::Local(x)) => {
                let flipped = match op {
                    BinOp::Lt => BinOp::Gt,
                    BinOp::Le => BinOp::Ge,
                    BinOp::Gt => BinOp::Lt,
                    BinOp::Ge => BinOp::Le,
                    _ => return None,
                };
                Some((*x, flipped, a))
            }
            _ => None,
        }
    }
    let ((x, low, zero), (y, high, len)) = (sides(l)?, sides(r)?);
    let is_len = matches!(&len.kind, TExprKind::ArrayOp(ArrayOp::Len, args, _)
        if matches!(args[0].kind, TExprKind::Local(_)));
    let index = match op {
        BinOp::And => (low, high) == (BinOp::Ge, BinOp::Lt),
        BinOp::Or => (low, high) == (BinOp::Lt, BinOp::Ge),
        _ => false,
    };
    (x == y && is_len && index && const_int(zero) == Some(0)).then_some((x, len))
}

/// Whether the arguments of a `raw_scan` are those `ayu.bytes_scan_text` is
/// for: [`TEXT_ENDS`], and an upper bound that is above the lower one and at
/// most 256 whichever way it is decided.
fn scans_text(args: &[TExpr]) -> bool {
    fn high(e: &TExpr) -> bool {
        match &e.kind {
            TExprKind::Block(head, Some(e)) if head.is_empty() => high(e),
            TExprKind::If(_, a, Some(b)) => high(a) && high(b),
            _ => const_int(e).is_some_and(|n| (TEXT_ENDS[2] + 1..=256).contains(&n)),
        }
    }
    let known = [&args[2], &args[3], &args[4]].map(const_int);
    known == TEXT_ENDS.map(Some) && high(&args[5])
}

fn const_int(e: &TExpr) -> Option<i64> {
    match &e.kind {
        TExprKind::Int(n) => Some(*n),
        TExprKind::Unary(UnOp::Neg, x) => match x.kind {
            TExprKind::Int(n) => n.checked_neg(),
            _ => None,
        },
        _ => None,
    }
}

/// The values of `x` for which `x op c` (`c op x` when `left`) fits in an
/// Int: an interval, which may reach past an Int's range on either side.
fn fitting_operand(op: BinOp, c: i64, left: bool) -> (i128, i128) {
    let (min, max, c) = (i64::MIN as i128, i64::MAX as i128, c as i128);
    // Rounding toward negative and positive infinity, for a product's bounds.
    let floor = |a: i128, b: i128| {
        let q = a / b;
        if a % b != 0 && (a < 0) != (b < 0) {
            q - 1
        } else {
            q
        }
    };
    let ceil = |a: i128, b: i128| -floor(-a, b);
    match op {
        BinOp::Add => (min - c, max - c),
        BinOp::Sub if left => (c - max, c - min),
        BinOp::Sub => (min + c, max + c),
        _ if c == 0 => (min, max),
        _ if c > 0 => (ceil(min, c), floor(max, c)),
        _ => (ceil(max, c), floor(min, c)),
    }
}

/// Whether calls of `f` are expanded in place: a function of numbers that
/// only compares them, negates them, chooses, and uses the operations that
/// are one instruction (`Int.compare`, a `max`, a rotation made of shifts).
/// Such a body allocates nothing and counts no reference, so the call
/// leaves nothing behind but its result; and it is small, so the program
/// does not grow. The one thing in it that can fail is a unary `-` of an
/// `Int` that may be `MIN` (SPEC §4): expanded in place, it fails at its
/// own site, which names `f`, as it would in a call of `f`. (Only a
/// backtrace would show the call, or a trace: expanded in place, it has
/// no span of its own, so a module with trace points expands only where
/// it is built to, [`Options::expand`].)
///
/// With `results`, `f` returns a `Result` or an `Option` without its cell
/// (see [`unboxed_variants`]), and its body may also build one (`Ok(d)`),
/// hold a string literal, and call a function with such arguments (what
/// makes an `Err`): a check like `if d >= 0 && d <= 9 { Ok(d) } else {
/// Err("not a digit") }`, whose caller then tests a tag it can see being
/// set. A call in it stays a call.
fn inlinable(f: &TFunc, me: usize, results: bool) -> bool {
    let scalar = |t: Ty| {
        [
            Types::INT,
            Types::FLOAT,
            Types::FLOAT32,
            Types::BOOL,
            Types::CHAR,
        ]
        .contains(&t)
    };
    fn simple(e: &TExpr, params: u32, size: &mut u32, results: bool) -> bool {
        *size += 1;
        let ok = match &e.kind {
            // An argument of what the body returns.
            TExprKind::Str(_) | TExprKind::Unit => results,
            TExprKind::Int(_) | TExprKind::Float(_) | TExprKind::Char(_) | TExprKind::Bool(_) => {
                true
            }
            TExprKind::Local(i) | TExprKind::Move(i) => *i < params,
            // `+`, `-` and `*` fail only where they overflow, at their own
            // site, as `-x` does.
            TExprKind::Binary(op, ..) => matches!(
                op,
                BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Eq
                    | BinOp::Ne
                    | BinOp::Lt
                    | BinOp::Le
                    | BinOp::Gt
                    | BinOp::Ge
                    | BinOp::And
                    | BinOp::Or
            ),
            // `-x` fails only for `MIN`, at its own overflow site, which
            // the failure reports the same when expanded in place.
            TExprKind::Unary(..) => true,
            // One instruction each. A shift by a variable fails outside 0
            // to 63, at its own site, like `-x`.
            TExprKind::Num(..) => true,
            TExprKind::If(_, _, Some(_)) => true,
            TExprKind::Block(stmts, Some(_)) => stmts.is_empty(),
            _ => false,
        };
        let mut all = ok;
        if ok {
            for_each_child_ref(e, &mut |c| all &= simple(c, params, size, results));
        }
        all
    }
    // What a body that returns without a cell ends in, on each way through
    // it: a constructor or a call, of simple arguments. (A constructor's
    // own local is not used there, so the function's locals are not.)
    fn returns(e: &TExpr, params: u32, size: &mut u32) -> bool {
        *size += 1;
        match &e.kind {
            TExprKind::If(c, a, Some(b)) => {
                simple(c, params, size, false)
                    && returns(a, params, size)
                    && returns(b, params, size)
            }
            TExprKind::Block(stmts, Some(t)) => stmts.is_empty() && returns(t, params, size),
            TExprKind::Alloc {
                tag: Some(_),
                fields: args,
                ..
            }
            | TExprKind::Call(Callee::Func(_), args) => {
                args.iter().all(|a| simple(a, params, size, true))
            }
            _ => false,
        }
    }
    // A body of statements, for a function that returns without a cell:
    // variables, `?` (a `match` with a `return` in it), arithmetic, calls
    // and constructors, as in `let x = digit(a)?; let y = digit(b)?;
    // Ok(x * 10 + y)`. Nothing that belongs to the function it is written
    // in but its variables: no loop, closure, task or memory to reuse.
    fn plain(e: &TExpr, lent: &dyn Fn(u32) -> bool, size: &mut u32) -> bool {
        *size += 1;
        match &e.kind {
            TExprKind::ArrayOp(ArrayOp::Len | ArrayOp::Get(_) | ArrayOp::Word(_), xs, _)
                if lent_path(&xs[0], lent) =>
            {
                return [Types::INT, Types::FLOAT, Types::BOOL].contains(&e.ty)
                    && xs[1..].iter().all(|x| plain(x, lent, size));
            }
            TExprKind::Load {
                obj, take: false, ..
            } if lent_path(obj, lent) => return true,
            _ => {}
        }
        let ok = match &e.kind {
            TExprKind::Int(_)
            | TExprKind::Float(_)
            | TExprKind::Char(_)
            | TExprKind::Bool(_)
            | TExprKind::Unit
            | TExprKind::Str(_)
            | TExprKind::Local(_)
            | TExprKind::Move(_)
            | TExprKind::SetLocal(..)
            | TExprKind::Num(..)
            | TExprKind::Unary(..)
            | TExprKind::Binary(..)
            | TExprKind::If(..)
            | TExprKind::Block(..)
            | TExprKind::Return(Some(_))
            | TExprKind::Call(Callee::Func(_), _) => true,
            TExprKind::Alloc { tag, .. } => tag.is_some(),
            TExprKind::Match { reuse, arms, .. } => {
                reuse.is_none()
                    && arms
                        .iter()
                        .all(|a| a.restore.is_none() && a.put_back.is_none())
            }
            _ => false,
        };
        let mut all = ok;
        if ok {
            for_each_child_ref(e, &mut |c| all &= plain(c, lent, size));
        }
        all
    }
    // A body of statements as [`plain`] takes, with nothing in it but
    // numbers (and `()`, a statement's value): no string, constructor or
    // `match`. Nor a call of the function itself: expanded into itself, a
    // recursive one (`fib`) only grows, and ran 12% slower.
    //
    // A parameter that is lent (`lent`, an array or `Bytes` the function
    // only reads) may be read there too, by its length, an element of
    // numbers (`b.at(i)`) or eight of its bytes (`b.raw_word(i)`, whose
    // check is left out where it was proved in the function, as it is
    // then in each copy), or passed to a call: the call is given the
    // caller's value without a reference, and reading it needs none.
    //
    // So may what such a parameter holds, by its fields (`self.doc.tape`):
    // a field read where it is lent holds no reference either.
    fn lent_path(x: &TExpr, lent: &dyn Fn(u32) -> bool) -> bool {
        match &x.kind {
            TExprKind::Local(p) => lent(*p),
            TExprKind::Load {
                obj, take: false, ..
            } => lent_path(obj, lent),
            _ => false,
        }
    }
    fn numbers(e: &TExpr, me: usize, lent: &dyn Fn(u32) -> bool, size: &mut u32) -> bool {
        *size += 1;
        match &e.kind {
            TExprKind::ArrayOp(ArrayOp::Len | ArrayOp::Get(_) | ArrayOp::Word(_), xs, _)
                if lent_path(&xs[0], lent) =>
            {
                return [Types::INT, Types::FLOAT, Types::BOOL].contains(&e.ty)
                    && xs[1..].iter().all(|x| numbers(x, me, lent, size));
            }
            TExprKind::Load {
                obj, take: false, ..
            } if lent_path(obj, lent) => {
                return [Types::INT, Types::FLOAT, Types::BOOL].contains(&e.ty);
            }
            TExprKind::Call(Callee::Func(g), xs)
                if *g != me && xs.iter().any(|x| lent_path(x, lent)) =>
            {
                return xs
                    .iter()
                    .all(|x| lent_path(x, lent) || numbers(x, me, lent, size));
            }
            _ => {}
        }
        let number = [
            Types::INT,
            Types::FLOAT,
            Types::FLOAT32,
            Types::BOOL,
            Types::CHAR,
            Types::UNIT,
            Types::NEVER,
        ]
        .contains(&e.ty);
        let ok = number
            && matches!(
                e.kind,
                TExprKind::Int(_)
                    | TExprKind::Float(_)
                    | TExprKind::Char(_)
                    | TExprKind::Bool(_)
                    | TExprKind::Unit
                    | TExprKind::Local(_)
                    | TExprKind::Move(_)
                    | TExprKind::SetLocal(..)
                    | TExprKind::Num(..)
                    | TExprKind::Unary(..)
                    | TExprKind::Binary(..)
                    | TExprKind::If(..)
                    | TExprKind::Block(..)
                    | TExprKind::Return(Some(_))
                    | TExprKind::Call(Callee::Func(_), _)
            )
            && !matches!(e.kind, TExprKind::Call(Callee::Func(g), _) if g == me);
        let mut all = ok;
        if ok {
            for_each_child_ref(e, &mut |c| all &= numbers(c, me, lent, size));
        }
        all
    }
    let mut size = 0;
    let params = f.params.len() as u32;
    let mut whole = 0;
    // A parameter the function only reads, so its callers lend it.
    let params_n = f.params.len();
    let lent = |k: u32| (k as usize) < params_n && f.borrowed.get(k as usize) == Some(&true);
    // A body of statements that returns without a cell may also read such
    // a parameter: its length, a number in it, a field (`self.tape`), and
    // pass these to a call, as `json.Doc.as_int` does. Where it is
    // expanded, the caller lends its variable as to a call (see
    // `Expanded::find`).
    if results
        && !f.closure
        && !f.export
        && f.import.is_none()
        && f.test.is_none()
        && f.result_local.is_none()
        && f.requires.is_empty()
        && f.ensures.is_empty()
        && f.params
            .iter()
            .enumerate()
            .all(|(k, t)| scalar(*t) || lent(k as u32))
        && plain(&f.body, &lent, &mut whole)
        && whole <= INLINE_BODY
    {
        return true;
    }
    // A body of statements of numbers that returns a number, with early
    // `return`s: `let x = digit(a); if x < 0 { return -1 }; x * 10 + y`.
    // Its variables are numbers too, so nothing in it holds a reference.
    let mut statements = 0;
    if !results
        && !f.closure
        && !f.export
        && f.import.is_none()
        && f.test.is_none()
        // (A function whose `ensures` were all proved keeps the variable
        // that held its result for them, unused.)
        && f.requires.is_empty()
        && f.ensures.is_empty()
        && scalar(f.ret)
        && f.params.iter().enumerate().all(|(k, t)| scalar(*t) || lent(k as u32))
        // Other variables hold no value of their own: those of numbers
        // are read as numbers, and the others are where an element read
        // keeps its lent array (`b.at(i)`), with no reference.
        && numbers(&f.body, me, &lent, &mut statements)
        && statements <= INLINE_BODY
    {
        return true;
    }
    !f.closure
        && !f.export
        && f.import.is_none()
        && f.test.is_none()
        && f.result_local.is_none()
        && f.requires.is_empty()
        && f.ensures.is_empty()
        && f.params.iter().all(|t| scalar(*t))
        && if results {
            returns(&f.body, params, &mut size)
        } else {
            f.locals.is_empty() && scalar(f.ret) && simple(&f.body, params, &mut size, false)
        }
        && size <= 24
}

/// The most nodes a body of statements may have to be expanded in place
/// (see [`inlinable`]).
const INLINE_BODY: u32 = 160;
/// How deep expansions go inside one another, and the most locals they
/// may add to one function.
pub const INLINE_DEPTH: usize = 3;
pub const INLINE_LOCALS: u32 = 512;

/// The locals a function gets for the calls expanded in it.
struct Expanded<'a> {
    program: &'a TProgram,
    tys: &'a Types,
    inline: &'a [bool],
    /// Which code each function is, when the program has a dependency's.
    units: Option<&'a [Option<&'a str>]>,
    /// The functions being expanded, the one being compiled first: a
    /// function is not expanded inside itself.
    within: Vec<usize>,
    /// The first local given, and the next one free.
    first: u32,
    next: u32,
    locals: &'a mut Vec<(u32, ValType)>,
    /// For each call expanded, the first of its locals: the callee's
    /// parameters, then its variables.
    slots: &'a mut HashMap<*const TExpr, u32>,
    /// The calls of a function that is small enough that are not expanded,
    /// and why, for `ayu check --costs` to say.
    refused: &'a mut HashMap<*const TExpr, Refused>,
    /// Which functions return without a cell (see [`unboxed_variants`]).
    unboxed: &'a [bool],
}

impl Expanded<'_> {
    /// Gives locals to the calls in `e` that are expanded, and to those in
    /// the bodies expanded for them: a call inside such a body has one set
    /// of locals however many times the body is expanded here, as no two
    /// of them run at once.
    fn find(&mut self, e: &TExpr) {
        let program = self.program;
        let unboxed = self.unboxed;
        let mut calls = Vec::new();
        inline_calls(e, &mut |call, g| {
            // A body that returns without a cell is given a parameter that
            // is not a number only as the caller's variable, which it lends
            // (see [`inlinable`]): the body may go straight to the arms of
            // a `match`, past where a moved one would be dropped.
            let lends = !unboxed[g]
                || match &call.kind {
                    TExprKind::Call(_, args) => {
                        args.iter().zip(&program.funcs[g].params).all(|(a, t)| {
                            !managed(self.tys, *t) || matches!(a.kind, TExprKind::Local(_))
                        })
                    }
                    _ => false,
                };
            if lends {
                calls.push((call as *const TExpr, g));
            }
        });
        for (call, g) in calls {
            let callee = &program.funcs[g];
            let wanted = (callee.params.len() + callee.locals.len()) as u32;
            // Another owner's function keeps its frame.
            let crosses = self
                .units
                .is_some_and(|u| u[g].is_some() && u[g] != u[self.within[0]]);
            if !self.inline[g] || self.slots.contains_key(&call) || self.within.contains(&g) {
                continue;
            }
            let why = if crosses {
                Some(Refused::Dependency)
            } else if self.within.len() > INLINE_DEPTH {
                Some(Refused::Deep)
            } else if self.next - self.first + wanted > INLINE_LOCALS {
                Some(Refused::Locals)
            } else {
                None
            };
            if let Some(why) = why {
                self.refused.insert(call, why);
                continue;
            }
            self.slots.insert(call, self.next);
            for t in callee.params.iter().chain(&callee.locals) {
                self.locals
                    .push((1, val_type(self.tys, *t).unwrap_or(ValType::I32)));
                self.next += 1;
            }
            self.within.push(g);
            self.find(&callee.body);
            self.within.pop();
        }
    }
}

impl Expanded<'_> {
    /// Gives locals to the calls in `e` of the closure in variable `k`,
    /// whose body is function `c` (see [`closure_inlinable`]): the body's
    /// parameters, the closure first, then its variables.
    fn closure_calls(&mut self, e: &TExpr, k: u32, c: usize) {
        if let TExprKind::CallClosure { callee, .. } = &e.kind
            && matches!(callee.kind, TExprKind::Local(v) | TExprKind::Move(v) if v == k)
        {
            let program = self.program;
            let body = &program.funcs[c];
            let wanted = (body.params.len() + body.locals.len()) as u32;
            if self.next - self.first + wanted <= INLINE_LOCALS {
                self.slots.insert(e as *const TExpr, self.next);
                for t in body.params.iter().chain(&body.locals) {
                    self.locals
                        .push((1, val_type(self.tys, *t).unwrap_or(ValType::I32)));
                    self.next += 1;
                }
                // And to the calls the body makes that are expanded: a
                // function used as a value, `xs.map(triple)`, is the
                // closure `fn(x) { triple(x) }`.
                self.within.push(c);
                self.find(&body.body);
                self.within.pop();
            }
        }
        for_each_child_ref(e, &mut |x| self.closure_calls(x, k, c));
    }
}

/// The most nodes a closure's body may have to be expanded in place.
const CLOSURE_BODY: u32 = 40;

/// Whether the body of the closure `f` is put in place of its call in a
/// function compiled for that closure (see [`Known`]): `fn(x) { x * 3 + r }`
/// in `xs.map(...)`. There the call is already one by name; what is left
/// of it is the call itself, once an element, which Wasmtime does not
/// expand.
///
/// The body is arithmetic, comparisons and choices of numbers, over its
/// parameters, the numbers in their fields and the numbers it captured:
/// nothing that allocates or counts a reference. Given `inline`, it may also
/// call a function whose calls are expanded in place (see [`inlinable`]),
/// with such arguments: `fn(x) { triple(x) }`, which is what `triple` is as
/// a value. Measured over `map` of a million numbers: 875 µs with `triple`
/// before, 580 as with `fn(x) { x * 3 }`. A parameter that
/// is not a number is only read through its fields, never moved, so the
/// call lends it (see `CallClosure`), and is put in place only where the
/// argument can be lent. What can fail in it (an overflow, a division by
/// zero) fails at its own site, which names the closure as before.
fn closure_inlinable(f: &TFunc, inline: Option<&[bool]>) -> bool {
    let scalar = |t: Ty| {
        [
            Types::INT,
            Types::FLOAT,
            Types::FLOAT32,
            Types::BOOL,
            Types::CHAR,
        ]
        .contains(&t)
    };
    fn simple(
        e: &TExpr,
        scalar: &dyn Fn(Ty) -> bool,
        inline: Option<&[bool]>,
        size: &mut u32,
    ) -> bool {
        *size += 1;
        // A number in a field of a parameter (`r.cat`): read where the
        // argument is, which the caller holds (see `CallClosure`).
        if let TExprKind::Load { obj, .. } = &e.kind
            && matches!(obj.kind, TExprKind::Local(i) if i > 0)
        {
            return scalar(e.ty);
        }
        let ok = match &e.kind {
            TExprKind::Int(_) | TExprKind::Float(_) | TExprKind::Char(_) | TExprKind::Bool(_) => {
                true
            }
            // Not the closure itself, which only the first statements read.
            TExprKind::Local(i) | TExprKind::Move(i) => *i > 0,
            // Of numbers: every part of the body is one (below).
            TExprKind::Binary(..) | TExprKind::Unary(..) | TExprKind::Num(..) => true,
            TExprKind::If(_, _, Some(_)) => true,
            TExprKind::Block(stmts, Some(_)) => stmts.is_empty(),
            TExprKind::Call(Callee::Func(g), _) => inline.is_some_and(|i| i[*g]),
            _ => false,
        };
        let mut all = ok && scalar(e.ty);
        if all {
            for_each_child_ref(e, &mut |c| all &= simple(c, scalar, inline, size));
        }
        all
    }
    // What a closure's function starts with: each captured value read out
    // of the closure into a variable.
    let captured = |e: &TExpr| match &e.kind {
        TExprKind::SetLocal(_, v) => matches!(
            &v.kind,
            TExprKind::Load { obj, take: false, .. } if matches!(obj.kind, TExprKind::Local(0))
        ),
        _ => false,
    };
    let mut size = 0;
    f.closure
        && f.requires.is_empty()
        && f.ensures.is_empty()
        && f.result_local.is_none()
        && scalar(f.ret)
        && (1..f.params.len() as u32).all(|p| !moves(&f.body, p))
        && f.locals.iter().all(|t| scalar(*t))
        && match &f.body.kind {
            TExprKind::Block(stmts, Some(tail)) if !stmts.is_empty() => {
                stmts.iter().all(captured) && simple(tail, &scalar, inline, &mut size)
            }
            _ => simple(&f.body, &scalar, inline, &mut size),
        }
        && size <= CLOSURE_BODY
}

/// Whether `f` is the prelude's `map` from an `Array[Float]` to an
/// `Array[Float]`, compiled for the closure `c` whose body is arithmetic of
/// Floats alone: `+ - * /`, unary `-`, `sqrt`, `abs`, `floor`, `ceil` and
/// `trunc` of the element, constants and Floats it captured (not `min` and
/// `max`, which a processor without an instruction for them gets by other
/// steps for two Floats than for one, so a NaN's bits could differ). If
/// so, the body: [`Ctx::float_map`] writes the loop for it, two elements an
/// instruction of Wasm's 128-bit vectors.
///
/// Each of those is one instruction with one result for a lane as for a
/// single Float (IEEE 754, which leaves nothing to choose but a NaN's
/// bits, and those come out of the same rule either way), and each
/// element's result depends on that element alone, so the array is the one
/// the loop in the prelude makes. Nothing in such a body can fail.
fn float_map<'a>(tys: &Types, f: &TFunc, c: &'a TFunc) -> Option<(&'a TExpr, Ty)> {
    fn arithmetic(e: &TExpr, t: Ty) -> bool {
        let ok = e.ty == t
            && match &e.kind {
                TExprKind::Float(_) => true,
                TExprKind::Local(i) | TExprKind::Move(i) => *i > 0,
                TExprKind::Binary(op, ..) => {
                    matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div)
                }
                TExprKind::Unary(UnOp::Neg, _) => true,
                TExprKind::Num(op, _) => matches!(
                    op,
                    NumOp::Sqrt | NumOp::Abs | NumOp::Floor | NumOp::Ceil | NumOp::Trunc
                ),
                TExprKind::Block(stmts, Some(_)) => stmts.is_empty(),
                _ => false,
            };
        let mut all = ok;
        if ok {
            for_each_child_ref(e, &mut |c| all &= arithmetic(c, t));
        }
        all
    }
    // Floats, two to an instruction, or Float32s, four.
    let t = match c.params.get(1) {
        Some(&t) if t == Types::FLOAT || t == Types::FLOAT32 => t,
        _ => return None,
    };
    let floats = |a: Ty| matches!(tys.kind(a), TyKind::Adt(a, xs) if *a == crate::typeck::ARRAY && xs[..] == [t]);
    if !(f.prelude
        && f.name.starts_with("array_map[")
        && f.params.len() == 2
        && floats(f.params[0])
        && floats(f.ret)
        && closure_inlinable(c, None)
        && c.params.len() == 2
        && c.locals.iter().all(|l| *l == t))
    {
        return None;
    }
    let tail = match &c.body.kind {
        TExprKind::Block(stmts, Some(tail)) if !stmts.is_empty() => tail,
        _ => &c.body,
    };
    arithmetic(tail, t).then_some((&c.body, t))
}

/// The function the closure `c` calls with its arguments as they are and
/// nothing else (`fn(a, b) { by_value(a, b) }`, what a function named
/// where a closure goes is), if it is one.
fn forwarded(c: &TFunc) -> Option<usize> {
    if !c.closure || !c.requires.is_empty() || !c.ensures.is_empty() || c.result_local.is_some() {
        return None;
    }
    let call = match &c.body.kind {
        TExprKind::Block(stmts, Some(tail)) if stmts.is_empty() => tail,
        _ => &c.body,
    };
    let TExprKind::Call(Callee::Func(h), args) = &call.kind else {
        return None;
    };
    let passed = args.len() + 1 == c.params.len()
        && args.iter().enumerate().all(|(k, a)| {
            matches!(a.kind, TExprKind::Local(i) | TExprKind::Move(i) if i == k as u32 + 1)
        });
    passed.then_some(*h)
}

/// Whether `e` moves variable `v` (gives its reference away).
fn moves(e: &TExpr, v: u32) -> bool {
    let mut found = matches!(e.kind, TExprKind::Move(i) if i == v);
    for_each_child_ref(e, &mut |c| found |= moves(c, v));
    found
}

/// Calls `found` with each call of a function in `e`, and the function.
fn inline_calls(e: &TExpr, found: &mut dyn FnMut(&TExpr, usize)) {
    if let TExprKind::Call(Callee::Func(g), _) = &e.kind {
        found(e, *g);
    }
    for_each_child_ref(e, &mut |c| inline_calls(c, found));
}

/// Whether a function with this body has a school to end: only a `spawn`, a
/// `school` block or a task given to it (by a call or a `join`) puts a task
/// in one, and each of those is a `school` block or has the type `Task`.
fn has_school(types: &Types, e: &TExpr) -> bool {
    if matches!(e.kind, TExprKind::School { .. } | TExprKind::Spawn { .. })
        || matches!(types.kind(e.ty), TyKind::Adt(a, _) if *a == crate::typeck::TASK)
    {
        return true;
    }
    let mut found = false;
    for_each_child_ref(e, &mut |c| found = found || has_school(types, c));
    found
}

/// Functions compiled once more for a closure they are called with.
///
/// `xs.map(fn(x) { x * 3 })` calls the prelude's `array_map` with a closure
/// whose body is known where the call is written. `array_map` itself calls
/// its `f` through the function table, which costs a load, a check of the
/// type and a call the processor must guess. So such a function is compiled
/// a second time for that closure, with the call of `f` a call of the
/// closure's body by name, and the call site calls that one. The closure is
/// still made and passed, since its body reads what it captured from it; and
/// what the function does is the same, instruction for instruction, but for
/// that call.
///
/// A function gets this when it is the prelude's or a standard package's,
/// it is small, and a parameter of a function type is called in it and never
/// assigned. The argument is a closure literal, or a variable set once in
/// the calling function, to a closure literal.
#[derive(Default)]
struct Known {
    /// For each function, the parameters it may be compiled for.
    param: Vec<Vec<u32>>,
    /// For each function, its variables that hold a closure whose body is
    /// known: set once, to a closure literal.
    closures: Vec<HashMap<u32, usize>>,
    /// The functions compiled again, each with the closure body known for
    /// each of its `param` (or none), in the order they are compiled.
    order: Vec<(usize, Vec<Option<usize>>)>,
    at: HashMap<(usize, Vec<Option<usize>>), u32>,
    /// The Wasm index of the first of them.
    first: u32,
}

/// The most nodes a function compiled again may have: the program grows by
/// a copy of it for each closure.
const KNOWN_MAX: usize = 200;

/// The most variants a type has for [`Ctx::arms`] to name an arm for each.
const ARMS_MAX: usize = 4;

impl Known {
    fn find(
        program: &TProgram,
        live: &[bool],
        unboxed: &[bool],
        inline: &[bool],
        imported: impl Fn(usize) -> bool,
    ) -> Known {
        let param: Vec<Vec<u32>> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(g, f)| {
                // The prelude's and the standard packages': code that runs
                // for its caller (`owners::unit`). A package's own function
                // is named once in the module, which is how the host tells
                // whose code a frame is (SPEC §12.5).
                let shared = crate::owners::unit(f).is_none();
                let plain = shared
                    && live[g]
                    && !f.export
                    && !f.ready
                    && !f.closure
                    && f.test.is_none()
                    && f.import.is_none()
                    && !imported(g)
                    && f.ensures.is_empty()
                    && !unboxed[g]
                    && !inline[g];
                if !plain {
                    return Vec::new();
                }
                let mut size = 0;
                let mut assigned = HashSet::new();
                let mut called = HashSet::new();
                fn walk(
                    e: &TExpr,
                    size: &mut usize,
                    assigned: &mut HashSet<u32>,
                    called: &mut HashSet<u32>,
                ) {
                    *size += 1;
                    match &e.kind {
                        TExprKind::SetLocal(i, _) => {
                            assigned.insert(*i);
                        }
                        TExprKind::CallClosure { callee, .. } => {
                            if let TExprKind::Local(v) | TExprKind::Move(v) = callee.kind {
                                called.insert(v);
                            }
                        }
                        _ => {}
                    }
                    for_each_child_ref(e, &mut |c| walk(c, size, assigned, called));
                }
                walk(&f.body, &mut size, &mut assigned, &mut called);
                for (_, c) in &f.requires {
                    walk(c, &mut size, &mut assigned, &mut called);
                }
                if size > KNOWN_MAX {
                    return Vec::new();
                }
                (0..f.params.len() as u32)
                    .filter(|k| called.contains(k) && !assigned.contains(k))
                    .collect()
            })
            .collect();
        let closures: Vec<HashMap<u32, usize>> = program
            .funcs
            .iter()
            .map(|f| {
                let mut sets: HashMap<u32, (usize, Option<usize>)> = HashMap::new();
                fn walk(e: &TExpr, sets: &mut HashMap<u32, (usize, Option<usize>)>) {
                    if let TExprKind::SetLocal(i, v) = &e.kind {
                        let entry = sets.entry(*i).or_insert((0, None));
                        entry.0 += 1;
                        if let TExprKind::MakeClosure { func, .. } = v.kind {
                            entry.1 = Some(func);
                        }
                    }
                    for_each_child_ref(e, &mut |c| walk(c, sets));
                }
                walk(&f.body, &mut sets);
                for (_, c) in f.requires.iter().chain(&f.ensures) {
                    walk(c, &mut sets);
                }
                sets.into_iter()
                    .filter(|(i, (times, _))| *times == 1 && *i >= f.params.len() as u32)
                    .filter_map(|(i, (_, func))| Some((i, func?)))
                    .collect()
            })
            .collect();
        let mut known = Known {
            param,
            closures,
            ..Known::default()
        };
        fn calls(e: &TExpr, known: &mut Known, caller: usize) {
            if let TExprKind::Call(Callee::Func(g), args) = &e.kind
                && let Some(key) = known.key(*g, args, &known.closures[caller])
                && !known.at.contains_key(&(*g, key.clone()))
            {
                known.at.insert((*g, key.clone()), known.order.len() as u32);
                known.order.push((*g, key));
            }
            for_each_child_ref(e, &mut |x| calls(x, known, caller));
        }
        for (i, f) in program.funcs.iter().enumerate() {
            if !live[i] {
                continue;
            }
            calls(&f.body, &mut known, i);
            for (_, c) in f.requires.iter().chain(&f.ensures) {
                calls(c, &mut known, i);
            }
        }
        known
    }

    /// The closure bodies a call of `g` with `args` is known to pass for
    /// each of its `param`, if it is known to pass any.
    fn key(
        &self,
        g: usize,
        args: &[TExpr],
        closures: &HashMap<u32, usize>,
    ) -> Option<Vec<Option<usize>>> {
        let key: Vec<Option<usize>> = self.param[g]
            .iter()
            .map(|k| closure_of(&args[*k as usize], closures))
            .collect();
        key.iter().any(Option::is_some).then_some(key)
    }

    /// The Wasm index of function `g` compiled for the closure bodies `key`.
    fn index(&self, g: usize, key: Vec<Option<usize>>) -> Option<u32> {
        self.at.get(&(g, key)).map(|j| self.first + j)
    }
}

/// The body of the closure that `e` is, if that is known where it is
/// written: a closure literal, or one of `closures`.
fn closure_of(e: &TExpr, closures: &HashMap<u32, usize>) -> Option<usize> {
    match &e.kind {
        TExprKind::MakeClosure { func, .. } => Some(*func),
        TExprKind::Local(v) | TExprKind::Move(v) => closures.get(v).copied(),
        _ => None,
    }
}

/// The fewest literal arms a `match` looks its arm up among (see
/// [`Ctx::chosen_arms`]). With fewer, trying them in turn is as fast or
/// faster: the branches of arms seldom taken are predicted, where the jump
/// of a table to an arm that changes each time is not. Measured over 12
/// million values drawn at random, in turn against looked up: an `Int`
/// among 4 arms 81 ms against 100, among 16 108 against 115, among 32 122
/// against 118, among 64 160 against 123; a string 145 against 149, 213
/// against 203, 215 against 222, 263 against 250. Where the values come in
/// an order that repeats, trying in turn stays ahead for longer.
const LOOKUP_ARMS: usize = 32;

/// Pushes what `found` pushes for the one of `among` that `equal` says the
/// value is, or `none`: `among` is in the order of `less`, which says
/// whether the value comes before one of them, and what is left is halved
/// until three or fewer are compared one by one.
fn search<T>(
    s: &mut InstructionSink<'_>,
    among: &[T],
    none: i32,
    equal: &dyn Fn(&mut InstructionSink<'_>, &T),
    less: &dyn Fn(&mut InstructionSink<'_>, &T),
    found: &dyn Fn(&mut InstructionSink<'_>, &T),
) {
    let result = BlockType::Result(ValType::I32);
    if among.len() <= 3 {
        for x in among {
            equal(s, x);
            s.if_(result);
            found(s, x);
            s.else_();
        }
        s.i32_const(none);
        for _ in among {
            s.end();
        }
        return;
    }
    let mid = among.len() / 2;
    less(s, &among[mid]);
    s.if_(result);
    search(s, &among[..mid], none, equal, less, found);
    s.else_();
    search(s, &among[mid..], none, equal, less, found);
    s.end();
}

/// The key of a name in [`Ctx::str_choose`]: its first eight bytes as a
/// little-endian load gives them; for a name of five to seven, the first
/// four and the last four, which overlap.
fn str_key(bytes: &[u8]) -> u64 {
    let word = |at: usize, n: usize| {
        bytes[at..at + n]
            .iter()
            .rev()
            .fold(0u64, |acc, b| acc << 8 | *b as u64)
    };
    match bytes.len() {
        n @ 0..=4 => word(0, n),
        n @ 5..=7 => word(0, 4) | word(n - 4, 4) << 32,
        _ => word(0, 8),
    }
}

/// The most arrays whose lengths are kept in locals at once.
const LENS_MAX: usize = 4;

/// The arrays that `lp`, a `while`, only pushes to, reads the length of and
/// reads elements of: `a = a.push(x)`, `a.len()` and `a.at(i)` are all it
/// says of `a`.
///
/// `push` reads the array's length and writes the new one, and the next
/// `push` waits for that write to read it again: in a loop that does little
/// else, that wait is most of each turn. Such a loop keeps the length in a
/// local instead and writes it to the array once, where the loop ends.
/// Nobody can see the difference: once a `push` has changed the array in
/// place nothing else holds it (it had one reference, and the loop gives
/// nobody another, since it never reads `a` as a value), and until then the
/// length in the array is the true one. A `push` that must copy or grow
/// writes the length first, for the copy to read.
///
/// The loop must end where the length is written: no `return` in it, and no
/// `break` or `continue` in the middle of a `push`, whose array is then
/// nowhere to write to. (A failure ends the task with its memory as it is,
/// and nothing reads it after.)
fn pushed_in(lp: &TExpr) -> Vec<u32> {
    struct Found {
        pushed: Vec<u32>,
        other: Vec<u32>,
        returns: bool,
    }
    fn leaves(e: &TExpr) -> bool {
        let mut found = matches!(
            e.kind,
            TExprKind::Return(_) | TExprKind::Break | TExprKind::Continue
        );
        for_each_child_ref(e, &mut |c| found |= leaves(c));
        found
    }
    fn walk(e: &TExpr, found: &mut Found) {
        match &e.kind {
            TExprKind::SetLocal(a, v)
                if matches!(&v.kind, TExprKind::ArrayOp(ArrayOp::Push(_), args, _)
                    if matches!(args[0].kind, TExprKind::Move(m) if m == *a)) =>
            {
                let TExprKind::ArrayOp(_, args, _) = &v.kind else {
                    unreachable!("matched above")
                };
                if leaves(&args[1]) {
                    found.other.push(*a);
                }
                found.pushed.push(*a);
                walk(&args[1], found);
            }
            TExprKind::ArrayOp(ArrayOp::Len, args, _)
                if matches!(args[0].kind, TExprKind::Local(_)) => {}
            TExprKind::ArrayOp(ArrayOp::Get(_), args, _)
                if matches!(args[0].kind, TExprKind::Local(_)) =>
            {
                walk(&args[1], found);
            }
            TExprKind::Local(a) | TExprKind::Move(a) => found.other.push(*a),
            TExprKind::SetLocal(a, v) => {
                found.other.push(*a);
                walk(v, found);
            }
            TExprKind::Return(_) => {
                found.returns = true;
                for_each_child_ref(e, &mut |c| walk(c, found));
            }
            _ => for_each_child_ref(e, &mut |c| walk(c, found)),
        }
    }
    let mut found = Found {
        pushed: Vec::new(),
        other: Vec::new(),
        returns: false,
    };
    walk(lp, &mut found);
    if found.returns {
        return Vec::new();
    }
    found.pushed.sort_unstable();
    found.pushed.dedup();
    found.pushed.retain(|a| !found.other.contains(a));
    found.pushed
}

/// Where a loop's count ends: a local, or the length of an array.
#[derive(Clone, Copy)]
enum End {
    Local(u32),
    Len(u32),
    Int(i64),
}

/// A loop that pushes to `array` at most once a round, and runs at most
/// `end - at` rounds (`end - at + 1` if `through`).
#[derive(Clone, Copy)]
struct Reserve {
    array: u32,
    /// The Wasm local the array's length is kept in (see [`pushed_in`]).
    len: u32,
    at: u32,
    end: End,
    through: bool,
    /// Whether every round pushes, and only the loop's condition ends it
    /// (no `break` or `return`): then it pushes exactly `end - at` times.
    every: bool,
}

/// The most elements a loop that pushes every round makes room for before
/// it starts (see [`Reserve::every`]): one that fails early has asked for
/// no more memory than this beyond what it used.
const RESERVE_AHEAD: i64 = 1 << 20;

/// `while at < end { ...; out = out.push(x); ...; at = at + 1 }` (or
/// `at <= end`, `end` a local, a constant or an array's length), where
/// `out`'s length is in a local through the loop (so nothing in it reads
/// `out` but the `push`, and nobody else comes to hold it: see
/// [`pushed_in`]), the rounds write `at` only by that step, which every
/// round takes, and leave `end` alone, and there is one `push` to `out` and
/// no loop in them, nor a `continue`. `array_map` is such a loop, and so is
/// every loop that builds an array from an `Array.with_capacity(n)`.
///
/// If, where it begins, `at >= 0`, `out` has one reference and at least
/// `end - at` free places (more than that for `<=`), every `push` of the loop has room and owns the
/// array, and the check a `push` makes (and the call it would make, which
/// keeps the loop's values out of registers) can go. The loop is written
/// twice, the other copy as it is.
fn reserved_in(e: &TExpr, kept: &[(u32, u32, bool)]) -> Option<Reserve> {
    let TExprKind::While(cond, body) = &e.kind else {
        return None;
    };
    let TExprKind::Binary(op @ (BinOp::Lt | BinOp::Le), l, r) = &cond.kind else {
        return None;
    };
    let through = *op == BinOp::Le;
    let TExprKind::Local(at) = l.kind else {
        return None;
    };
    let end = match &r.kind {
        TExprKind::Local(x) => End::Local(*x),
        TExprKind::Int(n) => End::Int(*n),
        TExprKind::ArrayOp(ArrayOp::Len, args, _) => match args[0].kind {
            TExprKind::Local(x) => End::Len(x),
            _ => return None,
        },
        _ => return None,
    };
    let TExprKind::Block(head, rest) = &body.kind else {
        return None;
    };
    let step = |x: &TExpr| match &x.kind {
        TExprKind::SetLocal(y, v) if *y == at => matches!(&v.kind,
            TExprKind::Binary(BinOp::Add, a, b)
                if matches!(a.kind, TExprKind::Local(z) if z == at)
                    && matches!(b.kind, TExprKind::Int(1))),
        _ => false,
    };
    let top: Vec<&TExpr> = head.iter().chain(rest.as_deref()).collect();
    if top.iter().filter(|x| step(x)).count() != 1 {
        return None;
    }
    // What the rounds write, how many times each array is pushed to, and
    // whether there is a loop or a `continue` in them.
    #[derive(Default)]
    struct Seen {
        writes: Vec<u32>,
        pushes: Vec<u32>,
        loops: bool,
        exits: bool,
    }
    fn walk(e: &TExpr, seen: &mut Seen) {
        match &e.kind {
            TExprKind::SetLocal(x, v) => {
                if let TExprKind::ArrayOp(ArrayOp::Push(_), args, _) = &v.kind
                    && matches!(args[0].kind, TExprKind::Move(m) if m == *x)
                {
                    seen.pushes.push(*x);
                }
                seen.writes.push(*x);
            }
            TExprKind::Move(x) => seen.writes.push(*x),
            TExprKind::While(..) | TExprKind::ForChan { .. } | TExprKind::Continue => {
                seen.loops = true
            }
            TExprKind::Break | TExprKind::Return(_) => seen.exits = true,
            _ => {}
        }
        for_each_child_ref(e, &mut |c| walk(c, seen));
    }
    let mut seen = Seen::default();
    walk(body, &mut seen);
    let steps = seen.writes.iter().filter(|x| **x == at).count();
    let moves = match end {
        End::Local(x) | End::Len(x) => seen.writes.contains(&x),
        End::Int(_) => false,
    };
    if seen.loops || steps != 1 || moves {
        return None;
    }
    kept.iter().find_map(|&(a, len, _)| {
        // The push as a statement of the round itself, not in a branch.
        let pushed = |x: &&TExpr| {
            matches!(&x.kind, TExprKind::SetLocal(y, v) if *y == a
            && matches!(&v.kind, TExprKind::ArrayOp(ArrayOp::Push(_), ..)))
        };
        (a != at && seen.pushes.iter().filter(|x| **x == a).count() == 1).then_some(Reserve {
            array: a,
            len,
            at,
            end,
            through,
            every: !seen.exits && top.iter().any(pushed),
        })
    })
}

/// The most arrays that loops have made their own at once. A `set` of one
/// past these keeps its check and the call that copies a shared array, and
/// with that call in a loop Cranelift keeps no float in a register across
/// it: n-body (The Computer Language Benchmarks Game) sets six arrays, and
/// took twice as long with four.
const OWNED_MAX: usize = 16;

/// The most reads of arrays one loop takes the checks out of.
const INSIDE_MAX: usize = 8;

/// A counted loop (`for j in a..b`, as the type checker writes it) and the
/// reads in it of an array at `j`, or at `k + j` with a `k` the loop leaves
/// alone.
struct Counted<'a> {
    /// The locals of the count and of its end.
    at: u32,
    end: u32,
    /// Each read, its array, and `k`.
    reads: Vec<(&'a TExpr, u32, Option<u32>)>,
}

/// The reads of `e`, a `while`, whose index is in bounds every round when
/// it is in the first and the last, which is known before the loop runs:
/// `a.at(j)` and `a.at(k + j)` in `for j in from..to`, where the loop
/// assigns neither `a` nor `k` (nor gives `a` away), so `a` is as long and
/// `k` what it was in every round. The loop is then written twice: once
/// with these reads unchecked, for when `from >= 0`, `k >= 0` and
/// `k + to <= a.len()`, and once as it is, which fails at the round and the
/// read where it would have. Most loops over an array's indices are the
/// first kind, and a bounds check is two or three instructions of the five
/// or six a round of such a loop has.
///
/// Only a loop with no loop in it, so that no body is written four times.
fn in_bounds_of(e: &TExpr) -> Option<Counted<'_>> {
    let TExprKind::While(cond, body) = &e.kind else {
        return None;
    };
    let TExprKind::Binary(BinOp::Lt, l, r) = &cond.kind else {
        return None;
    };
    let (TExprKind::Local(at), TExprKind::Local(end)) = (&l.kind, &r.kind) else {
        return None;
    };
    // `now = at; at = at + 1; match now { j => ... }`.
    let TExprKind::Block(head, Some(rest)) = &body.kind else {
        return None;
    };
    let [first, second] = head.as_slice() else {
        return None;
    };
    let TExprKind::SetLocal(now, from) = &first.kind else {
        return None;
    };
    if !matches!(from.kind, TExprKind::Local(x) if x == *at) {
        return None;
    }
    let stepped = match &second.kind {
        TExprKind::SetLocal(x, step) if x == at => match &step.kind {
            TExprKind::Binary(BinOp::Add, a, b) => {
                matches!(a.kind, TExprKind::Local(x) if x == *at)
                    && matches!(b.kind, TExprKind::Int(1))
            }
            _ => false,
        },
        _ => false,
    };
    if !stepped {
        return None;
    }
    let TExprKind::Match { scrut, arms, .. } = &rest.kind else {
        return None;
    };
    let [arm] = arms.as_slice() else {
        return None;
    };
    let (TExprKind::Local(read), TPat::Bind(j), None, None, None) = (
        &scrut.kind,
        &arm.pat,
        &arm.guard,
        &arm.restore,
        &arm.put_back,
    ) else {
        return None;
    };
    if read != now {
        return None;
    }
    // What the rounds write, and whether there is a loop in them.
    fn written(e: &TExpr, out: &mut Vec<u32>, loops: &mut bool) {
        match &e.kind {
            TExprKind::SetLocal(x, _) | TExprKind::Move(x) => out.push(*x),
            TExprKind::While(..) | TExprKind::ForChan { .. } => *loops = true,
            _ => {}
        }
        for_each_child_ref(e, &mut |c| written(c, out, loops));
    }
    let (mut writes, mut loops) = (Vec::new(), false);
    written(&arm.body, &mut writes, &mut loops);
    if loops || [at, end, now, j].iter().any(|x| writes.contains(x)) {
        return None;
    }
    fn reads<'a>(
        e: &'a TExpr,
        j: u32,
        writes: &[u32],
        out: &mut Vec<(&'a TExpr, u32, Option<u32>)>,
    ) {
        if let TExprKind::ArrayOp(ArrayOp::Get(_), args, _) = &e.kind
            && let TExprKind::Local(a) = args[0].kind
            && !writes.contains(&a)
        {
            let local = |x: &TExpr| match x.kind {
                TExprKind::Local(l) => Some(l),
                _ => None,
            };
            let k = match &args[1].kind {
                TExprKind::Local(x) if *x == j => Some(None),
                TExprKind::Binary(BinOp::Add, l, r) => match (local(l), local(r)) {
                    (Some(k), Some(x)) | (Some(x), Some(k))
                        if x == j && k != j && !writes.contains(&k) =>
                    {
                        Some(Some(k))
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(k) = k {
                out.push((e, a, k));
            }
        }
        for_each_child_ref(e, &mut |c| reads(c, j, writes, out));
    }
    let mut found = Vec::new();
    reads(&arm.body, *j, &writes, &mut found);
    if found.is_empty() || found.len() > INSIDE_MAX {
        return None;
    }
    Some(Counted {
        at: *at,
        end: *end,
        reads: found,
    })
}

/// The arrays that `lp`, a `while`, sets elements of, and of which it says
/// nothing but `a = a.set(i, x)`, `a = a.push(x)`, `a.len()` and `a.at(i)`:
/// each with its type, and whether the loop pushes to it.
///
/// A `set` changes the array in place if nothing else holds it, and copies
/// it first otherwise; so each `set` reads the array's count of references,
/// and in a loop that does little else that is a good part of each turn.
/// Such a loop makes the array its own once, where it begins, and its `set`s
/// go without the check. An array that one variable alone holds stays so
/// until that variable is read as a value, which this loop does not do: it
/// only reads elements and the length, and gives the array to `set` and
/// `push`, which give back one held alone.
///
/// Where the array is shared when the loop begins, the copy that the first
/// `set` would make is made there; a loop that then sets nothing has made
/// it for nothing, and nobody can see that it did.
///
/// Such a loop that does not push keeps the array's length too: a `set`
/// leaves it as it is, and nothing else in the loop can change it. So it is
/// read once into a local, where the loop begins, and the bounds checks of
/// the loop's `at` and `set` compare with that local; read from the array,
/// it would be loaded again at each one, as the stores of the `set`s
/// between could have changed it for all the engine knows.
fn set_in(lp: &TExpr) -> Vec<(u32, Ty, bool)> {
    /// `v` in `a = v`, as an update of `a` in place: what runs first (the
    /// operands that read `a`, which are worked out before `a` is taken),
    /// and the `set` or `push` of `a`.
    fn update(a: u32, v: &TExpr) -> Option<(&[TExpr], &ArrayOp, &[TExpr])> {
        let (first, v) = match &v.kind {
            TExprKind::Block(first, Some(tail)) => (first.as_slice(), &**tail),
            _ => (&[][..], v),
        };
        match &v.kind {
            TExprKind::ArrayOp(op @ (ArrayOp::Set(_) | ArrayOp::Push(_)), args, _) if matches!(args[0].kind, TExprKind::Move(m) if m == a) => {
                Some((first, op, args))
            }
            _ => None,
        }
    }
    fn walk(e: &TExpr, set: &mut Vec<(u32, Ty)>, other: &mut Vec<u32>, pushed: &mut Vec<u32>) {
        match &e.kind {
            TExprKind::SetLocal(a, v) => match update(*a, v) {
                Some((first, op, args)) => {
                    if matches!(op, ArrayOp::Set(_)) {
                        set.push((*a, args[0].ty));
                    } else {
                        pushed.push(*a);
                    }
                    for x in first.iter().chain(&args[1..]) {
                        walk(x, set, other, pushed);
                    }
                }
                None => {
                    other.push(*a);
                    walk(v, set, other, pushed);
                }
            },
            TExprKind::ArrayOp(ArrayOp::Len, args, _)
                if matches!(args[0].kind, TExprKind::Local(_)) => {}
            TExprKind::ArrayOp(ArrayOp::Get(_) | ArrayOp::TakeAt(_), args, _)
                if matches!(args[0].kind, TExprKind::Local(_)) =>
            {
                walk(&args[1], set, other, pushed);
            }
            TExprKind::Local(a) | TExprKind::Move(a) => other.push(*a),
            _ => for_each_child_ref(e, &mut |c| walk(c, set, other, pushed)),
        }
    }
    let (mut set, mut other, mut pushed) = (Vec::new(), Vec::new(), Vec::new());
    walk(lp, &mut set, &mut other, &mut pushed);
    set.sort_unstable_by_key(|(a, _)| *a);
    set.dedup_by_key(|(a, _)| *a);
    set.retain(|(a, _)| !other.contains(a));
    set.into_iter()
        .map(|(a, ty)| (a, ty, pushed.contains(&a)))
        .collect()
}

/// For each loop in `e` that keeps lengths in locals ([`pushed_in`], and
/// [`set_in`] without a `push`): the arrays, a local from `local` for each
/// one's length, and whether the length is written back. An array whose
/// length a loop around already keeps is that loop's.
/// The structs a function builds that may take the memory of a variable of
/// the same type: `Map { index: index, ... }` in `insert`, which read
/// `self`'s fields out first. The variable must own its value and be
/// written and read only by statements of the body before the one the
/// struct is built in, so nothing reads it after (those statements run
/// once, in order). Where the struct is built, if the variable holds an
/// object that nothing else holds, its remaining fields are let go and its
/// memory is the new struct's, in place of freeing it where the function
/// returns and allocating again. The first such struct takes it; the
/// variable is empty after, and the others allocate.
///
/// A struct built of the variable's fields, `Mk { out: m.out, i: m.i + n,
/// ... }`, in the statement that reads the variable last, may take the
/// variable's memory too, when its fields hold every mention of the
/// variable there (`perceus::rebuilt_in`), also one in a tuple or a
/// variant (`(after, Expr { id: e.id, ... })`): its fields are worked
/// out first, into locals of their own, which each such struct comes with
/// (the value types of its fields).
///
/// So may one that is the variable's next value, in any statement: `p = P {
/// a: 1, b: p.b }`, as `p.a = 1` is.
///
/// In the order the body has them, so that the locals are the same in
/// every build.
fn shells_in(
    body: &TExpr,
    owners: &[bool],
    ty: &dyn Fn(u32) -> Ty,
    types: &Types,
    borrowed: &[bool],
    params: usize,
) -> Vec<(*const TExpr, u32, Option<Vec<ValType>>)> {
    let top: Vec<&TExpr> = match &body.kind {
        TExprKind::Block(head, rest) => head.iter().chain(rest.as_deref()).collect(),
        _ => vec![body],
    };
    fn mentions(e: &TExpr, out: &mut HashSet<u32>) {
        match &e.kind {
            TExprKind::Local(x) | TExprKind::Move(x) | TExprKind::SetLocal(x, _) => {
                out.insert(*x);
            }
            _ => {}
        }
        for_each_child_ref(e, &mut |c| mentions(c, out));
    }
    // The last statement each variable is in.
    let mut last: HashMap<u32, usize> = HashMap::new();
    for (k, stmt) in top.iter().enumerate() {
        let mut seen = HashSet::new();
        mentions(stmt, &mut seen);
        for x in seen {
            last.insert(x, k);
        }
    }
    fn allocs<'a>(e: &'a TExpr, out: &mut Vec<&'a TExpr>) {
        if let TExprKind::Alloc {
            tag: None, fields, ..
        } = &e.kind
            && fields.len() > 1
        {
            out.push(e);
        }
        for_each_child_ref(e, &mut |c| allocs(c, out));
    }
    let mut shells = Vec::new();
    let mut taken = HashSet::new();
    for (k, stmt) in top.iter().enumerate() {
        // A struct in the statement built of a variable read last here:
        // first, as that variable holds a value until it is built, where
        // one read last before may have been given away (`f(a)`).
        for x in 0..owners.len() as u32 {
            if !owners[x as usize] || last.get(&x) != Some(&k) {
                continue;
            }
            // (One for each way through the statement: see `rebuilt_in`.)
            for whole in crate::perceus::rebuilt_in(stmt, x, ty(x)) {
                if !taken.contains(&(whole as *const TExpr))
                    && !lent_after(whole, stmt, &top[k + 1..], borrowed, params)
                    && let Some(vts) = field_types(whole, types)
                {
                    shells.push((whole as *const TExpr, x, Some(vts)));
                    taken.insert(whole as *const TExpr);
                }
            }
        }
    }
    // `p = P { a: 1, b: p.b }`, wherever it is, also in a loop: `p` has
    // another value after.
    fn sets<'a>(e: &'a TExpr, out: &mut Vec<(&'a TExpr, u32, &'a TExpr)>) {
        if let TExprKind::SetLocal(x, v) = &e.kind {
            out.push((e, *x, v));
        }
        for_each_child_ref(e, &mut |c| sets(c, out));
    }
    let mut assigned = Vec::new();
    sets(body, &mut assigned);
    for (set, x, v) in assigned {
        if !owners[x as usize] {
            continue;
        }
        for whole in crate::perceus::rebuilt_in(v, x, ty(x)) {
            if !taken.contains(&(whole as *const TExpr))
                && !lent_after(whole, set, &[], borrowed, params)
                && let Some(vts) = field_types(whole, types)
            {
                shells.push((whole as *const TExpr, x, Some(vts)));
                taken.insert(whole as *const TExpr);
            }
        }
    }
    // `{ row = ...; f(P { a: 1, b: row.b }) }`: a variable of a block inside,
    // which nothing out of the block names. The block sets it each time.
    fn blocks<'a>(e: &'a TExpr, out: &mut Vec<Vec<&'a TExpr>>) {
        if let TExprKind::Block(head, rest) = &e.kind {
            out.push(head.iter().chain(rest.as_deref()).collect());
        }
        for_each_child_ref(e, &mut |c| blocks(c, out));
    }
    fn count(e: &TExpr, named: &mut HashMap<u32, usize>) {
        if let TExprKind::Local(x) | TExprKind::Move(x) | TExprKind::SetLocal(x, _) = &e.kind {
            *named.entry(*x).or_default() += 1;
        }
        for_each_child_ref(e, &mut |c| count(c, named));
    }
    let mut inside = Vec::new();
    top.iter().for_each(|stmt| blocks(stmt, &mut inside));
    let mut everywhere = HashMap::new();
    count(body, &mut everywhere);
    let mut built = Vec::new();
    allocs(body, &mut built);
    let built: HashSet<Ty> = built.iter().map(|a| a.ty).collect();
    for block in inside {
        for (k, set) in block.iter().enumerate() {
            let TExprKind::SetLocal(x, _) = set.kind else {
                continue;
            };
            if !owners[x as usize] || !built.contains(&ty(x)) {
                continue;
            }
            let after = &block[k + 1..];
            let mut here = HashMap::new();
            count(set, &mut here);
            let mut last = None;
            for stmt in after {
                let before = here.get(&x).copied();
                count(stmt, &mut here);
                if here.get(&x).copied() != before {
                    last = Some(*stmt);
                }
            }
            // What the block lends out of it may be a part of `x`.
            let within = |y: &u32| here.get(y) == everywhere.get(y);
            let lends = || {
                here.keys().any(|y| {
                    *y as usize >= params && borrowed.get(*y as usize) == Some(&true) && !within(y)
                })
            };
            let Some(stmt) = last.filter(|_| within(&x) && !lends()) else {
                continue;
            };
            for whole in crate::perceus::rebuilt_in(stmt, x, ty(x)) {
                if !taken.contains(&(whole as *const TExpr))
                    && !lent_after(whole, stmt, after, borrowed, params)
                    && let Some(vts) = field_types(whole, types)
                {
                    shells.push((whole as *const TExpr, x, Some(vts)));
                    taken.insert(whole as *const TExpr);
                }
            }
        }
    }
    // What is left takes the memory of a variable read last before: after the
    // structs built of a variable's own fields, whose memory is at hand.
    for (k, stmt) in top.iter().enumerate() {
        let mut built = Vec::new();
        allocs(stmt, &mut built);
        for a in built {
            if taken.contains(&(a as *const TExpr)) {
                continue;
            }
            let found = (0..owners.len() as u32).find(|&x| {
                owners[x as usize] && ty(x) == a.ty && last.get(&x).is_some_and(|&l| l < k)
            });
            if let Some(x) = found {
                shells.push((a as *const TExpr, x, None));
                taken.insert(a as *const TExpr);
            }
        }
    }
    shells
}

/// Fields written in an element of an array where it is (see
/// [`Ctx::element_write`]).
struct ElementWrite<'e> {
    array: &'e TExpr,
    index: &'e TExpr,
    /// The struct with the fields changed, and its local and fields.
    made: &'e TExpr,
    tmp: u32,
    fields: &'e [TExpr],
    /// The variable its other fields are read from.
    row: u32,
    /// The locals of the `set`.
    tmps: &'e [u32],
    /// What fails where the index is outside, if it may be.
    site: Option<u32>,
}

/// Whether `f` is field `i` of the struct in the variable `x`.
fn kept_field(f: &TExpr, x: u32, i: usize) -> bool {
    matches!(&f.kind, TExprKind::Load { obj, offset, .. }
        if *offset == i as u32 * SLOT
            && matches!(obj.kind, TExprKind::Local(y) | TExprKind::Move(y) if y == x))
}

/// The value types of the fields of `built`, a struct.
fn field_types(built: &TExpr, types: &Types) -> Option<Vec<ValType>> {
    let TExprKind::Alloc { fields, .. } = &built.kind else {
        return None;
    };
    fields.iter().map(|f| val_type(types, f.ty)).collect()
}

/// Whether a borrowed local other than a parameter is read after `built`,
/// in `stmt` or in the statements `later`: it may be a part of the variable
/// whose memory `built` takes, which lets go of what is left in its fields
/// (`match e.kind { Pair(a, b) => ... }` lends `a` and `b` out of `e`). A
/// parameter's value is the caller's, which holds it.
fn lent_after(
    built: &TExpr,
    stmt: &TExpr,
    later: &[&TExpr],
    borrowed: &[bool],
    params: usize,
) -> bool {
    fn walk(e: &TExpr, built: &TExpr, passed: &mut bool, out: &mut HashSet<u32>) {
        if std::ptr::eq(e, built) {
            *passed = true;
            return;
        }
        if *passed
            && let TExprKind::Local(x) | TExprKind::Move(x) | TExprKind::SetLocal(x, _) = e.kind
        {
            out.insert(x);
        }
        for_each_child_ref(e, &mut |c| walk(c, built, passed, out));
    }
    let mut read = HashSet::new();
    let mut passed = false;
    walk(stmt, built, &mut passed, &mut read);
    for s in later {
        walk(s, built, &mut passed, &mut read);
    }
    read.iter()
        .any(|&x| x as usize >= params && borrowed.get(x as usize) == Some(&true))
}

fn len_loops_in(
    e: &TExpr,
    kept: &mut Vec<u32>,
    loops: &mut HashMap<*const TExpr, Vec<(u32, u32, bool)>>,
    local: &mut dyn FnMut() -> u32,
) {
    let before = kept.len();
    if let TExprKind::While(..) = e.kind {
        let mut here = Vec::new();
        let pushed = pushed_in(e).into_iter().map(|a| (a, true));
        // An array the loop sets elements of and does not push to keeps
        // its length, so there is nothing to write back.
        let set = set_in(e).into_iter().filter(|s| !s.2).map(|s| (s.0, false));
        for (a, back) in pushed.chain(set) {
            if !kept.contains(&a) && kept.len() < LENS_MAX {
                kept.push(a);
                here.push((a, local(), back));
            }
        }
        if !here.is_empty() {
            loops.insert(e as *const TExpr, here);
        }
    }
    for_each_child_ref(e, &mut |c| len_loops_in(c, kept, loops, local));
    kept.truncate(before);
}

fn reuse_locals(e: &TExpr) -> Vec<u32> {
    let mut out = Vec::new();
    fn walk(e: &TExpr, out: &mut Vec<u32>) {
        if let TExprKind::Match { reuse: Some(t), .. } = e.kind {
            out.push(t);
        }
        for_each_child_ref(e, &mut |c| walk(c, out));
    }
    walk(e, &mut out);
    out
}

pub(crate) fn owners(types: &Types, f: &TFunc) -> Vec<bool> {
    let mut owners = vec![false; f.params.len() + f.locals.len()];
    owners[..f.params.len()].fill(true);
    let borrowed = &f.borrowed;
    if let Some(r) = f.result_local {
        owners[r as usize] = true;
    }
    fn pat(p: &TPat, owners: &mut [bool]) {
        match p {
            TPat::Bind(l) => owners[*l as usize] = true,
            TPat::Ctor { fields, .. } => fields.iter().for_each(|(p, _)| pat(p, owners)),
            _ => {}
        }
    }
    fn walk(types: &Types, e: &TExpr, owners: &mut [bool], borrowed: &[bool]) {
        match &e.kind {
            TExprKind::SetLocal(i, _) => owners[*i as usize] = true,
            TExprKind::Select { arms, .. } => {
                for a in arms.iter().filter(|a| !a.closed) {
                    owners[a.tmps[1] as usize] = true;
                }
            }
            TExprKind::ForChan { var, .. } => owners[*var as usize] = true,
            TExprKind::Match {
                scrut, local, arms, ..
            } => {
                owners[*local as usize] =
                    !crate::perceus::borrows_scrutinee(types, scrut, *local, arms, borrowed);
                arms.iter().for_each(|a| pat(&a.pat, owners));
            }
            _ => {}
        }
        for_each_child_ref(e, &mut |c| walk(types, c, owners, borrowed));
    }
    walk(types, &f.body, &mut owners, borrowed);
    for (_, c) in f.requires.iter().chain(&f.ensures) {
        walk(types, c, &mut owners, borrowed);
    }
    for (i, b) in borrowed.iter().enumerate() {
        if *b {
            owners[i] = false;
        }
    }
    owners
}

/// The reference-counting functions of a module: `ayu.free`, `ayu.dup`, one
/// drop function per managed type, and one per closure that drops its
/// captured values.
struct RcPlan {
    /// Tuple element types stored directly in arrays throughout this module.
    /// Each slot is a Tuple2 body without a reference-count header: tag
    /// at 0, string at BESIDE_TAG and a tagged word at ENUM_HEADER.
    pairs: HashSet<Ty>,
    /// A copy of the program's types, to which field types of generic ADTs
    /// may be added.
    types: Types,
    /// Managed types, in drop function order.
    order: Vec<Ty>,
    drops: HashMap<Ty, u32>,
    /// Index of `ayu.free`.
    base: u32,
    /// Number of closures.
    closures: usize,
    /// Counts change atomically (modules with threads).
    atomic: bool,
    /// Whether the program has tasks. All task types share `ayu.drop[Task]`,
    /// which finds the result's type from the task's spawn case, so that
    /// schools can drop tasks of any type.
    tasks: bool,
    /// Types of each closure's captured values, by closure number.
    captures: Vec<Vec<Ty>>,
    /// Whether the program uses arrays: then `ayu.array_alloc` and
    /// `ayu.array_own` follow the closures' drop functions.
    arrays: bool,
    /// The types of what each `Secret` the program makes is and holds, whose
    /// objects may be marked [`WIPE`]. Each has a function that marks an
    /// object of it and what that holds, after the functions for arrays.
    marks: Vec<Ty>,
    /// The enums with a case that holds nothing beside one that does, whose
    /// value is then a static object (see [`RcPlan::drop_at`]).
    empties: HashSet<Ty>,
}

/// An inline pair can be lent for a field projection or a borrowed pattern. Any operation
/// requiring the ordinary array layout rules out that element type across
/// all live functions, including their contracts.
fn inline_pairs(program: &TProgram, live: &[bool], types: &Types, order: &[Ty]) -> HashSet<Ty> {
    let mut pairs = HashSet::new();
    for &ty in order {
        if let TyKind::Adt(a, xs) = types.kind(ty)
            && program.adts[*a].name == "Tuple2"
            && xs.len() == 2
            && xs[0] == Types::STRING
            && types.is_word(xs[1])
        {
            pairs.insert(ty);
        }
    }
    fn check(
        e: &TExpr,
        types: &Types,
        pairs: &mut HashSet<Ty>,
        projection: bool,
        borrowed: &[bool],
    ) {
        if pairs.is_empty() {
            return;
        }
        if !projection
            && matches!(e.kind, TExprKind::Local(i) | TExprKind::Move(i) if borrowed.get(i as usize) == Some(&true))
        {
            pairs.remove(&e.ty);
        }
        if let TExprKind::ArrayOp(op, args, _) = &e.kind {
            let arr = if matches!(op, ArrayOp::New) {
                e.ty
            } else {
                args[0].ty
            };
            if let TyKind::Adt(a, xs) = types.kind(arr)
                && *a == ARRAY
                && pairs.contains(&xs[0])
            {
                let ok = match op {
                    ArrayOp::New => args.len() == 1,
                    ArrayOp::Len | ArrayOp::Get(_) | ArrayOp::Take | ArrayOp::TakeAt(_) => true,
                    ArrayOp::Push(_) => {
                        matches!(&args[1].kind, TExprKind::Alloc { tag: Some(0), fields, .. } if fields.len() == 2)
                    }
                    _ => false,
                };
                if !ok {
                    pairs.remove(&xs[0]);
                }
            }
        }
        for_each_child_ref(e, &mut |x| {
            let field = match &e.kind {
                TExprKind::Load { take: false, .. } => true,
                TExprKind::Match {
                    scrut,
                    local,
                    arms,
                    reuse: None,
                } if std::ptr::eq(x, &**scrut) => {
                    crate::perceus::borrows_scrutinee(types, scrut, *local, arms, borrowed)
                        && arms.iter().all(|arm| match arm.pat {
                            TPat::Bind(i) => borrowed.get(i as usize) == Some(&true),
                            _ => true,
                        })
                }
                _ => false,
            };
            // A callee may retain its argument even if it was lent at the call.
            if matches!(e.kind, TExprKind::Call(..))
                && matches!(
                    x.kind,
                    TExprKind::ArrayOp(ArrayOp::Get(_) | ArrayOp::Take | ArrayOp::TakeAt(_), ..)
                )
            {
                pairs.remove(&x.ty);
            }
            check(x, types, pairs, field, borrowed)
        });
    }
    for (f, _) in program.funcs.iter().zip(live).filter(|(_, l)| **l) {
        check(&f.body, types, &mut pairs, false, &f.borrowed);
        for (_, c) in f.requires.iter().chain(&f.ensures) {
            check(c, types, &mut pairs, false, &f.borrowed);
        }
    }
    pairs
}

impl RcPlan {
    fn new(program: &TProgram, live: &[bool], base: u32, atomic: bool, why: bool) -> RcPlan {
        let mut types = program.types.clone();
        let mut order = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let first_closure = program
            .funcs
            .iter()
            .position(|f| f.closure)
            .unwrap_or(program.funcs.len());
        let closures = program.funcs.len() - first_closure;
        let mut captures = vec![Vec::new(); closures];
        let mut work: Vec<Ty> = Vec::new();
        let mut arrays = false;
        // The types of the structs and constructors the program makes.
        let mut made = std::collections::HashSet::new();
        fn walk(
            e: &TExpr,
            work: &mut Vec<Ty>,
            captures: &mut [Vec<Ty>],
            first: usize,
            arrays: &mut bool,
            made: &mut std::collections::HashSet<Ty>,
        ) {
            work.push(e.ty);
            if matches!(e.kind, TExprKind::Alloc { .. }) {
                made.insert(e.ty);
            }
            *arrays |= matches!(e.kind, TExprKind::ArrayOp(..));
            if let TExprKind::MakeClosure {
                func, captures: c, ..
            } = &e.kind
            {
                captures[func - first] = c.iter().map(|x| x.ty).collect();
            }
            for_each_child_ref(e, &mut |c| walk(c, work, captures, first, arrays, made));
        }
        // The types of the functions compiled: a function nothing calls
        // makes no values.
        for (f, _) in program.funcs.iter().zip(live).filter(|(_, l)| **l) {
            work.extend(&f.params);
            work.extend(&f.locals);
            work.push(f.ret);
            walk(
                &f.body,
                &mut work,
                &mut captures,
                first_closure,
                &mut arrays,
                &mut made,
            );
            for (_, c) in f.requires.iter().chain(&f.ensures) {
                walk(
                    c,
                    &mut work,
                    &mut captures,
                    first_closure,
                    &mut arrays,
                    &mut made,
                );
            }
        }
        let mut task_types = Vec::new();
        while let Some(ty) = work.pop() {
            if !managed(&types, ty) || !seen.insert(ty) {
                continue;
            }
            if let TyKind::Adt(a, args) = types.kind(ty).clone()
                && (a == TASK || a == CHAN || a == ARRAY)
            {
                work.extend(args);
                if a == TASK {
                    task_types.push(ty);
                    continue;
                }
            }
            order.push(ty);
            for (_, fields) in fields_of(&mut types, program, ty) {
                work.extend(fields);
            }
        }
        // Deterministic order, so builds are reproducible.
        order.sort_by_key(|t| format!("{t:?}"));
        // Every closure is dropped alike, whatever its type (its body's own
        // `.drop` drops what it captured): one function for them all.
        let is_fn = |t: &Ty| matches!(types.kind(*t), TyKind::Fn(..));
        let fns: Vec<Ty> = order.iter().copied().filter(is_fn).collect();
        if let Some(first) = fns.first().copied() {
            order.retain(|t| !is_fn(t) || *t == first);
        }
        let mut drops: HashMap<Ty, u32> = order
            .iter()
            .enumerate()
            .map(|(i, t)| (*t, base + 2 + i as u32))
            .collect();
        if let Some(first) = fns.first() {
            let one = drops[first];
            for t in &fns {
                drops.insert(*t, one);
            }
        }
        // From each `Secret` the program makes (not one that a type it uses
        // could hold: an HTTP server's has a TLS key) to what that holds. A
        // closure, a channel and a task are left as they are: others use
        // what is in them.
        let mut work: Vec<Ty> = order
            .iter()
            .copied()
            .filter(|t| made.contains(t) && is_secret(&types, &program.adts, *t))
            .collect();
        let mut marked = std::collections::HashSet::new();
        while let Some(ty) = work.pop() {
            let skip = match types.kind(ty) {
                TyKind::Fn(..) => true,
                TyKind::Adt(a, _) => *a == TASK || *a == CHAN,
                _ => false,
            };
            if skip || !managed(&types, ty) || !marked.insert(ty) {
                continue;
            }
            if let TyKind::Adt(a, args) = types.kind(ty).clone()
                && a == ARRAY
            {
                work.extend(args);
            }
            for (_, fields) in fields_of(&mut types, program, ty) {
                work.extend(fields);
            }
        }
        let marks = order
            .iter()
            .copied()
            .filter(|t| marked.contains(t))
            .collect();
        // Those the program uses: an imported package may declare others.
        let used = |w: &crate::types::Word| {
            let held = |t: &Ty| matches!(types.kind(*t), TyKind::Adt(a, _) if *a == w.adt);
            order.iter().any(held)
        };
        let words = types.words.iter().copied().filter(used).collect();
        types.words = words;
        let tasks = !task_types.is_empty();
        for t in task_types {
            drops.insert(t, base + 2 + order.len() as u32);
        }
        let pairs = if why || !marked.is_empty() {
            Default::default()
        } else {
            inline_pairs(program, live, &types, &order)
        };
        let has_empty = |t: &Ty| {
            matches!(types.kind(*t), TyKind::Adt(a, _) if matches!(
                &program.adts[*a].kind,
                AdtKind::Enum { variants } if variants.iter().any(|v| v.fields.is_empty())
                    && variants.iter().any(|v| !v.fields.is_empty())
            ))
        };
        let empties = order.iter().copied().filter(has_empty).collect();
        RcPlan {
            empties,
            pairs,
            types,
            order,
            drops,
            base,
            closures,
            atomic,
            tasks,
            captures,
            arrays,
            marks,
        }
    }

    /// Whether objects may be marked [`WIPE`]: the program makes a `Secret`.
    fn wipes(&self) -> bool {
        !self.marks.is_empty()
    }

    /// Index of the function that marks an object of type `ty` and what it
    /// holds (see [`Self::mark_function`]).
    fn mark_index(&self, ty: Ty) -> u32 {
        let at = self.marks.iter().position(|t| *t == ty);
        self.array_alloc_index()
            + ARRAY_FUNCTIONS * self.arrays as u32
            + at.expect("a type a Secret holds") as u32
    }

    fn function_count(&self) -> u32 {
        2 + self.order.len() as u32
            + self.tasks as u32
            + self.closures as u32
            + ARRAY_FUNCTIONS * self.arrays as u32
            + self.marks.len() as u32
    }

    /// Index of `ayu.array_alloc(capacity: i64, shift: i32) -> array`.
    fn array_alloc_index(&self) -> u32 {
        self.env_drop_base() + self.closures as u32
    }

    /// Index of `ayu.array_own(array, capacity, managed, shift) -> array`.
    fn array_own_index(&self) -> u32 {
        self.array_alloc_index() + 1
    }

    /// Index of `ayu.drop[Task]`, if the program has tasks.
    fn task_drop_index(&self) -> Option<u32> {
        self.tasks.then(|| self.base + 2 + self.order.len() as u32)
    }

    fn free_index(&self) -> u32 {
        self.base
    }

    fn dup_index(&self) -> u32 {
        self.base + 1
    }

    fn drop_index(&self, ty: Ty) -> u32 {
        self.drops[&ty]
    }

    fn env_drop_base(&self) -> u32 {
        self.base + 2 + self.order.len() as u32 + self.tasks as u32
    }

    fn type_name(&self, program: &TProgram, ty: Ty) -> String {
        match self.types.kind(ty) {
            TyKind::Str => "String".into(),
            TyKind::Fn(..) => "fn".into(),
            TyKind::Adt(a, args) if args.is_empty() => program.adts[*a].name.clone(),
            TyKind::Adt(a, args) => {
                let args: Vec<String> = args.iter().map(|t| self.type_name(program, *t)).collect();
                format!("{}[{}]", program.adts[*a].name, args.join(", "))
            }
            TyKind::Int => "Int".into(),
            TyKind::Bool => "Bool".into(),
            _ => "_".into(),
        }
    }

    /// `drop(object)`: drops one reference; at zero, drops the fields and frees
    /// the object. The last field of the object's own type (the tail of a
    /// list) is dropped by looping, so long lists do not exhaust the stack.
    /// The start of a drop function: drops one reference to the object in
    /// local `object` and returns, unless that was the last one. Local
    /// `count` is scratch.
    fn release(&self, s: &mut InstructionSink<'_>, object: u32, count: u32) {
        s.local_get(object)
            .i32_eqz()
            .if_(BlockType::Empty)
            .return_()
            .end();
        self.release_object(s, object, count, true);
    }

    /// [`Self::release`], for a local that is known to hold an object.
    /// `ends` says that static objects are as common as others (the `Nil`
    /// at the end of each list, the leaves of a tree): they are asked for
    /// first.
    fn release_object(&self, s: &mut InstructionSink<'_>, object: u32, count: u32, ends: bool) {
        s.local_get(object).i32_const(HEADER as i32).i32_sub();
        if self.atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.local_tee(count);
        if !self.atomic && !ends {
            // Most objects have one reference: one test for those. Of the
            // others, a static one has a count below 0, which stays.
            s.i32_const(1).i32_ne().if_(BlockType::Empty);
            s.local_get(count)
                .i32_const(1)
                .i32_gt_s()
                .if_(BlockType::Empty);
            one_less(s, object, count);
            s.end().return_().end();
            return;
        }
        s.i32_const(0)
            .i32_lt_s()
            .if_(BlockType::Empty)
            .return_()
            .end();
        if self.atomic {
            // Another thread may drop its reference at the same time: only
            // the one that takes the count from 1 to 0 frees.
            s.local_get(object)
                .i32_const(HEADER as i32)
                .i32_sub()
                .i32_const(1)
                .i32_atomic_rmw_sub(mem(HDR_RC, 2))
                .i32_const(1)
                .i32_gt_s()
                .if_(BlockType::Empty)
                .return_()
                .end();
        } else {
            s.local_get(count)
                .i32_const(1)
                .i32_gt_s()
                .if_(BlockType::Empty);
            one_less(s, object, count);
            s.return_().end();
        }
    }

    /// Drops the value of type `ty` at `offset` of the address on the stack.
    /// A word that holds a number costs no call, and neither does an enum's
    /// case that holds nothing (an empty place of an array, a tree's leaf),
    /// a static object whose count is below 0. `held` is scratch, and
    /// `scratch`, an i64.
    fn drop_at(
        &self,
        s: &mut InstructionSink<'_>,
        types: &Types,
        ty: Ty,
        offset: u32,
        [held, scratch]: [u32; 2],
    ) {
        if types.is_word(ty) {
            s.i64_load(mem(offset, 3)).local_tee(scratch);
            is_cell(s);
            s.if_(BlockType::Empty);
            s.local_get(scratch).call(self.drops[&ty]);
            s.end();
        } else if self.empties.contains(&ty) || (self.atomic && ty == Types::STRING) {
            // (The count of a static object never changes, so a module
            // with threads reads it as it is too; there a text is asked
            // here as well, where [`Self::drop_field`] does more without
            // threads.)
            s.i32_load(mem(offset, 2)).local_tee(held);
            s.if_(BlockType::Empty);
            header_of(s, held);
            s.i32_load(mem(HDR_RC, 2)).i32_const(0).i32_gt_s();
            s.if_(BlockType::Empty);
            s.local_get(held).call(self.drops[&ty]);
            s.end().end();
        } else {
            s.i32_load(mem(offset, 2)).call(self.drops[&ty]);
        }
    }

    /// Drops a field of a struct or a tuple, as [`Self::drop_at`] does. A
    /// text that others hold too (a field's name, which the objects of a JSON
    /// text share) is counted down here, without a call; a static one, whose
    /// count is below 0, stays as it is. `text`, `count` and `scratch` (an
    /// i64) are scratch.
    fn drop_field(
        &self,
        s: &mut InstructionSink<'_>,
        types: &Types,
        ty: Ty,
        offset: u32,
        [text, count, scratch]: [u32; 3],
    ) {
        if ty != Types::STRING || self.atomic {
            self.drop_at(s, types, ty, offset, [text, scratch]);
            return;
        }
        s.i32_load(mem(offset, 2))
            .local_tee(text)
            .if_(BlockType::Empty);
        header_of(s, text);
        s.i32_load(mem(HDR_RC, 2))
            .local_tee(count)
            .i32_const(1)
            .i32_eq()
            .if_(BlockType::Empty);
        // A sole reference to a short string can go straight onto its
        // page's free list when the page already has a target.
        if !self.wipes() {
            // As in free_listed, ignore the page target for large objects.
            // The count local now holds the address of the free list.
            header_of(s, text);
            s.i32_load(mem(HDR_SIZE, 2)).i32_const(PAGED_MAX).i32_le_u();
            s.local_get(text)
                .i32_const(-PAGE)
                .i32_and()
                .i32_load(mem(PAGE_TARGET, 2))
                .local_tee(count)
                .i32_const(0)
                .i32_ne()
                .i32_and()
                .if_(BlockType::Empty);
            push_free_list(s, text, count);
            s.else_();
        }
        s.local_get(text).call(self.drops[&ty]);
        if !self.wipes() {
            s.end();
        }
        s.else_();
        s.local_get(count)
            .i32_const(1)
            .i32_gt_s()
            .if_(BlockType::Empty);
        one_less(s, text, count);
        s.end().end().end();
    }

    /// The counted fields of `ty`, with where they are, if an array of it
    /// drops its elements in its own loop, without a call for each (see
    /// [`Self::drop_element_inside`]): if it is a struct or a tuple that is
    /// always in a page and has no field of its own type.
    fn dropped_inside(
        &self,
        program: &TProgram,
        types: &mut Types,
        ty: Ty,
    ) -> Option<Vec<(u32, Ty)>> {
        if self.atomic || self.marks.contains(&ty) || types.is_word(ty) {
            return None;
        }
        let mut cases = fields_of(types, program, ty);
        let (tag, fields) = cases.pop()?;
        let header = if tag.is_some() { ENUM_HEADER } else { 0 };
        if !cases.is_empty()
            || crate::layout::size(types, ty, header, fields.iter().copied()) > PAGED_MAX as u32
            || fields.contains(&ty)
        {
            return None;
        }
        let held = fields.iter().enumerate();
        Some(
            held.filter(|(_, t)| managed(types, **t))
                .map(|(i, t)| {
                    (
                        crate::layout::place(types, ty, header, fields.iter().copied(), i),
                        *t,
                    )
                })
                .collect(),
        )
    }

    /// Drops the struct or the tuple in the slot whose address is on the
    /// stack, as its `ayu.drop[T]` does, for an array's loop. `fields` are
    /// from [`Self::dropped_inside`]; the other locals are scratch.
    fn drop_element_inside(
        &self,
        s: &mut InstructionSink<'_>,
        types: &Types,
        fields: &[(u32, Ty)],
        [item, page]: [u32; 2],
        scratch: [u32; 3],
    ) {
        let count = scratch[1];
        s.i32_load(mem(ARR_SLOTS, 2)).local_set(item);
        s.block(BlockType::Empty);
        s.local_get(item).i32_eqz().br_if(0);
        header_of(s, item);
        s.i32_load(mem(HDR_RC, 2))
            .local_tee(count)
            .i32_const(1)
            .i32_ne()
            .if_(BlockType::Empty);
        s.local_get(count)
            .i32_const(1)
            .i32_gt_s()
            .if_(BlockType::Empty);
        one_less(s, item, count);
        s.end().br(1).end();
        for (at, ty) in fields {
            s.local_get(item);
            self.drop_field(s, types, *ty, *at, scratch);
        }
        free_object(s, true, item, count, page);
        s.end();
    }

    /// Returns after calling `does` for the object in the low half of the
    /// word `param`, of type `ty`, if the word holds an object and not the
    /// address of its cell. `object` is that half; `kind` is scratch.
    fn held_in_word(
        &self,
        s: &mut InstructionSink<'_>,
        program: &TProgram,
        types: &mut Types,
        ty: Ty,
        [param, object, kind]: [u32; 3],
        does: &dyn Fn(Ty) -> Option<u32>,
    ) {
        let word = types.word(ty).expect("a type held in a word");
        if word.held == 0 {
            return;
        }
        s.local_get(param).i64_const(32).i64_shr_u().i32_wrap_i64();
        s.local_tee(kind).if_(BlockType::Empty);
        for (tag, fields) in fields_of(types, program, ty) {
            if let Some(high) = tag.and_then(|t| word.high(t))
                && let Some(f) = does(fields[0])
            {
                s.local_get(kind).i32_const(high).i32_eq();
                s.if_(BlockType::Empty);
                s.local_get(object).call(f).return_().end();
            }
        }
        s.return_().end();
    }

    fn drop_function(
        &self,
        program: &TProgram,
        types: &mut Types,
        ty: Ty,
        ptr_type: u32,
    ) -> Function {
        let ([param], mut l) = Locals::params();
        let count = l.i32();
        let next = l.i32(); // the next object
        let kind = l.i32(); // the variant tag, or an array index
        let word = types.is_word(ty);
        let object = if word { l.i32() } else { param };
        let page = l.i32(); // the page of an object that is freed
        let counter = l.i64(); // a channel counter
        let text = l.i32(); // a text in a field
        let item = l.i32(); // a struct or a tuple in an array
        let mut f = l.function();
        let mut s = f.instructions();
        // Whether an object's last field is one of the same type, which is
        // dropped by looping.
        let again = !matches!(types.kind(ty), TyKind::Adt(a, _) if *a == ARRAY || *a == CHAN)
            && fields_of(types, program, ty)
                .iter()
                .any(|(_, fields)| fields.iter().rfind(|t| managed(types, **t)) == Some(&ty));
        if word {
            s.local_get(param);
            is_cell(&mut s);
            s.i32_eqz().if_(BlockType::Empty).return_().end();
            s.local_get(param).i32_wrap_i64().local_set(object);
            self.held_in_word(&mut s, program, types, ty, [param, object, kind], &|t| {
                managed(&self.types, t).then(|| self.drops[&t])
            });
        }
        if again {
            s.loop_(BlockType::Empty);
        }
        if !word || again {
            s.local_get(object)
                .i32_eqz()
                .if_(BlockType::Empty)
                .return_()
                .end();
        }
        self.release_object(&mut s, object, count, again);
        if again {
            s.i32_const(0).local_set(next);
        }
        // Whether every object of the type is in a page: a struct or an
        // enum whose largest case is small enough.
        let mut paged = false;
        match types.kind(ty).clone() {
            TyKind::Fn(..) => {
                s.local_get(object)
                    .local_get(object)
                    .i32_load(mem(4, 2))
                    .call_indirect(0, ptr_type);
            }
            TyKind::Adt(a, args) if a == ARRAY => {
                // The elements, then the array.
                if managed(types, args[0]) {
                    s.i32_const(0).local_set(kind);
                    s.block(BlockType::Empty).loop_(BlockType::Empty);
                    s.local_get(kind)
                        .local_get(object)
                        .i32_load(mem(ARR_LEN, 2))
                        .i32_ge_u()
                        .br_if(1);
                    s.local_get(object)
                        .local_get(kind)
                        .i32_const(if self.pairs.contains(&args[0]) { 4 } else { 3 })
                        .i32_shl()
                        .i32_add();
                    if self.pairs.contains(&args[0]) {
                        let TyKind::Adt(_, xs) = types.kind(args[0]) else {
                            unreachable!()
                        };
                        s.local_set(item);
                        for (j, field) in xs.iter().enumerate() {
                            s.local_get(item);
                            self.drop_field(
                                &mut s,
                                types,
                                *field,
                                ARR_SLOTS + if j == 0 { BESIDE_TAG } else { ENUM_HEADER },
                                [text, count, counter],
                            );
                        }
                    } else if let Some(fields) = self.dropped_inside(program, types, args[0]) {
                        let scratch = [text, count, counter];
                        self.drop_element_inside(&mut s, types, &fields, [item, page], scratch);
                    } else {
                        self.drop_at(&mut s, types, args[0], ARR_SLOTS, [item, counter]);
                    }
                    s.local_get(kind).i32_const(1).i32_add().local_set(kind);
                    s.br(0).end().end();
                }
            }
            TyKind::Adt(a, args) if a == CHAN => {
                // Values sent but never received: counters head..tail.
                if managed(types, args[0]) {
                    s.local_get(object)
                        .i64_load(mem(CHAN_HEAD, 3))
                        .local_set(counter);
                    s.block(BlockType::Empty).loop_(BlockType::Empty);
                    s.local_get(counter)
                        .local_get(object)
                        .i64_load(mem(CHAN_TAIL, 3))
                        .i64_ge_u()
                        .br_if(1);
                    s.local_get(object)
                        .local_get(counter)
                        .local_get(object)
                        .i64_load32_u(mem(CHAN_SLOTS, 2))
                        .i64_rem_u()
                        .i32_wrap_i64()
                        .i32_const(3)
                        .i32_shl()
                        .i32_add();
                    load_held(&mut s, types, args[0], CHAN_BUF);
                    s.call(self.drops[&args[0]]);
                    s.local_get(counter)
                        .i64_const(1)
                        .i64_add()
                        .local_set(counter);
                    s.br(0).end().end();
                }
            }
            TyKind::Adt(..) => {
                let enumish = matches!(
                    types.kind(ty),
                    TyKind::Adt(a, _) if matches!(program.adts[*a].kind, AdtKind::Enum { .. })
                );
                // A struct, or an enum of one variant, as a tuple is.
                let one = fields_of(types, program, ty).len() == 1;
                if enumish && !one {
                    s.local_get(object).i32_load(mem(0, 2)).local_set(kind);
                }
                let header = if enumish { ENUM_HEADER } else { 0 };
                paged = matches!(
                    types.kind(ty),
                    TyKind::Adt(a, _) if matches!(
                        program.adts[*a].kind,
                        AdtKind::Struct { .. } | AdtKind::Enum { .. }
                    )
                ) && fields_of(types, program, ty)
                    .iter()
                    .all(|(_, fields)| header + SLOT * fields.len() as u32 <= PAGED_MAX as u32);
                // The variants that hold something, each tested in the `else`
                // of the one before.
                let mut tested = 0;
                for (tag, fields) in fields_of(types, program, ty) {
                    let held: Vec<(usize, Ty)> = fields
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| managed(types, **t))
                        .map(|(i, t)| (i, *t))
                        .collect();
                    if held.is_empty() {
                        continue;
                    }
                    if let Some(tag) = tag
                        && !one
                    {
                        if tested > 0 {
                            s.else_();
                        }
                        tested += 1;
                        s.local_get(kind)
                            .i32_const(tag)
                            .i32_eq()
                            .if_(BlockType::Empty);
                    }
                    for (n, (i, fty)) in held.iter().enumerate() {
                        s.local_get(object);
                        let at =
                            crate::layout::place(types, ty, header, fields.iter().copied(), *i);
                        if n + 1 == held.len() && *fty == ty {
                            next_held(&mut s, types, ty, at, next, counter);
                        } else {
                            if one {
                                let scratch = [text, count, counter];
                                self.drop_field(&mut s, types, *fty, at, scratch);
                            } else {
                                self.drop_at(&mut s, types, *fty, at, [text, counter]);
                            }
                        }
                    }
                }
                for _ in 0..tested {
                    s.end();
                }
            }
            _ => {}
        }
        if self.atomic && self.wipes() {
            s.local_get(object).call(self.free_index());
        } else if self.atomic {
            // The first case of `ayu.free` in a module with threads
            // ([`free_fast_function`], which this must agree with), without
            // the call: a small object goes on the list of the thread's
            // cache while that is short of a batch. `count` holds its size,
            // then the list's count, and `page` the cache's cell.
            s.block(BlockType::Empty);
            s.block(BlockType::Empty);
            header_of(&mut s, object);
            s.i32_load(mem(HDR_SIZE, 2))
                .local_tee(count)
                .i32_const(SMALL_MAX)
                .i32_gt_u()
                .br_if(0);
            s.global_get(CACHE).i32_eqz().br_if(0);
            s.global_get(CACHE)
                .local_get(count)
                .i32_const(1)
                .i32_shl()
                .i32_add()
                .local_tee(page)
                .i32_load(mem(CACHE_COUNT, 2))
                .i32_const(1)
                .i32_add()
                .local_tee(count);
            batch(&mut s, page);
            s.i32_ge_u().br_if(0);
            s.local_get(object)
                .local_get(page)
                .i32_load(mem(0, 2))
                .i32_store(mem(0, 2));
            s.local_get(page).local_get(object).i32_store(mem(0, 2));
            s.local_get(page)
                .local_get(count)
                .i32_store(mem(CACHE_COUNT, 2));
            s.br(1);
            s.end();
            // The rest is behind the allocator's lock.
            s.local_get(object).call(self.free_index());
            s.end();
        } else {
            if self.marks.contains(&ty) {
                wipe_marked(&mut s, object);
            }
            // `ayu.free`, without the call: `count` is free to hold the
            // list.
            free_object(&mut s, paged, object, count, page);
        }
        if again {
            s.local_get(next).local_set(object);
            s.br(0);
            s.end();
        }
        s.end();
        f
    }

    /// `ayu.mark[T](object)`: marks the object [`WIPE`], and those it holds,
    /// but not a static one (a literal), which is never freed. It walks as
    /// [`Self::drop_function`] does, with a loop for the tail of a list. An
    /// object already marked is walked too: what it holds may have been
    /// changed in place since. So an object held in several places is walked
    /// once for each, which for a value whose parts are shared over and over
    /// (`Node(t, t)`, again and again) grows with the paths through it.
    ///
    /// Another thread may hold the object. The mark is set with a plain read
    /// and write all the same: only the holder of the one reference changes
    /// the size otherwise, so every thread that writes the word here writes
    /// the same one. A thread that then drops the last reference sees the
    /// mark, since the count was changed, atomically, after it was set.
    fn mark_function(&self, program: &TProgram, types: &mut Types, ty: Ty) -> Function {
        let ([param], mut l) = Locals::params();
        let next = l.i32(); // the next object
        let kind = l.i32(); // the variant tag, or an array index
        let word = types.is_word(ty);
        let (object, scratch) = if word { (l.i32(), l.i64()) } else { (param, 0) };
        let mut f = l.function();
        let mut s = f.instructions();
        if word {
            // A number held in the word is wiped with what holds the word.
            s.local_get(param).i64_const(WORD_FLOAT).i64_ge_u();
            s.if_(BlockType::Empty).return_().end();
            s.local_get(param).i32_wrap_i64().local_set(object);
            self.held_in_word(&mut s, program, types, ty, [param, object, kind], &|t| {
                self.marks.contains(&t).then(|| self.mark_index(t))
            });
        }
        s.loop_(BlockType::Empty);
        s.local_get(object)
            .i32_eqz()
            .if_(BlockType::Empty)
            .return_()
            .end();
        header_of(&mut s, object);
        if self.atomic {
            s.i32_atomic_load(mem(HDR_RC, 2));
        } else {
            s.i32_load(mem(HDR_RC, 2));
        }
        s.i32_const(0)
            .i32_lt_s()
            .if_(BlockType::Empty)
            .return_()
            .end();
        mark_object(&mut s, object);
        s.i32_const(0).local_set(next);
        match types.kind(ty).clone() {
            TyKind::Adt(a, args) if a == ARRAY => {
                if self.marks.contains(&args[0]) {
                    s.i32_const(0).local_set(kind);
                    s.block(BlockType::Empty).loop_(BlockType::Empty);
                    s.local_get(kind)
                        .local_get(object)
                        .i32_load(mem(ARR_LEN, 2))
                        .i32_ge_u()
                        .br_if(1);
                    s.local_get(object)
                        .local_get(kind)
                        .i32_const(3)
                        .i32_shl()
                        .i32_add();
                    load_held(&mut s, types, args[0], ARR_SLOTS);
                    s.call(self.mark_index(args[0]));
                    s.local_get(kind).i32_const(1).i32_add().local_set(kind);
                    s.br(0).end().end();
                }
            }
            TyKind::Adt(..) => {
                for (tag, fields) in fields_of(types, program, ty) {
                    let held: Vec<(usize, Ty)> = fields
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| self.marks.contains(t))
                        .map(|(i, t)| (i, *t))
                        .collect();
                    if held.is_empty() {
                        continue;
                    }
                    if let Some(tag) = tag {
                        s.local_get(object)
                            .i32_load(mem(0, 2))
                            .i32_const(tag)
                            .i32_eq()
                            .if_(BlockType::Empty);
                    }
                    let header = if tag.is_some() { ENUM_HEADER } else { 0 };
                    for (n, (i, fty)) in held.iter().enumerate() {
                        s.local_get(object);
                        let at =
                            crate::layout::place(types, ty, header, fields.iter().copied(), *i);
                        if n + 1 == held.len() && *fty == ty {
                            next_held(&mut s, types, ty, at, next, scratch);
                        } else {
                            load_held(&mut s, types, *fty, at);
                            s.call(self.mark_index(*fty));
                        }
                    }
                    if tag.is_some() {
                        s.end();
                    }
                }
            }
            _ => {}
        }
        s.local_get(next).local_set(object);
        s.br(0);
        s.end();
        s.end();
        f
    }

    /// `ayu.drop[Task](task)`: at the last reference, drops the result of a
    /// finished task, whose type follows from its spawn case.
    fn task_drop_function(&self, program: &TProgram, spawn_targets: &[usize]) -> Function {
        let ([task], mut l) = Locals::params();
        let count = l.i32();
        let parent = l.i32();
        let mut f = l.function();
        let mut s = f.instructions();
        self.release(&mut s, task, count);
        s.local_get(task)
            .i32_atomic_load(mem(TASK_STATE, 2))
            .i32_const(1)
            .i32_eq();
        s.if_(BlockType::Empty);
        for (case, fi) in spawn_targets.iter().enumerate() {
            let ret = program.funcs[*fi].ret;
            if managed(&self.types, ret) {
                s.local_get(task)
                    .i32_load(mem(TASK_CASE, 2))
                    .i32_const(case as i32)
                    .i32_eq()
                    .if_(BlockType::Empty);
                s.local_get(task);
                load_held(&mut s, &self.types, ret, TASK_RESULT);
                s.call(self.drops[&ret]);
                s.end();
            }
        }
        s.end();
        // The reference to the task that spawned it.
        s.local_get(task)
            .i32_load(mem(TASK_PARENT, 2))
            .local_set(parent);
        s.local_get(task).call(self.free_index());
        s.local_get(parent)
            .call(self.task_drop_index().expect("tasks"));
        s.end();
        f
    }

    /// `closure.drop(object)`: drops the closure's captured values.
    fn env_drop_function(&self, program: &TProgram, func: usize) -> Function {
        let first = program.funcs.len() - self.closures;
        let ([env], l) = Locals::params();
        let mut f = l.function();
        let mut s = f.instructions();
        for (i, ty) in self.captures[func - first].iter().enumerate() {
            if managed(&self.types, *ty) {
                s.local_get(env);
                let at = crate::typeck::CLOSURE_ENV + SLOT * i as u32;
                load_held(&mut s, &self.types, *ty, at);
                s.call(self.drops[ty]);
            }
        }
        s.end();
        f
    }
}

/// The fields of each variant of `ty`, by tag, if a function can return a
/// value of it without the cell: a `Result` or an `Option`, which the
/// caller most often takes apart at once (`f(x)?`, a `match`). Such a
/// function returns the tag (i32) and the fields, each as an i64 (zero for
/// those the variant does not have), where another returns the address of
/// a cell that holds them; so an `Ok` that is made and taken apart is never
/// in memory. Its callers put what it returns in a cell where they need
/// the value as one.
fn unboxed_variants(
    types: &Types,
    adts: &[AdtDef],
    provenance: Option<Ty>,
    ty: Ty,
) -> Option<Vec<Vec<Ty>>> {
    let layout = unboxed_layout(types, adts, provenance, ty)?;
    Some(
        layout
            .iter()
            .map(|fields| fields.iter().flat_map(UbField::slots).collect())
            .collect(),
    )
}

/// The most fields a value without its cell has: the Wasm locals that hold
/// them, and the block types of [`Ctx::ub_blocks`], are for this many.
const UB_SLOTS: usize = 2;

/// A field of a variant of a value returned without its cell (see
/// [`unboxed_layout`]).
#[derive(Clone, PartialEq, Debug)]
enum UbField {
    /// The field, as one slot.
    One(Ty),
    /// A struct of this type, as its fields, one slot each: `Ok(Parsed {
    /// value, next })` is returned as the tag and the two, never in memory.
    Struct(Ty, Vec<Ty>),
}

impl UbField {
    /// The types of the slots it takes.
    fn slots(&self) -> Vec<Ty> {
        match self {
            UbField::One(t) => vec![*t],
            UbField::Struct(_, fs) => fs.clone(),
        }
    }
}

/// [`unboxed_variants`], with what each field is: a small struct is
/// returned as its fields, where they fit in [`UB_SLOTS`] with what else
/// the variant has. (A struct a `where` holds of is rebuilt from such
/// fields without the check: they were a valid one's.)
fn unboxed_layout(
    types: &Types,
    adts: &[AdtDef],
    provenance: Option<Ty>,
    ty: Ty,
) -> Option<Vec<Vec<UbField>>> {
    let TyKind::Adt(a, args) = types.kind(ty) else {
        return None;
    };
    if *a != RESULT && *a != OPTION {
        return None;
    }
    let AdtKind::Enum { variants } = &adts[*a].kind else {
        return None;
    };
    let mut out = Vec::new();
    for (i, v) in variants.iter().enumerate() {
        let mut fields = match v.fields.len() {
            0 => Vec::new(),
            1 if *a == RESULT => vec![*args.get(i)?],
            1 => vec![*args.first()?],
            _ => return None,
        };
        // An `Err` has its provenance after the error (SPEC §5).
        if *a == RESULT
            && i == 1
            && let Some(steps) = provenance
        {
            fields.push(steps);
        }
        let others = fields.len().saturating_sub(1);
        let mut layout: Vec<UbField> = fields.iter().map(|t| UbField::One(*t)).collect();
        if let Some(first) = fields.first()
            && let Some(inner) = small_struct(types, adts, *first)
            && inner.len() + others <= UB_SLOTS
        {
            layout[0] = UbField::Struct(*first, inner);
        }
        out.push(layout);
    }
    (out.len() == 2).then_some(out)
}

/// The field types of `ty`, if it is a struct of one to [`UB_SLOTS`]
/// fields, each a Wasm value, that can be returned as its fields. Not a
/// `Secret`: what it holds is marked [`WIPE`] where its cell is made, and its
/// fields alone would be put in a cell, or never be in one, without that.
fn small_struct(types: &Types, adts: &[AdtDef], ty: Ty) -> Option<Vec<Ty>> {
    if is_secret(types, adts, ty) {
        return None;
    }
    let TyKind::Adt(a, args) = types.kind(ty) else {
        return None;
    };
    let AdtKind::Struct { fields } = &adts[*a].kind else {
        return None;
    };
    if fields.is_empty() || fields.len() > UB_SLOTS {
        return None;
    }
    let tys = fields
        .iter()
        .map(|(_, t)| types.find_subst(*t, args))
        .collect::<Option<Vec<_>>>()?;
    tys.iter()
        .all(|t| val_type(types, *t).is_some())
        .then_some(tys)
}

/// The field types of a struct (one entry, no tag) or of each enum variant
/// (with its tag), with the ADT's type arguments substituted.
/// The fields of each variant of `ty` (one, untagged, for a struct). An
/// `Err` has its provenance after the error (SPEC §5).
fn fields_of(types: &mut Types, program: &TProgram, ty: Ty) -> Vec<(Option<i32>, Vec<Ty>)> {
    let TyKind::Adt(a, args) = types.kind(ty).clone() else {
        return Vec::new();
    };
    let mut out = fields_of_adt(types, &program.adts, a, &args);
    if a == crate::typeck::RESULT
        && let Some(steps) = program.provenance
    {
        out[1].1.push(steps);
    }
    out
}

fn fields_of_adt(
    types: &mut Types,
    adts: &[AdtDef],
    a: usize,
    args: &[Ty],
) -> Vec<(Option<i32>, Vec<Ty>)> {
    let args = args.to_vec();
    match &adts[a].kind {
        AdtKind::Struct { fields } => {
            vec![(
                None,
                fields.iter().map(|(_, t)| types.subst(*t, &args)).collect(),
            )]
        }
        AdtKind::Enum { variants } => variants
            .iter()
            .enumerate()
            .map(|(i, v)| {
                (
                    Some(i as i32),
                    v.fields.iter().map(|t| types.subst(*t, &args)).collect(),
                )
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `ayu.dup(object) -> object`: adds a reference, unless the object is static.
fn dup_function(atomic: bool) -> Function {
    let ([object], mut l) = Locals::params();
    let count = l.i32();
    let mut f = l.function();
    let mut s = f.instructions();
    s.local_get(object).if_(BlockType::Empty);
    if atomic {
        // Static objects keep a negative count forever, so checking first is safe.
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_atomic_load(mem(HDR_RC, 2))
            .i32_const(0)
            .i32_ge_s();
        s.if_(BlockType::Empty);
        s.local_get(object)
            .i32_const(HEADER as i32)
            .i32_sub()
            .i32_const(1)
            .i32_atomic_rmw_add(mem(HDR_RC, 2))
            .drop();
        s.end();
        s.end();
        s.local_get(object).end();
        return f;
    }
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .i32_load(mem(HDR_RC, 2))
        .local_tee(count)
        .i32_const(0)
        .i32_ge_s();
    s.if_(BlockType::Empty);
    s.local_get(object)
        .i32_const(HEADER as i32)
        .i32_sub()
        .local_get(count)
        .i32_const(1)
        .i32_add()
        .i32_store(mem(HDR_RC, 2));
    s.end();
    s.end();
    s.local_get(object).end();
    f
}

/// The function that makes the span of function `me` in a module built to
/// deploy, of the same type: it is called only with tracing on
/// ([`Ctx::trace_point`]), and calls `me` between the two trace points.
fn traced_function((enter, exit): (u32, u32), site: u32, params: u32, me: u32) -> Function {
    let mut f = Function::new([]);
    let mut s = f.instructions();
    let point = |s: &mut InstructionSink<'_>, import: u32| {
        s.i32_const(0).i32_load(mem(TRACE_OFF, 2)).i32_eqz();
        s.if_(BlockType::Empty);
        s.i32_const(site as i32).call(import);
        s.end();
    };
    point(&mut s, enter);
    s.i32_const(TRACE_INSIDE).global_set(TRACE_ON);
    for p in 0..params {
        s.local_get(p);
    }
    s.call(me);
    point(&mut s, exit);
    s.end();
    f
}
