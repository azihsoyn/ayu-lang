//! Signals a program takes itself (SPEC §8.2, `std/signal`): SIGHUP to
//! reload, ^C to clean up. [`super::shutdown::handle_signals`] hands each
//! signal to [`deliver`] first; one the program took waits in its
//! `Signals` until `.next()` takes it.

use super::Data;
use super::cancel::Interrupt;
use super::record::{blocking_call, host_call, nothing, value};
use crate::replay::{Arg, Asked};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Condvar, Mutex};
use wasmtime::{Caller, Linker};

/// The signals `std/signal.Signal` names, in its order.
#[cfg(unix)]
const SIGNALS: [i32; 7] = [
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGTERM,
    libc::SIGQUIT,
    libc::SIGUSR1,
    libc::SIGUSR2,
    libc::SIGWINCH,
];
#[cfg(not(unix))]
const SIGNALS: [i32; 7] = [-1, 2, -1, -1, -1, -1, -1];

/// What a `Signals` took, and what came for it.
struct Taking {
    id: i64,
    /// Bit `i` for `SIGNALS[i]`.
    mask: i64,
    pending: VecDeque<i64>,
}

static TAKING: Mutex<Vec<Taking>> = Mutex::new(Vec::new());
static CAME: Condvar = Condvar::new();
static NEXT_ID: AtomicI64 = AtomicI64::new(0);
static CANCEL_ON_STOP: AtomicBool = AtomicBool::new(false);

/// What became of a signal.
pub(super) enum Delivery {
    /// A `Signals` took it.
    Taken,
    /// A `Signals` takes it, but has not taken the last one yet: the
    /// program stops at once, so that ^C always gets through.
    Again,
    /// No `Signals` takes it: the default.
    NotTaken,
}

/// Hands `signal` to the `Signals` that take it.
pub(super) fn deliver(signal: i32) -> Delivery {
    let Some(index) = SIGNALS.iter().position(|s| *s == signal) else {
        return Delivery::NotTaken;
    };
    let index = index as i64;
    let mut taking = TAKING.lock().unwrap();
    let mut takers = taking
        .iter_mut()
        .filter(|t| t.mask & (1 << index) != 0)
        .peekable();
    if takers.peek().is_none() {
        return Delivery::NotTaken;
    }
    let mut again = false;
    for t in takers {
        again |= t.pending.contains(&index);
        if !t.pending.contains(&index) {
            t.pending.push_back(index);
        }
    }
    CAME.notify_all();
    if again {
        Delivery::Again
    } else {
        Delivery::Taken
    }
}

/// Whether the program called `signal.cancel_on_stop()`.
pub(super) fn cancels_on_stop() -> bool {
    CANCEL_ON_STOP.load(Ordering::SeqCst)
}

fn listen(mask: i64) -> i64 {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    TAKING.lock().unwrap().push(Taking {
        id,
        mask,
        pending: VecDeque::new(),
    });
    id
}

/// The next signal `id` took: its index, `-1` when the task is cancelled
/// (or the run stops), `-2` when `id` is closed.
fn next(id: i64, interrupt: &Interrupt) -> i64 {
    let mut taking = TAKING.lock().unwrap();
    loop {
        let Some(t) = taking.iter_mut().find(|t| t.id == id) else {
            return -2;
        };
        if let Some(index) = t.pending.pop_front() {
            return index;
        }
        if interrupt.why().is_some() {
            return -1;
        }
        taking = CAME
            .wait_timeout(taking, std::time::Duration::from_millis(5))
            .unwrap()
            .0;
    }
}

fn close(id: i64) {
    TAKING.lock().unwrap().retain(|t| t.id != id);
    CAME.notify_all();
}

/// Links the `ayu:signal` imports.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    linker
        .func_wrap(
            "ayu:signal",
            "listen",
            |mut caller: Caller<'_, T>, mask: i64| -> wasmtime::Result<i64> {
                host_call(
                    &mut caller,
                    "signal.listen",
                    || Asked::new(&[Arg::Int(mask)]),
                    || value(listen(mask)),
                )
                .map(|o| o.ret)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:signal",
            "next",
            |mut caller: Caller<'_, T>, id: i64| -> wasmtime::Result<i64> {
                let interrupt = Interrupt::of(&mut caller);
                blocking_call(
                    &mut caller,
                    "signal.next",
                    (id, interrupt),
                    |(id, _)| Asked::new(&[Arg::Int(*id)]),
                    |(id, interrupt)| value(next(*id, interrupt)),
                )
                .map(|o| o.ret)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:signal",
            "close",
            |mut caller: Caller<'_, T>, id: i64| -> wasmtime::Result<i64> {
                host_call(
                    &mut caller,
                    "signal.close",
                    || Asked::new(&[Arg::Int(id)]),
                    || {
                        close(id);
                        value(0)
                    },
                )
                .map(|o| o.ret)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:signal",
            "cancel_on_stop",
            |mut caller: Caller<'_, T>, _: i64| -> wasmtime::Result<i64> {
                host_call(&mut caller, "signal.cancel_on_stop", nothing, || {
                    CANCEL_ON_STOP.store(true, Ordering::SeqCst);
                    value(0)
                })
                .map(|o| o.ret)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}
