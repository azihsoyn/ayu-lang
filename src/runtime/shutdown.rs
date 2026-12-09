//! Signals and the graceful shutdown of a server (SPEC §12.9).
//!
//! The steps, in order. [`handle_signals`] and [`stop_gracefully`] take
//! them, and nothing else does:
//!
//! 1. The first SIGTERM, SIGINT, SIGHUP or SIGQUIT calls [`begin_shutdown`],
//!    which records the signal: from then on `/readyz` says "not ready", and
//!    an `accept` that finds its listener closed names the signal. If no
//!    listener is open, there is nothing to drain: go to step 5.
//! 2. One line on stderr says what comes next. It is written before any
//!    listener closes: closing them ends the server's `accept` loop, and the
//!    process may exit before a line written after that. With no drain
//!    delay, step 3 follows at once, without a line of its own.
//! 3. After the drain delay (`AYU_DRAIN_MS`; 5 s with an admin port, else
//!    none), a line, then [`close_listeners`]: `accept` loops end, and the
//!    requests in flight finish while the program waits for its tasks.
//! 4. At the end of the grace period (`AYU_GRACE_MS`, 25 s, counted from the
//!    signal), a line, then [`cancel_every_task`]: every wait gives
//!    `Err("cancelled")`. The process exits when `main` returns.
//! 5. A second signal (or a first one with no listener open) runs
//!    `before_exit` and exits at once, with 128 + the signal's number.
//!
//! A listener counts as open from the moment its port accepts connections:
//! `listen_at` (in [`super::net`]) binds while holding the socket table,
//! which [`begin_shutdown`] reads, so a signal never falls between the two.

use super::net::{close_listeners, listener_open};
use greent_wasmtime::wasmtime;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use wasmtime::SharedMemory;

/// The signal that began a graceful shutdown, once one has. The signal
/// thread sets it ([`begin_shutdown`]); the admin server's `/readyz`, and
/// an `accept` that finds its listener closed, read it.
static SHUTDOWN: Mutex<Option<&'static str>> = Mutex::new(None);

/// The shared memories of this process's runs, for the end of a grace period
/// to cancel their tasks. `None` unless the process handles the signals
/// ([`handle_signals`]), so that library and test runs keep none.
/// `Runner::call` adds a run's memory ([`keep_memory`]);
/// [`cancel_every_task`] reads them.
static MEMORIES: Mutex<Option<Vec<SharedMemory>>> = Mutex::new(None);

/// Keeps `memory`, a run's shared memory, for [`cancel_every_task`], if this
/// process handles the signals.
pub(super) fn keep_memory(memory: &SharedMemory) {
    if let Some(memories) = MEMORIES.lock().unwrap().as_mut() {
        memories.push(memory.clone());
    }
}

/// How long the requests in flight have to finish after the first signal,
/// before their tasks are cancelled: `AYU_GRACE_MS`, or 25 seconds (within
/// Kubernetes's 30-second default, leaving time to clean up).
fn grace_period() -> std::time::Duration {
    let ms = std::env::var("AYU_GRACE_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(25_000);
    std::time::Duration::from_millis(ms)
}

/// The runs on greent, whose waiting tasks [`cancel_every_task`] wakes: a
/// wait of the module has no timeout there. Kept as [`MEMORIES`] is.
static RUNS: Mutex<Vec<greent_wasmtime::RunHandle>> = Mutex::new(Vec::new());

/// Keeps `run`, a run on greent, for [`cancel_every_task`], if this process
/// handles the signals.
pub(super) fn keep_run(run: greent_wasmtime::RunHandle) {
    if MEMORIES.lock().unwrap().is_some() {
        RUNS.lock().unwrap().push(run);
    }
}

/// Cancels every task of every run (SPEC §8.2): the end of a shutdown's
/// grace period. Their waits give `Err("cancelled")`.
fn cancel_every_task() {
    for memory in MEMORIES.lock().unwrap().iter().flatten() {
        let data = memory.data();
        let at = crate::codegen::SHUTDOWN_CELL as usize;
        if let Some(cells) = data.get(at..at + 4) {
            // SAFETY: an aligned i32 in bounds, which the guest reads atomically.
            unsafe { &*(cells[0].get() as *const std::sync::atomic::AtomicI32) }
                .store(1, Ordering::SeqCst);
        }
    }
    // After the mark: a task that waits, or is about to, looks again.
    for run in RUNS.lock().unwrap().iter() {
        run.wake_all();
    }
}

/// The signal whose first arrival cancelled every task
/// (`signal.cancel_on_stop()`), or 0.
static STOPPED_BY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The status a run ends with when a signal cancelled it
/// (`signal.cancel_on_stop()`): 128 + the signal's number, as a shell
/// says, whatever `main` returned.
pub fn stopped_status() -> Option<i32> {
    match STOPPED_BY.load(Ordering::SeqCst) {
        0 => None,
        s => Some(128 + s),
    }
}

/// Begins a graceful shutdown, because of `signal`: from now on `/readyz`
/// says "not ready" (SPEC §12.9). Returns whether a listener is open, which
/// a graceful shutdown needs; [`close_listeners`] ends the drain.
pub fn begin_shutdown(signal: &'static str) -> bool {
    *SHUTDOWN.lock().unwrap() = Some(signal);
    listener_open()
}

/// The signal a shutdown began with, once one has.
pub fn shutting_down() -> Option<&'static str> {
    *SHUTDOWN.lock().unwrap()
}

