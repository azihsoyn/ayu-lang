//! The `Fs` imports. Every result is recorded, and a replay answers from the
//! recording: it reads no file, and writes none.

use super::Host;
use super::memory::{link_take, string_arg};
use super::record::{host_call, leaving_call, left, value};
use crate::replay::{Arg, Asked};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// Links the `ayu:fs` imports.
pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            "ayu:fs",
            "read",
            |mut caller: Caller<'_, Host>, path: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                leaving_call(
                    &mut caller,
                    "fs.read",
                    || Asked::new(&[Arg::Text(&path)]),
                    || {
                        left(
                            std::fs::read(&path)
                                .map_err(|e| format!("{path}: {e}"))
                                .and_then(|b| match String::from_utf8(b) {
                                    Ok(s) => Ok(s.into_bytes()),
                                    Err(_) => Err(format!("{path}: not UTF-8 text")),
                                }),
                        )
                    },
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "write",
            |mut caller: Caller<'_, Host>, path: i32, text: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                let text = string_arg(&mut caller, text);
                leaving_call(
                    &mut caller,
                    "fs.write",
                    || Asked::new(&[Arg::Text(&path)]).wrote(text.as_bytes()),
                    || match std::fs::write(&path, &text) {
                        Ok(()) => value(0),
                        Err(e) => left(Err(format!("{path}: {e}"))),
                    },
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "exists",
            |mut caller: Caller<'_, Host>, path: i32| -> wasmtime::Result<i32> {
                let path = string_arg(&mut caller, path);
                let o = host_call(
                    &mut caller,
                    "fs.exists",
                    || Asked::new(&[Arg::Text(&path)]),
                    || value(std::path::Path::new(&path).exists() as i64),
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "list",
            |mut caller: Caller<'_, Host>, path: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                leaving_call(
                    &mut caller,
                    "fs.list",
                    || Asked::new(&[Arg::Text(&path)]),
                    || left(list_dir(&path)),
                )
            },
        )
        .map_err(e)?;
    link_take(linker, "ayu:fs")
}

/// The names in the directory at `path`, sorted, one a line.
fn list_dir(path: &str) -> Result<Vec<u8>, String> {
    let entries = std::fs::read_dir(path).map_err(|e| format!("{path}: {e}"))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{path}: {e}"))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| format!("{path}: the name {n:?} is not UTF-8 text"))?;
        if name.contains('\n') {
            return Err(format!("{path}: the name {name:?} has a line break"));
        }
        names.push(name);
    }
    names.sort();
    Ok(names.join("\n").into_bytes())
}
