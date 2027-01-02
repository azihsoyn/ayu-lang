//! What a program prints is written once. A run that writes it as it is
//! printed (`ayu run`, an executable) keeps none of it: it used to keep every
//! line until the run ended, so a program that prints for as long as it runs,
//! as a server does, grew without end, and a filter that wrote 20 MB held 20
//! MB more.

use ayu::runtime::{RunOptions, Value, run_with};
use std::path::PathBuf;
use std::process::Command;

/// A directory of this test's own, empty.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-printed-once-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// What `ayu run` of `src` writes on standard output and on standard error,
/// with `runtime` as `AYU_RUNTIME` if given.
fn ran(name: &str, src: &str, runtime: Option<&str>) -> (String, String) {
    let dir = scratch(name);
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_ayu"));
    command
        .arg("run")
        .arg(&file)
        .env("AYU_HOME", dir.join("home"))
        .env("AYU_NO_CACHE", "1")
        .env_remove("AYU_RUNTIME");
    if let Some(runtime) = runtime {
        command.env("AYU_RUNTIME", runtime);
    }
    let out = command.output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

const PRINTS: &str = r#"
pub fn main() with Stdio {
  print("(a line of tests/printed_once.rs)")
  print("")
  print(7)
  print("é鮎 \"quoted\"")
}
"#;

/// The failure this is about: a process that writes its lines and also
/// keeps them all.
#[test]
fn a_run_that_writes_what_it_prints_keeps_none_of_it() {
    let wasm = ayu::compile(PRINTS).unwrap();
    let run = |echo: bool| {
        let options = RunOptions {
            echo,
            ..RunOptions::default()
        };
        run_with(&wasm, "main", &[], options).unwrap().1.output
    };
    // Not written: kept, for whoever runs the program to read.
    assert_eq!(
        run(false),
        [
            Value::Str("(a line of tests/printed_once.rs)".into()),
            Value::Str(String::new()),
            Value::Int(7),
            Value::Str("é鮎 \"quoted\"".into()),
        ]
    );
    // Written (this test's output has the four lines): not kept.
    assert!(run(true).is_empty());
}

/// The text is written as it is, a line each, the numbers and the empty
/// line too, and what goes to standard error goes there.
#[test]
fn what_is_printed_is_written_as_it_is() {
    let src = r#"
pub fn main() with Stdio {
  print("first")
  print("")
  print(7)
  eprint("to standard error")
  print("é鮎 \"quoted\" \\ and a tab\there")
  print("two\nlines")
}
"#;
    let (out, err) = ran("as-it-is", src, None);
    assert_eq!(
        out,
        "first\n\n7\né鮎 \"quoted\" \\ and a tab\there\ntwo\nlines\n"
    );
    assert_eq!(err, "to standard error\n");
}

/// Tasks that print at once: every line arrives whole, never one inside
/// another (as the lines of threads that share a C `FILE` without a lock, or
/// of processes that share a pipe, can be). On greent and with a thread a
/// task.
#[test]
fn the_lines_of_tasks_are_never_mixed() {
    let src = r#"
fn say(k: Int) -> Int with Stdio {
  let line = "task ${k} ".repeat(400)
  for _ in 0..50 {
    print(line)
  }
  k
}

pub fn main() with Stdio, Spawn {
  var tasks: Array[Task[Int]] = []
  for k in 0..8 {
    tasks = tasks.push(spawn say(k))
  }
  for t in tasks {
    match t.join() {
      Ok(_) => {}
      Err(e) => print(e),
    }
  }
}
"#;
    for runtime in [None, Some("threads")] {
        let (out, _) = ran(
            &format!("tasks-{}", runtime.unwrap_or("greent")),
            src,
            runtime,
        );
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 8 * 50, "{runtime:?}");
        for k in 0..8 {
            let whole = format!("task {k} ").repeat(400);
            assert_eq!(
                lines.iter().filter(|l| **l == whole).count(),
                50,
                "{runtime:?}: task {k}"
            );
        }
    }
}
