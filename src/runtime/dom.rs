//! The `ayu:dom` imports, which draw nothing outside a browser.

use super::memory::{read_string, write_bytes};
use super::{Data, Host};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::collections::HashMap;
use wasmtime::{Caller, Linker};

/// What a test's page keeps (`browser.local_storage`): a test begins with
/// nothing kept, and its threads share it.
#[derive(Debug, Default)]
pub struct Storage {
    kept: HashMap<String, String>,
    /// While a server draws the page (`browser.pages`), which has none.
    apart: bool,
}

/// Does what `browser.local_storage` asks, if that is what `kind` is: what
/// `dom_value` says next, for `get_item`. Outside a test nothing is kept:
/// a server that draws pages answers many people, and what one of them kept is
/// not for another.
fn storage(host: &Host, kind: &str, text: &str) -> Option<Option<String>> {
    let set = kind.strip_prefix("set_item ");
    if set.is_none() && !matches!(kind, "get_item" | "remove_item" | "apart") {
        return None;
    }
    let mut none = Storage::default();
    let mut run = host
        .test_run()
        .map(|r| r.storage.lock().unwrap_or_else(|e| e.into_inner()));
    let storage = run.as_deref_mut().unwrap_or(&mut none);
    match (kind, set) {
        ("apart", _) => storage.apart = !text.is_empty(),
        ("get_item", _) => {
            let kept = storage.kept.get(text).filter(|_| !storage.apart);
            return Some(Some(kept.map(|t| format!("={t}")).unwrap_or_default()));
        }
        _ if storage.apart => {}
        (_, Some(key)) => {
            storage.kept.insert(key.to_string(), text.to_string());
        }
        _ => {
            storage.kept.remove(text);
        }
    }
    Some(None)
}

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
                // What was asked just before (`job`, `get_item`), said once.
                let said = SAID.take();
                let did = match &said {
                    Some(said) => said.clone(),
                    None => DID.with_borrow(|d| d.join("\0")),
                };
                if did.len() > cap as usize {
                    SAID.set(said);
                    return Ok(did.len() as i32);
                }
                if said.is_none() {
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
                let (kind, text) = (read(kind), read(text));
                if let Some(said) = storage(caller.data_mut().host(), &kind, &text) {
                    SAID.set(said);
                    return;
                }
                // By the name of the function of std/browser that asks for it.
                let kind = match kind {
                    k if k == "job" => {
                        let n = JOBS.get() + 1;
                        JOBS.set(n);
                        SAID.set(Some(n.to_string()));
                        return;
                    }
                    k if k == "out" => "to_js".to_string(),
                    k if k == "scroll" => "scroll_to".to_string(),
                    k => k,
                };
                let did = format!("{kind} {text}");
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
    static SAID: std::cell::Cell<Option<String>> = const { std::cell::Cell::new(None) };
    static PARKED: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}
