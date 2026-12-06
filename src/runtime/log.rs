//! The `Log` import: the host side of [`crate::log`].

use super::memory::string_arg;
use super::record::{host_call, value_bytes};
use super::stdio::print_line;
use super::{Data, Value};
use crate::replay::{Arg, Asked};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// Links the `ayu:log` import.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    // `Log`: the line is made by a recorded call, with its time and the
    // trace's ids, and printed like `print`'s; so a replay prints the
    // recorded line, and a line below the minimum level is not printed.
    linker
        .func_wrap(
            "ayu:log",
            "write",
            move |mut caller: Caller<'_, T>,
                  level: i64,
                  template: i32,
                  msg: i32,
                  attrs: i32|
                  -> wasmtime::Result<()> {
                let template = string_arg(&mut caller, template);
                let msg = string_arg(&mut caller, msg);
                let attrs = string_arg(&mut caller, attrs);
                let ids = caller
                    .data_mut()
                    .host()
                    .trace
                    .as_ref()
                    .and_then(|r| r.current_ids(1));
                // What it was asked is the line's contents, without the
                // time: a counterfactual replay makes a line that changed
                // again (see `Replay::call`).
                let asked = || {
                    Asked::new(&[
                        Arg::Int(level),
                        Arg::Text(&template),
                        Arg::Text(&msg),
                        Arg::Text(&attrs),
                    ])
                };
                let o = host_call(&mut caller, "log.write", asked, || {
                    let line = crate::log::Record {
                        level,
                        template: &template,
                        msg: &msg,
                        attrs: &attrs,
                        ids,
                    }
                    .line(&crate::log::Config::from_env(), crate::log::now_ms());
                    value_bytes(line.unwrap_or_default().into_bytes())
                })?;
                if o.bytes.is_empty() {
                    return Ok(());
                }
                let line = String::from_utf8_lossy(&o.bytes).into_owned();
                print_line(&mut caller, Value::Str(line))
            },
        )
        .map_err(e)?;
    Ok(())
}
