//! Record and replay (see [`crate::replay`]): every capability call goes
//! through [`host_call`], which makes it for real, records it, or answers it
//! from a recording; and the `ayu:replay` hooks of a recording build.

use super::{Data, Host};
use crate::replay::{Asked, Outcome};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// A function that tells whether the run is stopping, for waits.
pub(super) fn stopper<T: Data>(caller: &mut Caller<'_, T>) -> impl Fn() -> bool + use<T> {
    let flag = caller.data_mut().stop_flag();
    move || flag.is_set()
}

/// A capability call: made for real, recorded, or answered from a recording
/// (see [`crate::replay`]).
///
/// `asked` is what the call was asked, which a recording keeps so that a
/// replay notices a call asked something else (made only when recording or
/// replaying).
pub(super) fn host_call<T: Data>(
    caller: &mut Caller<'_, T>,
    call: &str,
    asked: impl FnOnce() -> Asked,
    real: impl FnOnce() -> Outcome,
) -> wasmtime::Result<Outcome> {
    match caller.data_mut().host().replay.clone() {
        None => Ok(real()),
        Some(r) => {
            let thread = caller.data_mut().host().thread().to_string();
            let stop = stopper(caller);
            r.call(&thread, call, &asked(), &stop, real)
                .map_err(|e| err!("{e}"))
        }
    }
}

/// A [`host_call`] that may wait for long (see [`Data::blocking`]): outside
/// a recorded or replayed run, `real` runs without keeping other tasks from
/// running (it owns `input`, which `asked` reads too). A recorded run is not
/// on greent, so there it waits as before.
pub(super) fn blocking_call<T: Data, I: Send + 'static>(
    caller: &mut Caller<'_, T>,
    call: &str,
    input: I,
    asked: impl FnOnce(&I) -> Asked,
    real: impl FnOnce(&I) -> Outcome + Send + 'static,
) -> wasmtime::Result<Outcome> {
    if caller.data_mut().host().replay.is_none() {
        return T::blocking(caller, move || real(&input));
    }
    host_call(caller, call, || asked(&input), || real(&input))
}

/// What a call with no arguments was asked.
pub(super) fn nothing() -> Asked {
    Asked::default()
}

/// A call that may leave a string for `take` (see [`host_call`]): the
/// outcome's bytes.
pub(super) fn leaving_call<T: Data>(
    caller: &mut Caller<'_, T>,
    call: &str,
    asked: impl FnOnce() -> Asked,
    real: impl FnOnce() -> Outcome,
) -> wasmtime::Result<i64> {
    let o = host_call(caller, call, asked, real)?;
    caller.data_mut().host().pending = o.bytes;
    Ok(o.ret)
}

/// A [`leaving_call`] that may wait for long (see [`blocking_call`]).
pub(super) fn blocking_leaving_call<T: Data, I: Send + 'static>(
    caller: &mut Caller<'_, T>,
    call: &str,
    input: I,
    asked: impl FnOnce(&I) -> Asked,
    real: impl FnOnce(&I) -> Outcome + Send + 'static,
) -> wasmtime::Result<i64> {
    let o = blocking_call(caller, call, input, asked, real)?;
    caller.data_mut().host().pending = o.bytes;
    Ok(o.ret)
}

/// The outcome of a call that leaves `bytes` (its length is the result), or
/// fails with a message (left instead; the result is `-1 - length`).
pub(super) fn left(r: Result<Vec<u8>, String>) -> Outcome {
    match r {
        Ok(bytes) => Outcome {
            ret: bytes.len() as i64,
            bytes,
            error: None,
        },
        Err(e) => Outcome {
            ret: -1 - e.len() as i64,
            bytes: e.into_bytes(),
            error: None,
        },
    }
}

/// An outcome from a result: `Ok(ret)` or an error message.
pub(super) fn outcome(r: Result<i64, String>) -> Outcome {
    match r {
        Ok(ret) => Outcome {
            ret,
            ..Outcome::default()
        },
        Err(e) => Outcome {
            error: Some(e),
            ..Outcome::default()
        },
    }
}

/// Whether this run replays a recording: then nothing real happens.
pub(super) fn replaying<T: Data>(caller: &mut Caller<'_, T>) -> bool {
    let host = caller.data_mut().host();
    host.replay.as_ref().is_some_and(|r| r.is_replay())
}

/// Links the `ayu:replay` hooks of a recording build.
pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    let m = crate::codegen::REPLAY_MODULE;
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(m, "chan", |mut caller: Caller<'_, Host>, addr: i32| {
            let host = caller.data_mut();
            host.chans_made += 1;
            if let Some(r) = &host.replay {
                r.chan(addr as u32, host.thread(), host.chans_made);
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "lock",
            |mut caller: Caller<'_, Host>, addr: i32| -> wasmtime::Result<()> {
                let Some(r) = caller.data().replay.clone() else {
                    return Ok(());
                };
                let stop = stopper(&mut caller);
                r.lock(addr as u32, caller.data().thread(), &stop)
                    .map_err(|e| err!("{e}"))
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "locked", |caller: Caller<'_, Host>, addr: i32| {
            if let Some(r) = &caller.data().replay {
                r.locked(addr as u32, caller.data().thread());
            }
        })
        .map_err(e)?;
    // The start (1) and the end (0) of a call whose value the program makes
    // a `Secret` or a `PII`: what is answered in between is sealed (see
    // `crate::sealed` and `Replay::seal`).
    linker
        .func_wrap(m, "seal", |caller: Caller<'_, Host>, start: i32| {
            if let Some(r) = &caller.data().replay {
                r.seal(caller.data().thread(), start == 1);
            }
        })
        .map_err(e)?;
    // A check of whether the task is cancelled: recorded where it found it
    // so, and answered from the recording in a replay (see
    // `Replay::cancelled`).
    linker
        .func_wrap(
            m,
            "cancelled",
            |caller: Caller<'_, Host>, live: i32, kind: i32| -> i32 {
                match &caller.data().replay {
                    Some(r) => i32::from(r.cancelled(caller.data().thread(), live, kind)),
                    None => i32::from(live == 1),
                }
            },
        )
        .map_err(e)?;
    Ok(())
}

/// The outcome of a call that gives `ret` and leaves nothing.
pub(super) fn value(ret: i64) -> Outcome {
    Outcome {
        ret,
        ..Outcome::default()
    }
}

/// The outcome of a call that leaves `bytes` and gives 0.
pub(super) fn value_bytes(bytes: Vec<u8>) -> Outcome {
    Outcome {
        ret: 0,
        bytes,
        error: None,
    }
}
