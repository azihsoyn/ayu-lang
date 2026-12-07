//! The program's control of its trace (SPEC §12.7, "Turning tracing on and
//! off"): `set_tracing`, `set_trace_sampling` and `tracing`, imported from
//! `ayu:log` under the `Log` capability. Only the program calls them: the
//! host offers no other way to change what a run exports.
//!
//! Each is a recorded host call (see [`host_call`]), so a replay checks that
//! the program asked the same, and a change applies in the replay too.

use super::Host;
use super::record::{host_call, nothing, value};
use crate::replay::{Arg, Asked};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::sync::atomic::{AtomicI32, Ordering};
use wasmtime::{Caller, Linker};

/// Links `ayu:log`'s `trace_enable`, `trace_sample`, `trace_flags` and
/// `trace_ratio`.
pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            "ayu:log",
            "trace_enable",
            |mut caller: Caller<'_, Host>, on: i32| -> wasmtime::Result<()> {
                let on = on != 0;
                let asked = || Asked::new(&[Arg::Int(i64::from(on))]);
                host_call(&mut caller, "log.trace_enable", asked, || value(0))?;
                // In a replay too: what the program set is part of its run.
                let Some(control) = caller.data().trace.as_ref().map(|r| r.control.clone()) else {
                    return Ok(());
                };
                let _changing = control.changing.lock().unwrap();
                control.set_on(on);
                set_cell(&mut caller, !on);
                Ok(())
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:log",
            "trace_sample",
            |mut caller: Caller<'_, Host>, ratio: f64| -> wasmtime::Result<()> {
                let shown = format!("{ratio}");
                let asked = || Asked::new(&[Arg::Text(&shown)]);
                host_call(&mut caller, "log.trace_sample", asked, || value(0))?;
                if let Some(r) = &caller.data().trace {
                    r.control.set_ratio(ratio);
                }
                Ok(())
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:log",
            "trace_flags",
            |mut caller: Caller<'_, Host>| -> wasmtime::Result<i64> {
                let flags = match &caller.data().trace {
                    Some(r) => 2 | i64::from(r.control.is_on()),
                    None => 0,
                };
                Ok(host_call(&mut caller, "log.trace_flags", nothing, || value(flags))?.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:log",
            "trace_ratio",
            |mut caller: Caller<'_, Host>| -> wasmtime::Result<f64> {
                let ratio = caller
                    .data()
                    .trace
                    .as_ref()
                    .map_or(1.0, |r| r.control.ratio());
                let o = host_call(&mut caller, "log.trace_ratio", nothing, || {
                    value(ratio.to_bits() as i64)
                })?;
                Ok(f64::from_bits(o.ret as u64))
            },
        )
        .map_err(e)?;
    Ok(())
}

/// Writes the guest's cell that turns its trace points off (see
/// `codegen::TRACE_OFF`): in a module with threads their memory is shared,
/// so every thread sees it.
fn set_cell(caller: &mut Caller<'_, Host>, off: bool) {
    let at = crate::codegen::TRACE_OFF as usize;
    let v = i32::from(off);
    match caller.get_export("memory") {
        Some(wasmtime::Extern::SharedMemory(m)) => {
            if let Some(cells) = m.data().get(at..at + 4) {
                // SAFETY: an aligned i32 in bounds, which other threads read.
                unsafe { &*(cells[0].get() as *const AtomicI32) }.store(v, Ordering::SeqCst);
            }
        }
        Some(wasmtime::Extern::Memory(m)) => {
            let _ = m.write(caller, at, &v.to_le_bytes());
        }
        _ => {}
    }
}

/// The same imports for a run that does not trace (a run on greent, which
/// a traced run never is: SPEC §8.4): turning tracing on or off and setting
/// the sampling change nothing, and `tracing()` says the run exports nothing.
#[cfg(feature = "runner")]
pub(super) fn link_untraced<D: super::Data>(linker: &mut Linker<D>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap("ayu:log", "trace_enable", |_: Caller<'_, D>, _: i32| {})
        .map_err(e)?;
    linker
        .func_wrap("ayu:log", "trace_sample", |_: Caller<'_, D>, _: f64| {})
        .map_err(e)?;
    linker
        .func_wrap("ayu:log", "trace_flags", |_: Caller<'_, D>| -> i64 { 0 })
        .map_err(e)?;
    linker
        .func_wrap("ayu:log", "trace_ratio", |_: Caller<'_, D>| -> f64 { 1.0 })
        .map_err(e)?;
    Ok(())
}
