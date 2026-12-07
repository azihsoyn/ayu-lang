//! The host side of the `ayu:sched` imports of a test build, whose threads
//! run under the deterministic scheduler ([`crate::sched`]).

use super::failure::format_path;
use super::{Data, Host};
use crate::sched::Sched;
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use wasmtime::{Caller, Linker};

/// The deterministic scheduler and the calling thread's id, in a test build
/// with threads.
pub(super) fn sched_of<T: Data>(caller: &mut Caller<'_, T>) -> Option<(Arc<Sched>, u32)> {
    let h = caller.data_mut().host();
    Some((h.threads.as_ref()?.sched.clone()?, h.tid))
}

/// Links the `ayu:sched` imports.
pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    let module = crate::codegen::SCHED_MODULE;
    linker
        .func_wrap(
            module,
            "wait",
            |mut caller: Caller<'_, Host>,
             addr: i32,
             expected: i64,
             offset: i32,
             wide: i32,
             what: i32|
             -> wasmtime::Result<()> {
                let Some((sched, me)) = sched_of(&mut caller) else {
                    return Ok(());
                };
                let at = (addr as u32).wrapping_add(offset as u32);
                let Some(wasmtime::Extern::SharedMemory(memory)) = caller.get_export("memory")
                else {
                    return Err(wasmtime::Error::msg("no shared memory"));
                };
                let data = memory.data();
                let value = match data.get(at as usize..at as usize + if wide != 0 { 8 } else { 4 })
                {
                    // SAFETY: the address is in bounds and aligned (the module
                    // waits only on naturally aligned fields), and the scheduler
                    // runs one thread at a time.
                    Some(cells) if wide != 0 => unsafe {
                        (*(cells[0].get() as *const std::sync::atomic::AtomicI64))
                            .load(Ordering::SeqCst)
                    },
                    Some(cells) => unsafe {
                        i64::from(
                            (*(cells[0].get() as *const std::sync::atomic::AtomicU32))
                                .load(Ordering::SeqCst),
                        )
                    },
                    None => return Err(wasmtime::Error::msg("wait outside memory")),
                };
                if value != expected {
                    return Ok(());
                }
                let doing = match what {
                    0 => "waits for a task to finish",
                    1 => "waits for a channel's lock",
                    2 => "waits to receive from an empty channel",
                    3 => "waits to send to a full channel",
                    4 => "waits for a receiver to take its value",
                    _ => "waits in a select for any of its channels",
                };
                let bt = wasmtime::WasmBacktrace::capture(&caller);
                let names = bt
                    .frames()
                    .iter()
                    .filter_map(|f| f.func_name())
                    .filter(|n| !n.starts_with("ayu.") && !n.starts_with("wasi"));
                let what = format!("{doing}{}", format_path(names));
                sched.block(me, at, what).map_err(wasmtime::Error::msg)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            module,
            "notify",
            |mut caller: Caller<'_, Host>, addr: i32, offset: i32| -> wasmtime::Result<()> {
                let Some((sched, me)) = sched_of(&mut caller) else {
                    return Ok(());
                };
                sched.wake((addr as u32).wrapping_add(offset as u32));
                sched.yield_now(me).map_err(wasmtime::Error::msg)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            module,
            "yield",
            |mut caller: Caller<'_, Host>| -> wasmtime::Result<()> {
                let Some((sched, me)) = sched_of(&mut caller) else {
                    return Ok(());
                };
                sched.yield_now(me).map_err(wasmtime::Error::msg)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            module,
            "idle",
            |mut caller: Caller<'_, Host>| -> wasmtime::Result<()> {
                let Some((sched, me)) = sched_of(&mut caller) else {
                    return Ok(());
                };
                sched.idle(me).map_err(wasmtime::Error::msg)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}
