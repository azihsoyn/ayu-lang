//! Hooks the program does not see: trace points (SPEC §12.7) and the
//! `ayu:why` log of a module built for `ayu why`.

use super::memory::read_memory;
use super::{Data, Host};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// Links the trace points' `enter` and `exit`, which record into the
/// thread's trace when the run is traced.
pub(super) fn link_trace<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    for (name, enter) in [("enter", true), ("exit", false)] {
        linker
            .func_wrap(
                crate::codegen::TRACE_MODULE,
                name,
                move |mut caller: Caller<'_, T>, site: i32| {
                    if let Some(t) = &mut caller.data_mut().host().trace {
                        t.record(site as u32, enter);
                    }
                },
            )
            .map_err(|e| anyhow!("{e}"))?;
    }
    Ok(())
}

/// The `ayu:why` hooks of a module built for `ayu why` (see
/// [`crate::why`]). They only write the log: nothing the program sees.
pub(super) fn link_why(linker: &mut Linker<Host>) -> Result<()> {
    let m = crate::why::MODULE;
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(m, "enter", |mut caller: Caller<'_, Host>, site: i32| {
            let host = caller.data_mut();
            if let Some(log) = host.why.clone() {
                log.enter(&mut host.why_thread, site as u32);
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "val",
            |mut caller: Caller<'_, Host>, site: i32, v: i64| {
                let Some(log) = caller.data().why.clone() else {
                    return;
                };
                let memory = caller.get_export("memory");
                let text = log.render(site as u32, v, &|addr, len| {
                    read_memory(&caller, memory.clone(), addr, len)
                });
                let host = caller.data_mut();
                let thread = host.thread().to_string();
                log.value(&mut host.why_thread, &thread, site as u32, text);
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "mark", |mut caller: Caller<'_, Host>, site: i32| {
            let host = caller.data_mut();
            if let Some(log) = host.why.clone() {
                let thread = host.thread().to_string();
                log.mark(&mut host.why_thread, &thread, site as u32);
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "chan",
            |mut caller: Caller<'_, Host>, site: i32, chan: i32| {
                let host = caller.data_mut();
                if let Some(log) = host.why.clone() {
                    let thread = host.thread().to_string();
                    log.chan(&mut host.why_thread, &thread, site as u32, chan as u32);
                }
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "exit", |mut caller: Caller<'_, Host>| {
            let host = caller.data_mut();
            if let Some(log) = host.why.clone() {
                log.exit(&mut host.why_thread);
            }
        })
        .map_err(e)?;
    Ok(())
}
