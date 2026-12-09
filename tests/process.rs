//! `Process` and `[process]` (SPEC §6.1, §12.5): running other programs
//! through `std/process`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A project of its own: `ayu.toml` with `manifest` after its package and
/// standards, and `main.ayu`.
fn project(name: &str, manifest: &str, main: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-process-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        format!("[package]\nayu = \"0.1\"\n[standards]\notel = \"1.45\"\n{manifest}"),
    )
    .unwrap();
    std::fs::write(dir.join("main.ayu"), main).unwrap();
    dir
}

fn ayu(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(dir)
        .args(args)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

const MAIN: &str = r#"import "std/process"

pub fn main() -> Result[(), String] with Stdio, Process {
  let out = process.run(process.Command.new("sh", ["-c", "echo [$SECRET][$GIVEN]; echo oops >&2; exit 3"]).env("GIVEN", "yes"))?
  print("${out.status} ${out.stdout_text().unwrap_or("?")}${out.stderr_text().unwrap_or("?")}")
  let cat = process.run(process.Command.new("cat", []).stdin("fed\n".to_bytes()))?
  print("cat ${cat.stdout_text().unwrap_or("?")}")
  match process.run(process.Command.new("curl", [])) {
    Ok(_) => print("curl ran")
    Err(e) => print(e)
  }
  Ok(())
}
"#;

/// A program `[process]` lists runs as itself, with only the variables it
/// is given; one it does not list fails; and a recording replays without
/// running anything.
#[test]
fn listed_programs_run_with_a_small_environment() {
    let dir = project("run", "[process]\nrun = [\"sh\", \"cat\"]\n", MAIN);
    let (ok, out, err) = ayu(&dir, &["run", "main.ayu"], &[("SECRET", "leaked")]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "3 [][yes]\noops\n\ncat fed\n\n[process] in ayu.toml does not list \"curl\": add it to run\n"
    );
    let (ok, _, err) = ayu(&dir, &["run", "--record=p.ayurec", "main.ayu"], &[]);
    assert!(ok, "{err}");
    let (ok, replayed, err) = ayu(&dir, &["replay", "p.ayurec"], &[("PATH", "/nonexistent")]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(replayed, out);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without `[process]`, nothing runs; a pattern in it is an error; and only
/// std/process calls the builtin beneath it.
#[test]
fn without_the_list_nothing_runs() {
    let dir = project("none", "", MAIN);
    let (ok, _, err) = ayu(&dir, &["run", "main.ayu"], &[]);
    assert!(!ok);
    assert!(
        err.contains("this program runs no other programs: ayu.toml has no [process]; add [process] with run = [\"sh\"]"),
        "{err}"
    );
    let dir = project("pattern", "[process]\nrun = [\"*\"]\n", MAIN);
    let (ok, _, err) = ayu(&dir, &["run", "main.ayu"], &[]);
    assert!(!ok && err.contains("\"*\" is a pattern"), "{err}");
    let dir = project(
        "raw",
        "[process]\nrun = [\"sh\"]\n",
        "pub fn main() -> Int with Process = process_run(Bytes.new())\n",
    );
    let (ok, _, err) = ayu(&dir, &["run", "main.ayu"], &[]);
    assert!(
        !ok && err.contains("'process_run' is std/process's"),
        "{err}"
    );
}

/// A cancelled task ends the program it runs, and gets `cancelled`.
#[test]
fn cancelling_a_task_ends_its_child() {
    let dir = project(
        "cancel",
        "[process]\nrun = [\"sh\"]\n",
        r#"import "std/process"

fn slow() -> Result[process.Output, String] with Process =
  process.run(process.Command.new("sh", ["-c", "sleep 30"]))

pub fn main() with Stdio, Process, Spawn, Clock {
  let task = spawn slow()
  let _ = sleep(Duration.ms(200))
  task.cancel()
  match task.join() {
    Ok(Err(e)) => print(e)
    _ => print("not cancelled")
  }
}
"#,
    );
    let started = std::time::Instant::now();
    let (ok, out, err) = ayu(&dir, &["run", "main.ayu"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "cancelled\n");
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    let _ = std::fs::remove_dir_all(&dir);
}
