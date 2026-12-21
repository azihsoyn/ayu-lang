//! The `ayu:dom` imports, which draw nothing outside a browser.

use super::Data;
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::Linker;

/// The `ayu:dom` imports. A page is drawn only in a browser (`ayu.js`); here
/// drawing does nothing, so that a web program's logic runs under `ayu test`
/// and `ayu run`. No event is being handled, so `dom_value()` is `""`, and no host takes
/// what `dom_emit` hands it.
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
        .func_wrap(m, "value", |_: i32, _: i32| -> i32 { 0 })
        .map_err(e)?;
    // No call is answered here, so no bytes are held for `dom_take`.
    linker
        .func_wrap(m, "take", |_: i32, _: i32| {})
        .map_err(e)?;
    linker
        .func_wrap(m, "emit", |_: i32, _: i32| {})
        .map_err(e)?;
    linker
        .func_wrap(m, "give", |_: i32, _: i32| {})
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
    static PARKED: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}