/// How long a stopping server keeps accepting before it closes its
/// listeners, for the platform to stop sending it requests:
/// `AYU_DRAIN_MS`, or 5 seconds with an admin port (`AYU_ADMIN_PORT`) and
/// none without one. Never past the grace period.
fn drain_delay(grace: std::time::Duration) -> std::time::Duration {
    let ms = std::env::var("AYU_DRAIN_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(if crate::admin::port().is_some() {
            5_000
        } else {
            0
        });
    std::time::Duration::from_millis(ms).min(grace)
}

/// Handles SIGTERM, SIGINT (^C), SIGHUP and SIGQUIT for `ayu run` and an
/// executable. The first one begins a graceful shutdown ([`begin_shutdown`])
/// if a listener is open: the listeners close after the drain delay, and the
/// tasks are cancelled at the end of the grace period; otherwise, and on a
/// second one, the process exits at once, with the status a shell gives a
/// signal (128 + its number), after `before_exit`. See the module's
/// documentation for the steps.
///
/// A signal the program takes (`std/signal`, [`super::signal`]) goes to it
/// instead, unless it comes again before the program took the last one,
/// which stops it at once. With `signal.cancel_on_stop()` and no listener
/// open, the first one cancels every task instead of stopping.
#[cfg(unix)]
pub fn handle_signals(before_exit: impl Fn() + Send + 'static) {
    use super::signal::{Delivery, deliver};
    use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIGUSR1, SIGUSR2, SIGWINCH};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([
        SIGTERM, SIGINT, SIGHUP, SIGQUIT, SIGUSR1, SIGUSR2, SIGWINCH,
    ]) else {
        return;
    };
    MEMORIES.lock().unwrap().get_or_insert_with(Vec::new);
    std::thread::spawn(move || {
        let mut stopping = false;
        for signal in signals.forever() {
            let again = match deliver(signal) {
                Delivery::Taken => continue,
                Delivery::Again => true,
                Delivery::NotTaken => false,
            };
            // Not taken, a new size of the terminal changes nothing.
            if signal == SIGWINCH {
                continue;
            }
            let name = match signal {
                SIGTERM => "SIGTERM",
                SIGINT => "SIGINT",
                SIGHUP => "SIGHUP",
                SIGQUIT => "SIGQUIT",
                SIGUSR1 => "SIGUSR1",
                _ => "SIGUSR2",
            };
            let stops_gracefully = !again && signal != SIGUSR1 && signal != SIGUSR2;
            // Step 1.
            if stops_gracefully && !stopping && begin_shutdown(name) {
                stopping = true;
                stop_gracefully(name);
                continue;
            }
            // A program that asked cleans up instead of stopping.
            if stops_gracefully && !stopping && super::signal::cancels_on_stop() {
                stopping = true;
                STOPPED_BY.store(signal, Ordering::SeqCst);
                eprintln!(
                    "\n{name}: cancelling every task (signal.cancel_on_stop); another signal stops at once"
                );
                cancel_every_task();
                continue;
            }
            // Step 5.
            super::fs::remove_new_files();
            before_exit();
            std::process::exit(128 + signal);
        }
    });
}

#[cfg(not(unix))]
pub fn handle_signals(_before_exit: impl Fn() + Send + 'static) {}

/// Steps 2 to 4 of a graceful shutdown that `signal` began, once
/// [`begin_shutdown`] found a listener open.
#[cfg(unix)]
fn stop_gracefully(name: &'static str) {
    let grace = grace_period();
    let drain = drain_delay(grace);
    // Step 2 (and with no drain delay, step 3).
    if drain.is_zero() {
        eprintln!(
            "\n{name}: stopping: closing the listeners; the requests in flight finish, or are cancelled after {} ms (AYU_GRACE_MS; another signal stops at once)",
            grace.as_millis()
        );
        close_listeners();
    } else {
        eprintln!(
            "\n{name}: stopping: not ready; the listeners close after {} ms (AYU_DRAIN_MS), and the requests in flight finish, or are cancelled {} ms after the signal (AYU_GRACE_MS; another signal stops at once)",
            drain.as_millis(),
            grace.as_millis()
        );
    }
    std::thread::spawn(move || {
        // Step 3.
        if !drain.is_zero() {
            std::thread::sleep(drain);
            eprintln!("{name}: the drain is over: closing the listeners");
            close_listeners();
        }
        // Step 4.
        std::thread::sleep(grace - drain);
        eprintln!("{name}: the grace period is over: cancelling the requests in flight");
        cancel_every_task();
    });
}
