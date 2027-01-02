//! `print` and `eprint`: what the program prints, kept in order (and echoed
//! with `echo`, to standard output and standard error).

use super::memory::{link_take, read_string, with_object};
use super::record::{blocking_leaving_call, host_call, left, stopper, value};
use super::{Data, Host, Value};
use crate::replay::{Arg, Asked};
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
                // A run that only writes what it prints writes the text from
                // where it is in the program's memory, which is UTF-8 as
                // every `String` is.
                if caller.data_mut().host().only_writes() {
                    with_object(&mut caller, memory, ptr as u32 as i64, 4, write_line);
                    return Ok(());
                }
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
    // Standard input (SPEC §6.1): a line without its line break, or the
    // rest; `-1` at the end. Text that is not UTF-8 is read with U+FFFD in
    // its place. A run whose time is virtual (`ayu test`) has none: its
    // tests do not wait on a person.
    linker
        .func_wrap(
            "ayu:stdio",
            "stdin_read",
            |mut caller: Caller<'_, T>, whole: i64| -> wasmtime::Result<i64> {
                let none = virtual_run(&mut caller);
                blocking_leaving_call(
                    &mut caller,
                    "stdin.read",
                    (whole, none),
                    |(whole, _)| Asked::new(&[Arg::Int(*whole)]),
                    |(whole, none)| {
                        if *none {
                            return value(-1);
                        }
                        match read_stdin(*whole != 0) {
                            Some(text) => left(Ok(text.into_bytes())),
                            None => value(-1),
                        }
                    },
                )
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    linker
        .func_wrap(
            "ayu:stdio",
            "is_terminal",
            |mut caller: Caller<'_, T>, fd: i64| -> wasmtime::Result<i32> {
                let none = virtual_run(&mut caller);
                let o = host_call(
                    &mut caller,
                    "stdio.is_terminal",
                    || Asked::new(&[Arg::Int(fd)]),
                    || {
                        use std::io::IsTerminal;
                        let yes = !none
                            && match fd {
                                0 => std::io::stdin().is_terminal(),
                                1 => std::io::stdout().is_terminal(),
                                _ => std::io::stderr().is_terminal(),
                            };
                        value(i64::from(yes))
                    },
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    link_take(linker, "ayu:stdio")
}

/// Whether the run's time is virtual, as `ayu test`'s is: it has no
/// standard input and no terminal.
fn virtual_run<T: Data>(caller: &mut Caller<'_, T>) -> bool {
    super::sched::sched_of(caller).is_some() || caller.data_mut().host().virtual_clock.is_some()
}

/// A line of standard input without its line break, or all that is left;
/// `None` at its end.
fn read_stdin(whole: bool) -> Option<String> {
    use std::io::{BufRead, Read};
    let mut bytes = Vec::new();
    let stdin = std::io::stdin();
    let mut lock = stdin.lock();
    let n = if whole {
        lock.read_to_end(&mut bytes).ok()?
    } else {
        lock.read_until(b'\n', &mut bytes).ok()?
    };
    if n == 0 {
        return None;
    }
    if !whole {
        if bytes.ends_with(b"\n") {
            bytes.pop();
        }
        if bytes.ends_with(b"\r") {
            bytes.pop();
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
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

/// One printed value: with `echo` it is written, and otherwise kept for
/// whoever runs the program to read ([`Host::output`]). Not both: a program
/// that prints for as long as it runs, as a server does, would keep all of
/// it.
fn print_value(host: &mut Host, v: Value) {
    if let Some(run) = &host.greent {
        return run.print(v);
    }
    match &host.threads {
        Some(t) => {
            // (Held while writing too, so that lines are in one order.)
            let mut out = t.output.lock().unwrap();
            if t.echo {
                echo(&v);
            } else {
                out.push(v);
            }
        }
        None => {
            if host.echo {
                echo(&v);
            } else {
                host.output.push(v);
            }
        }
    }
}

/// Writes a printed text and the end of its line on standard output, as
/// [`echo`] does.
fn write_line(text: &[u8]) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(text).and_then(|()| out.write_all(b"\n")) {
        // What `println!` does.
        panic!("failed printing to stdout: {e}");
    }
}

/// Writes a printed value where it goes: standard error for `eprint`.
pub(super) fn echo(v: &Value) {
    match v {
        Value::Stderr(_) => eprintln!("{v}"),
        _ => println!("{v}"),
    }
}
