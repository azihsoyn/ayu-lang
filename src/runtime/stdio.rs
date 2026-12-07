//! `print` and `eprint`: what the program prints, kept in order (and echoed
//! with `echo`, to standard output and standard error).

use super::memory::read_string;
use super::record::stopper;
use super::{Data, Host, Value};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// Links the `ayu:stdio` imports.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    linker
        .func_wrap(
            "ayu:stdio",
            "print",
            |mut caller: Caller<'_, T>, v: i64| -> wasmtime::Result<()> {
                print_line(&mut caller, Value::Int(v))
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:stdio",
            "print_str",
            |mut caller: Caller<'_, T>, ptr: i32| -> wasmtime::Result<()> {
                let memory = caller.get_export("memory");
                let text = read_string(&mut caller, memory, ptr as u32 as i64).unwrap_or_default();
                print_line(&mut caller, Value::Str(text))
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:stdio",
            "eprint",
            |mut caller: Caller<'_, T>, ptr: i32| -> wasmtime::Result<()> {
                let memory = caller.get_export("memory");
                let text = read_string(&mut caller, memory, ptr as u32 as i64).unwrap_or_default();
                print_line(&mut caller, Value::Stderr(text))
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}

/// Prints a line; in a recorded or replayed run, as one step with its event.
pub(super) fn print_line<T: Data>(caller: &mut Caller<'_, T>, v: Value) -> wasmtime::Result<()> {
    let Some(r) = caller.data_mut().host().replay.clone() else {
        print_value(caller.data_mut().host(), v);
        return Ok(());
    };
    let stop = stopper(caller);
    let thread = caller.data_mut().host().thread().to_string();
    let text = v.to_string();
    let stderr = matches!(v, Value::Stderr(_));
    let host = caller.data_mut().host();
    r.print(&thread, &text, stderr, &stop, || print_value(host, v))
        .map_err(|e| err!("{e}"))
}

/// Records (and with `echo`, prints) one printed value.
fn print_value(host: &mut Host, v: Value) {
    #[cfg(feature = "runner")]
    if let Some(run) = &host.greent {
        return run.print(v);
    }
    match &host.threads {
        Some(t) => {
            let mut out = t.output.lock().unwrap();
            if t.echo {
                echo(&v);
            }
            out.push(v);
        }
        None => {
            if host.echo {
                echo(&v);
            }
            host.output.push(v);
        }
    }
}

/// Writes a printed value where it goes: standard error for `eprint`.
pub(super) fn echo(v: &Value) {
    match v {
        Value::Stderr(_) => eprintln!("{v}"),
        _ => println!("{v}"),
    }
}
