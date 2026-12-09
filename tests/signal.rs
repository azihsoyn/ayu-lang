//! Signals a program takes itself (SPEC §8.2, `std/signal`), under `ayu run`.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

fn program(name: &str, src: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-signal-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    file
}

/// Runs `args`, and waits until the program prints `ready`.
fn start(args: &[&str]) -> (Child, BufReader<std::process::ChildStdout>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert_eq!(line, "ready\n");
    (child, out)
}

fn send(child: &Child, signal: &str) {
    let ok = Command::new("kill")
        .args([&format!("-{signal}"), &child.id().to_string()])
        .status()
        .unwrap()
        .success();
    assert!(ok);
    std::thread::sleep(std::time::Duration::from_millis(300));
}

/// The rest of standard output, and the exit status.
fn finish(mut child: Child, mut out: BufReader<std::process::ChildStdout>) -> (String, i32) {
    let mut rest = String::new();
    out.read_to_string(&mut rest).unwrap();
    let status = child.wait().unwrap().code().unwrap_or(-1);
    (rest, status)
}

const RELOAD: &str = r#"import "std/signal"

pub fn main() -> Result[(), String] with Stdio, Signal {
  let s = signal.listen([signal.Hup, signal.Usr1])?
  print("ready")
  var n = 0
  while n < 2 {
    print("got ${s.next()?}")
    n = n + 1
  }
  Ok(())
}
"#;

/// A signal the program takes comes to it, and does not stop it; a
/// recording keeps it, and a replay gives it back without one.
#[test]
fn a_program_takes_the_signals_it_listens_for() {
    let file = program("reload", RELOAD);
    let rec = file.with_extension("ayurec");
    let (child, out) = start(&[
        "run",
        &format!("--record={}", rec.display()),
        file.to_str().unwrap(),
    ]);
    send(&child, "HUP");
    send(&child, "USR1");
    let (rest, status) = finish(child, out);
    assert_eq!((rest.as_str(), status), ("got SIGHUP\ngot SIGUSR1\n", 0));
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["replay", rec.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "ready\ngot SIGHUP\ngot SIGUSR1\n"
    );
}

/// ^C always gets through: one that comes again before the program took the
/// last stops it; and a program that says nothing stops at the first.
#[test]
fn a_second_signal_before_the_first_was_taken_stops_the_program() {
    let file = program(
        "stuck",
        r#"import "std/signal"

pub fn main() -> Result[(), String] with Stdio, Signal, Clock {
  let _s = signal.listen([signal.Int])?
  print("ready")
  sleep(Duration.s(30))?
  Ok(())
}
"#,
    );
    let (child, out) = start(&["run", file.to_str().unwrap()]);
    send(&child, "INT");
    send(&child, "INT");
    assert_eq!(finish(child, out), (String::new(), 130));

    let file = program(
        "plain",
        "pub fn main() with Stdio, Clock {\n  print(\"ready\")\n  let _ = sleep(Duration.s(30))\n}\n",
    );
    let (child, out) = start(&["run", file.to_str().unwrap()]);
    send(&child, "INT");
    assert_eq!(finish(child, out), (String::new(), 130));
}

/// With `signal.cancel_on_stop()`, ^C cancels the tasks, which clean up.
#[test]
fn cancel_on_stop_cancels_the_tasks() {
    let file = program(
        "clean",
        r#"import "std/signal"

fn work() -> Result[(), String] with Clock {
  sleep(Duration.s(30))?
  Ok(())
}

pub fn main() -> Result[(), String] with Stdio, Signal, Clock, Spawn {
  signal.cancel_on_stop()
  let t = spawn work()
  print("ready")
  match t.join() {
    Ok(Err(e)) => print("cleaning up after ${e}")
    _ => print("not cancelled")
  }
  Ok(())
}
"#,
    );
    let (child, out) = start(&["run", file.to_str().unwrap()]);
    send(&child, "INT");
    assert_eq!(
        finish(child, out),
        ("cleaning up after cancelled\n".into(), 130)
    );
}

/// Only std/signal calls the builtins beneath it.
#[test]
fn the_builtins_are_std_signals() {
    let file = program(
        "raw",
        "pub fn main() -> Int with Signal = signal_listen(1)\n",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["check", file.to_str().unwrap()])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains("'signal_listen' is std/signal's"),
        "{err}"
    );
}
