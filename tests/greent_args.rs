//! On greent a task holds no copy of the program's arguments: every task
//! reads the run's (`src/runtime/greent.rs`, `Run::args`). The main task
//! and one it spawns see the same ones.
use std::process::Command;

#[test]
fn a_spawned_task_reads_the_arguments_of_the_run() {
    let dir = std::env::temp_dir().join(format!("ayu-greent-args-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("args.ayu");
    std::fs::write(
        &file,
        r#"fn told() -> String with Env = args().join("+")

fn deeper() -> Result[String, String] with Env, Spawn {
  let t = spawn told()
  Ok("(" + t.join()? + ")")
}

pub fn main() with Stdio, Spawn, Env {
  let t = spawn told()
  match t.join() {
    Ok(s) => print(s),
    Err(e) => print(e),
  }
  let u = spawn deeper()
  match u.join() {
    Ok(Ok(s)) => print(s),
    _ => print("failed"),
  }
  print(args().join(","))
}
"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("run")
        .arg(&file)
        .args(["--", "one", "two", "3"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "one+two+3\n(one+two+3)\none,two,3\n"
    );
}
