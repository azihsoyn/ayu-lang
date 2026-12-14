//! `Process` (SPEC §6.1, §12.5): running the other programs `[process]`
//! lists, for `std/process`. A program runs as itself, never through a
//! shell, with the few variables of the environment that
//! [`crate::procs::passed`] lets through and those the command sets.
//!
//! `std/process` encodes the request as fields ended by NUL bytes, then
//! what goes to the child's standard input:
//! `mode \0 program \0 dir \0 n \0 arg… \0 m \0 key \0 value … \0 stdin`,
//! with `mode` `run` (output captured) or `status` (the program's own
//! standard input, output and error). The answer, left for
//! `process_take`, is `status \0 length-of-stdout \0 stdout stderr`.

use super::Data;
use super::cancel::Interrupt;
use super::memory::{link_take, read_object};
use super::record::{blocking_leaving_call, left};
use crate::replay::{Arg, Asked};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use wasmtime::{Caller, Linker};

/// How long a child has to end after SIGTERM before it is killed.
const GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// Links the `ayu:process` imports.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    linker
        .func_wrap(
            "ayu:process",
            "run",
            |mut caller: Caller<'_, T>, request: i32| -> wasmtime::Result<i64> {
                let memory = caller.get_export("memory");
                let bytes =
                    read_object(&mut caller, memory, request as u32 as i64, 8).unwrap_or_default();
                let procs = caller.data_mut().host().procs();
                let dirs = super::fs_for(&mut caller);
                let interrupt = Interrupt::of(&mut caller);
                // A test's `set_env` reaches what it starts, under what the
                // request itself sets.
                let set = caller.data_mut().host().test_run().map(|r| r.vars());
                let request = Request::parse(&bytes).map(|mut r| {
                    let own = std::mem::take(&mut r.env);
                    r.env = set.unwrap_or_default();
                    r.env.retain(|(k, _)| !own.iter().any(|(n, _)| n == k));
                    r.env.extend(own);
                    r
                });
                blocking_leaving_call(
                    &mut caller,
                    "process.run",
                    (request, procs, dirs, interrupt),
                    |(request, _, _, _)| match request {
                        Ok(r) => Asked::new(&[Arg::Text(&r.shown())]).wrote(&r.stdin),
                        Err(e) => Asked::new(&[Arg::Text(e)]),
                    },
                    |(request, procs, dirs, interrupt)| {
                        left((|| {
                            let r = request.as_ref().map_err(Clone::clone)?;
                            let procs = procs
                                .as_deref()
                                .ok_or_else(|| crate::procs::no_list(&r.program))?;
                            if let (Some(dirs), Some(dir)) = (dirs, &r.dir) {
                                dirs.check(dir, crate::dirs::Access::Read)?;
                            }
                            r.run(procs, interrupt)
                        })())
                    },
                )
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    link_take(linker, "ayu:process")
}

/// What `std/process` asked for.
#[derive(Debug, Clone)]
struct Request {
    /// The program's own standard input, output and error (`status`),
    /// rather than captured ones (`run`).
    inherit: bool,
    program: String,
    dir: Option<String>,
    args: Vec<String>,
    env: Vec<(String, String)>,
    stdin: Vec<u8>,
}

