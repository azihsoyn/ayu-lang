//! Why a run failed: the failed site (a contract, an assertion, a hole) the
//! module names, or a Wasm trap with its call path; and the sites the
//! compiler embeds in the module.

use super::memory::read_string;
use super::{Host, MAX_FRAMES};
use greent_wasmtime::wasmtime;
use wasmtime::{Instance, Store};

/// Explains why a call trapped: a failed site, or a plain Wasm trap.
pub(super) fn explain(
    wasm: &[u8],
    instance: &Instance,
    store: &mut Store<Host>,
    e: &wasmtime::Error,
) -> String {
    let mut global = |name: &str| {
        instance
            .get_global(&mut *store, name)
            .map(|g| g.get(&mut *store))
    };
    let site = global("ayu_fail").and_then(|v| v.i32()).unwrap_or(0);
    let values = [
        global("ayu_fail_left").and_then(|v| v.i64()).unwrap_or(0),
        global("ayu_fail_right").and_then(|v| v.i64()).unwrap_or(0),
    ];
    let memory = instance.get_export(&mut *store, "memory");
    let mut read = |v: i64| read_string(&mut *store, memory.clone(), v);
    failed_site(wasm, site, values, &mut read).unwrap_or_else(|| explain_trap(e))
}

/// [`explain`] inside a host function: why a call it made (a case body,
/// SPEC §12.2) failed.
pub(super) fn explain_caller(
    caller: &mut wasmtime::Caller<'_, Host>,
    e: &wasmtime::Error,
) -> String {
    if let Some(m) = super::scale::out_of_work(e, caller.data()) {
        return format!("the test {m}");
    }
    let mut global = |name: &str| {
        caller
            .get_export(name)
            .and_then(|x| x.into_global())
            .map(|g| g.get(&mut *caller))
    };
    let site = global("ayu_fail").and_then(|v| v.i32()).unwrap_or(0);
    let values = [
        global("ayu_fail_left").and_then(|v| v.i64()).unwrap_or(0),
        global("ayu_fail_right").and_then(|v| v.i64()).unwrap_or(0),
    ];
    let wasm = caller
        .data()
        .case
        .as_ref()
        .map(|c| c.wasm.clone())
        .unwrap_or_default();
    let memory = caller.get_export("memory");
    let mut read = |v: i64| read_string(&mut *caller, memory.clone(), v);
    failed_site(&wasm, site, values, &mut read).unwrap_or_else(|| explain_trap(e))
}

/// [`explain`] from what greent gives after a trap: the instance's exported
/// globals, read as it trapped, and the run's shared memory.
pub(super) fn explain_globals(
    wasm: &[u8],
    globals: &[(String, wasmtime::Val)],
    memory: &wasmtime::SharedMemory,
    e: &wasmtime::Error,
) -> String {
    let global = |name: &str| globals.iter().find(|(n, _)| n == name).map(|(_, v)| v);
    let site = global("ayu_fail").and_then(|v| v.i32()).unwrap_or(0);
    let values = [
        global("ayu_fail_left").and_then(|v| v.i64()).unwrap_or(0),
        global("ayu_fail_right").and_then(|v| v.i64()).unwrap_or(0),
    ];
    let mut read = |v: i64| super::memory::read_shared_string(memory, v);
    failed_site(wasm, site, values, &mut read).unwrap_or_else(|| explain_trap(e))
}

/// Explains a trap that no failed site of the module explains: a Wasm trap,
/// or a host function's error, with the call path.
pub(super) fn explain_trap(e: &wasmtime::Error) -> String {
    match e.downcast_ref::<wasmtime::Trap>() {
        Some(trap) => format!("runtime error: {trap}{}", call_path(e)),
        // A host function failed (e.g. `listen` on a port in use): its
        // message is the root cause, under the Wasm backtrace.
        None => format!("runtime error: {}{}", e.root_cause(), call_path(e)),
    }
}

/// ` in fib <- main`: where a trap happened, innermost function first.
pub(super) fn call_path(e: &wasmtime::Error) -> String {
    let Some(bt) = e.downcast_ref::<wasmtime::WasmBacktrace>() else {
        return String::new();
    };
    let names = bt.frames().iter().filter_map(|f| f.func_name());
    let path = format_path(names);
    if bt.frames().len() >= MAX_FRAMES {
        format!("{path} (only the innermost {MAX_FRAMES} calls were recorded)")
    } else {
        path
    }
}

