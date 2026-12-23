//! The `ayu:dom` imports, which draw nothing outside a browser.

use super::Data;
use super::memory::{read_string, write_bytes};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// The `ayu:dom` imports. A page is drawn only in a browser (`ayu.js`); here
/// drawing does nothing, so that a web program's logic runs under `ayu test`
/// and `ayu run`. No event is being handled, so `dom_value()` says instead what the
/// program had the page do since it was last asked (`dom_emit`: `go /orders`),
/// each after a `\0`, for `browser.trial`.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    let m = "ayu:dom";
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker.func_wrap(m, "open", |_: i32| {}).map_err(e)?;
    linker
        .func_wrap(m, "attr", |_: i32, _: i32| {})
        .map_err(e)?;
    linker.func_wrap(m, "on", |_: i32, _: i64| {}).map_err(e)?;
    linker.func_wrap(m, "text", |_: i32| {}).map_err(e)?;
    linker.func_wrap(m, "close", || {}).map_err(e)?;
    linker.func_wrap(m, "commit", || {}).map_err(e)?;
    linker
        .func_wrap(
            m,
            "value",
            |mut caller: Caller<'_, T>, buf: i32, cap: i32| -> wasmtime::Result<i32> {
                // The number of the job just started, said once.
                let job = JOB.replace(None);
                let did = match job {
                    Some(n) => n.to_string(),
                    None => DID.with_borrow(|d| d.join("\0")),
                };
                if did.len() > cap as usize {
                    JOB.set(job);
                    return Ok(did.len() as i32);
                }
                if job.is_none() {
                    DID.with_borrow_mut(Vec::clear);
                }
                if !did.is_empty() {
                    let memory = caller.get_export("memory");
                    write_bytes(&mut caller, memory, buf as u32 as usize, did.as_bytes())?;
                }
                Ok(did.len() as i32)
            },
        )
        .map_err(e)?;
    // No call is answered here, so no bytes are held for `dom_take`.
    linker
        .func_wrap(m, "take", |_: i32, _: i32| {})
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "emit",
            |mut caller: Caller<'_, T>, kind: i32, text: i32| {
                let mut read = |ptr: i32| {
                    let memory = caller.get_export("memory");
                    read_string(&mut caller, memory, ptr as u32 as i64).unwrap_or_default()
                };
                // By the name of the function of std/browser that asks for it.
                let kind = match read(kind) {
                    k if k == "job" => {
                        let n = JOBS.get() + 1;
                        JOBS.set(n);
                        JOB.set(Some(n));
                        return;
                    }
                    k if k == "out" => "to_js".to_string(),
                    k if k == "scroll" => "scroll_to".to_string(),
                    k => k,
                };
                let did = format!("{kind} {}", read(text));
                DID.with_borrow_mut(|d| d.push(did));
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "give", |mut caller: Caller<'_, T>, what: i32, _: i32| {
            let memory = caller.get_export("memory");
            let what = read_string(&mut caller, memory, what as u32 as i64).unwrap_or_default();
            // `download`, the kind of file and its name, a line each.
            if let Some(("download", rest)) = what.split_once('\n') {
                let name = rest.split_once('\n').map_or("", |(_, name)| name);
                DID.with_borrow_mut(|d| d.push(format!("download {name}")));
            }
        })
        .map_err(e)?;
    // What std/browser's own code hands over between two calls (an event's
    // requests): held as `ayu.js` holds it. Nothing held means `browser.fetch`
    // was called outside an event of a page, which stops the program.
    linker
        .func_wrap(m, "park", |p: i32| PARKED.set(p))
        .map_err(e)?;
    linker
        .func_wrap(m, "unpark", || -> wasmtime::Result<i32> {
            match PARKED.replace(0) {
                0 => Err(wasmtime::Error::msg(
                    "browser.fetch is called by an event, or by `opened`, of an app made with browser.page_app",
                )),
                p => Ok(p),
            }
        })
        .map_err(e)?;
    Ok(())
}

thread_local! {
    static DID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static JOBS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static JOB: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    static PARKED: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}