impl Request {
    fn parse(bytes: &[u8]) -> Result<Request, String> {
        let bad = || "process: a request std/process did not make".to_string();
        let mut rest = bytes;
        let mut field = || -> Result<String, String> {
            let end = rest.iter().position(|b| *b == 0).ok_or_else(bad)?;
            let text = String::from_utf8(rest[..end].to_vec()).map_err(|_| bad())?;
            rest = &rest[end + 1..];
            Ok(text)
        };
        let inherit = match field()?.as_str() {
            "run" => false,
            "status" => true,
            _ => return Err(bad()),
        };
        let program = field()?;
        let dir = Some(field()?).filter(|d| !d.is_empty());
        let n: usize = field()?.parse().map_err(|_| bad())?;
        let args = (0..n).map(|_| field()).collect::<Result<Vec<_>, _>>()?;
        let m: usize = field()?.parse().map_err(|_| bad())?;
        let env = (0..m)
            .map(|_| Ok((field()?, field()?)))
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Request {
            inherit,
            program,
            dir,
            args,
            env,
            stdin: rest.to_vec(),
        })
    }

    /// The request as a recording shows it: the values of the variables
    /// named in `AYU_RECORD_REDACT` left out (SPEC §12.8).
    fn shown(&self) -> String {
        let redact = crate::replay::redacted_names();
        let mut parts = vec![
            if self.inherit { "status" } else { "run" }.to_string(),
            self.program.clone(),
        ];
        parts.extend(self.args.iter().cloned());
        for (k, v) in &self.env {
            let v = if redact.contains(k) { "redacted" } else { v };
            parts.push(format!("{k}={v}"));
        }
        if let Some(dir) = &self.dir {
            parts.push(format!("dir={dir}"));
        }
        crate::json::quote(&parts.join(" "))
    }

    /// Runs it, and gives the answer `process_take` takes.
    fn run(&self, procs: &crate::procs::Procs, interrupt: &Interrupt) -> Result<Vec<u8>, String> {
        let path = std::env::var("PATH").ok();
        let file = procs.resolve(&self.program, path.as_deref())?;
        let mut cmd = Command::new(&file);
        cmd.args(&self.args).env_clear();
        for (k, v) in std::env::vars_os() {
            if k.to_str().is_some_and(crate::procs::passed) {
                cmd.env(k, v);
            }
        }
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        if let Some(dir) = &self.dir {
            cmd.current_dir(dir);
        }
        if self.inherit {
            cmd.stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit());
        } else {
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        }
        let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", self.program))?;
        // Each pipe on a thread of its own, so a child that fills one while
        // another waits does not stop.
        let stdin = child.stdin.take().map(|mut pipe| {
            let bytes = self.stdin.clone();
            std::thread::spawn(move || {
                let _ = pipe.write_all(&bytes);
            })
        });
        let drain = |pipe: Option<Box<dyn Read + Send>>| {
            pipe.map(|mut pipe| {
                std::thread::spawn(move || {
                    let mut out = Vec::new();
                    let _ = pipe.read_to_end(&mut out);
                    out
                })
            })
        };
        let stdout = drain(
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let stderr = drain(
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let status = wait(&mut child, interrupt)?;
        if let Some(t) = stdin {
            let _ = t.join();
        }
        let out = stdout
            .map(|t| t.join().unwrap_or_default())
            .unwrap_or_default();
        let err = stderr
            .map(|t| t.join().unwrap_or_default())
            .unwrap_or_default();
        let mut answer = format!("{status}\0{}\0", out.len()).into_bytes();
        answer.extend(out);
        answer.extend(err);
        Ok(answer)
    }
}

/// Waits for `child` to end, and gives its status: its exit code, or 128
/// and the signal that ended it, as a shell says. A cancelled task ends it:
/// SIGTERM, and after [`GRACE`] SIGKILL; the call then fails `cancelled`.
fn wait(child: &mut Child, interrupt: &Interrupt) -> Result<i64, String> {
    let slice = std::time::Duration::from_millis(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(exit_code(status)),
            Ok(None) => {}
            Err(e) => return Err(format!("process: {e}")),
        }
        if let Some(why) = interrupt.why() {
            terminate(child);
            return Err(why);
        }
        std::thread::sleep(slice);
    }
}

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    {
        if let Ok(pid) = i32::try_from(child.id()) {
            // Safety: a signal to the child this process started.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        let until = std::time::Instant::now() + GRACE;
        while std::time::Instant::now() < until {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn exit_code(status: std::process::ExitStatus) -> i64 {
    if let Some(code) = status.code() {
        return code.into();
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return 128 + i64::from(sig);
        }
    }
    1
}