/// Joins function names, innermost first, collapsing repeats (`deep x9999`)
/// and keeping at most a few groups.
pub(super) fn format_path<'a>(names: impl Iterator<Item = &'a str>) -> String {
    const MAX_GROUPS: usize = 8;
    let mut groups: Vec<(&str, usize)> = Vec::new();
    for n in names {
        match groups.last_mut() {
            Some((last, count)) if *last == n => *count += 1,
            _ => groups.push((n, 1)),
        }
    }
    if groups.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = groups
        .iter()
        .take(MAX_GROUPS)
        .map(|(n, c)| {
            if *c == 1 {
                n.to_string()
            } else {
                format!("{n} x{c}")
            }
        })
        .collect();
    if groups.len() > MAX_GROUPS {
        parts.push(format!("... {} more", groups.len() - MAX_GROUPS));
    }
    format!(" in {}", parts.join(" <- "))
}

/// A run that stopped on a trap: a failed contract or assertion, a hole, or a
/// Wasm trap such as division by zero.
#[derive(Debug)]
pub struct Failure {
    pub message: String,
    /// The host state when it stopped: what the program printed, and the trace.
    pub host: Host,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

/// One entry of the `ayu:sites` custom section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SiteRecord {
    pub kind: String,
    pub func: String,
    pub line: usize,
    pub col: usize,
    pub text: String,
}

/// Reads the contract and hole sites that the compiler embedded in `wasm`.
pub fn sites(wasm: &[u8]) -> Vec<SiteRecord> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(wasmparser::Payload::CustomSection(c)) = payload else {
            continue;
        };
        if c.name() != crate::codegen::SITES_SECTION {
            continue;
        }
        // Site `n` is line `n`; an empty line (a site whose code was not
        // compiled) is a record with an empty kind.
        return String::from_utf8_lossy(c.data())
            .lines()
            .map(|line| {
                let mut f = line.splitn(5, '\t');
                let mut record = || {
                    Some(SiteRecord {
                        kind: f.next()?.to_string(),
                        func: f.next()?.to_string(),
                        line: f.next()?.parse().ok()?,
                        col: f.next()?.parse().ok()?,
                        text: f.next()?.to_string(),
                    })
                };
                record().unwrap_or_default()
            })
            .collect();
    }
    Vec::new()
}

/// Explains a failure of site `id` (1-based), if the module recorded one.
/// `values` are the two values `assert_eq` compared (the first is a shift's
/// amount); `read` reads a string.
fn failed_site(
    wasm: &[u8],
    id: i32,
    values: [i64; 2],
    read: &mut dyn FnMut(i64) -> Option<String>,
) -> Option<String> {
    let index = usize::try_from(id).ok()?.checked_sub(1)?;
    let s = sites(wasm).into_iter().nth(index)?;
    let at = format!("{}:{}", s.line, s.col);
    Some(match s.kind.as_str() {
        "assert_eq" if s.text == "unshown" => format!(
            "assertion failed at {at} in {}: the two sides differ (implement Show for their type to see them)",
            crate::codegen::quoted(&s.func)
        ),
        "assert_eq" => {
            let mut show = |v: i64| match s.text.as_str() {
                "shown" => read(v).unwrap_or_else(|| v.to_string()),
                "Bool" => (v != 0).to_string(),
                "Float" => format!("{:?}", f64::from_bits(v as u64)),
                "Char" => format!("{:?}", char::from_u32(v as u32).unwrap_or('?')),
                "String" => read(v).map_or_else(|| v.to_string(), |t| format!("{t:?}")),
                _ => v.to_string(),
            };
            format!(
                "assertion failed at {at} in {}: left = {}, right = {}",
                crate::codegen::quoted(&s.func),
                show(values[0]),
                show(values[1])
            )
        }
        // The amount the shift was given is in the left value.
        "shift" => format!(
            "shift by {} out of range in `{}` at {at} in {}",
            values[0],
            s.text,
            crate::codegen::quoted(&s.func)
        ),
        kind => crate::codegen::failure_text(kind, &s.func, s.line, s.col, &s.text),
    })
}
