//! The `ayu:dom` imports, which draw nothing outside a browser.

use super::memory::{read_string, write_bytes};
use super::{Data, Host};
use crate::json::{self, Value as Json};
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
            |mut caller: Caller<'_, T>, kind: i32, text: i32| -> wasmtime::Result<()> {
                let mut read = |ptr: i32| {
                    let memory = caller.get_export("memory");
                    read_string(&mut caller, memory, ptr as u32 as i64).unwrap_or_default()
                };
                let (kind, text) = (read(kind), read(text));
                if let Some(said) = storage(caller.data_mut().host(), &kind, &text) {
                    SAID.set(said);
                    return Ok(());
                }
                // The text of a value's number, which the page would hold.
                // (Nothing here lets go of a value before the program ends.)
                if kind == "own" {
                    PARKED.set(BEFORE.get());
                    return Ok(());
                }
                if kind == "js" {
                    SAID.set(Some(js(&text).map_err(wasmtime::Error::msg)?));
                    return Ok(());
                }
                // By the name of the function of std/browser that asks for it.
                let kind = match kind {
                    k if k == "job" => {
                        let n = JOBS.get() + 1;
                        JOBS.set(n);
                        SAID.set(Some(n.to_string()));
                        return Ok(());
                    }
                    k if k == "out" => "to_js".to_string(),
                    k if k == "scroll" => "scroll_to".to_string(),
                    k => k,
                };
                let did = format!("{kind} {text}");
                DID.with_borrow_mut(|d| d.push(did));
                Ok(())
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "give", |mut caller: Caller<'_, T>, what: i32, b: i32| {
            let memory = caller.get_export("memory");
            let what = read_string(&mut caller, memory, what as u32 as i64).unwrap_or_default();
            // For std/js, what it holds, by the number that is the value next.
            if let Some(kind) = what.strip_prefix("js ") {
                let memory = caller.get_export("memory");
                let b = super::memory::read_object(&mut caller, memory, b as u32 as i64, 8);
                SAID.set(Some(copied(kind, &b.unwrap_or_default())));
                return;
            }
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
        .func_wrap(m, "park", |p: i32| BEFORE.set(PARKED.replace(p)))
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

/// What std/js asks of JavaScript, where there is none: `text` is what is
/// asked and of what (see `view.js` in `ayu.js`). A value a test makes
/// (`js.of({ index: 1 })`) can be read, by its members and `at`; anything else
/// stops the program, saying what it needed a browser for.
fn js(text: &str) -> Result<String, String> {
    let asked = json::parse(text)?;
    let Json::Arr(asked) = &asked else {
        return Err("std/js asked for nothing".into());
    };
    let op = asked.first().and_then(Json::as_str).unwrap_or("");
    let value = |i: usize| match asked.get(i) {
        Some(Json::Num(n)) => VALUES.with_borrow(|v| v.get(*n as usize).cloned().flatten()),
        _ => None,
    };
    let name = || asked.get(2).and_then(Json::as_str).unwrap_or("");
    let needs = |what: String| {
        Err(format!(
            "{what} needs a browser: `ayu test` and a server have no JavaScript. A test calls the component's own functions, with values made by `js.of`"
        ))
    };
    let said = |s: String| Ok(format!("={s}"));
    Ok(match op {
        "of" => hold(asked.get(1).and_then(given)),
        "get" => match (value(1), name()) {
            (Some(Json::Arr(xs)), "length") => hold(Some(Json::Num(xs.len() as f64))),
            (Some(v), name) => hold(v.get(name).cloned()),
            (None, _) => hold(None),
        },
        "call" => match (value(1), name(), asked.get(3)) {
            (Some(Json::Arr(xs)), "at", Some(args)) => {
                let i = match args.get("$array") {
                    Some(Json::Arr(a)) => match a.first().and_then(given) {
                        Some(Json::Num(n)) => n as i64,
                        _ => 0,
                    },
                    _ => 0,
                };
                let i = if i < 0 { i + xs.len() as i64 } else { i };
                let x = usize::try_from(i).ok().and_then(|i| xs.get(i));
                hold(x.cloned())
            }
            (_, name, _) => return needs(format!("the call of JavaScript's `{name}`")),
        },
        "int" => match value(1) {
            Some(Json::Num(n)) if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 => {
                return said((n as i64).to_string());
            }
            _ => String::new(),
        },
        "float" => match value(1) {
            Some(Json::Num(n)) => return said(n.to_string()),
            _ => String::new(),
        },
        "bool" => match value(1) {
            Some(Json::Bool(b)) => return said(b.to_string()),
            _ => String::new(),
        },
        "text" => match value(1) {
            Some(Json::Str(s)) => return said(s),
            _ => String::new(),
        },
        "import" => {
            let file = asked.get(1).and_then(Json::as_str).unwrap_or("");
            return needs(format!("the JavaScript file {file}"));
        }
        "new" => return needs("a `new` of JavaScript's".into()),
        "function" => return needs("a function given to JavaScript".into()),
        _ => return needs("JavaScript".into()),
    })
}

/// An `Arg` of std/js, as the value it stands for; `None` for `undefined`.
/// The numbers or the bytes that `b` is, held: its number.
fn copied(kind: &str, b: &[u8]) -> String {
    let xs = match kind {
        "floats" => b
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| Json::Num(f64::from_le_bytes(*c)))
            .collect(),
        _ => b.iter().map(|x| Json::Num(f64::from(*x))).collect(),
    };
    hold(Some(Json::Arr(xs)))
}

fn hold(v: Option<Json>) -> String {
    VALUES.with_borrow_mut(|vs| {
        // 0 is `undefined`.
        if vs.is_empty() {
            vs.push(None);
        }
        vs.push(v);
        (vs.len() - 1).to_string()
    })
}

fn given(a: &Json) -> Option<Json> {
    if let Some(v) = a.get("$data") {
        return Some(v.clone());
    }
    if let Some(Json::Num(n)) = a.get("$js") {
        return VALUES.with_borrow(|v| v.get(*n as usize).cloned().flatten());
    }
    if let Some(Json::Arr(xs)) = a.get("$array") {
        let xs = xs.iter().map(|x| given(x).unwrap_or(Json::Null));
        return Some(Json::Arr(xs.collect()));
    }
    let Some(Json::Arr(fields)) = a.get("$object") else {
        return None;
    };
    let mut out = Vec::new();
    for f in fields {
        if let Json::Arr(f) = f
            && let [Json::Str(name), v] = &f[..]
            && let Some(v) = given(v)
        {
            out.push((name.clone(), v));
        }
    }
    Some(Json::Obj(out))
}

thread_local! {
    /// The values std/js holds, by number.
    static VALUES: std::cell::RefCell<Vec<Option<Json>>> = const { std::cell::RefCell::new(Vec::new()) };
    static DID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static JOBS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static SAID: std::cell::Cell<Option<String>> = const { std::cell::Cell::new(None) };
    static PARKED: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    /// What was held before that.
    static BEFORE: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}
