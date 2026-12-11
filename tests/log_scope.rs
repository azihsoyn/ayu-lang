// Where logs are written (SPEC §6.1): any function may log, and a line is
// written only under a function that says `Log`, at its level or above.
use std::process::Command;

/// The messages the program logs, in order, with `AYU_LOG_LEVEL` at `host`.
fn logged(src: &str, host: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!(
        "ayu-log-scope-{}-{}",
        std::process::id(),
        src.len()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("run")
        .arg(&file)
        .env("AYU_LOG_LEVEL", host)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| match l.split_once("\"msg\":\"") {
            Some((_, rest)) => rest.split('"').next().unwrap().to_string(),
            None => l.to_string(),
        })
        .collect()
}

fn check_error(src: &str) -> String {
    match ayu::compile(src) {
        Ok(_) => panic!("compiled"),
        Err(e) => e.to_string(),
    }
}

const NOISY: &str = "
fn noisy(who: String) {
  log_debug(t\"${who} debug\")
  log_info(t\"${who} info\")
  log_warn(t\"${who} warn\")
  log_error(t\"${who} error\")
}
";

#[test]
fn a_library_logs_without_the_capability_and_is_written_under_log() {
    let src = format!("{NOISY}pub fn main() with Log {{ noisy(\"lib\") }}");
    assert_eq!(
        logged(&src, "debug"),
        ["lib debug", "lib info", "lib warn", "lib error"]
    );
}

#[test]
fn without_log_nothing_is_written() {
    let src = format!("{NOISY}pub fn main() with Stdio {{ noisy(\"lib\"); print(\"done\") }}");
    assert_eq!(logged(&src, "debug"), ["done"]);
}

#[test]
fn a_level_narrows_the_calls_below_it() {
    let src = format!(
        "{NOISY}
fn quiet() with Log[Error] {{ noisy(\"quiet\") }}
pub fn main() with Log {{ quiet(); noisy(\"main\") }}"
    );
    assert_eq!(
        logged(&src, "debug"),
        [
            "quiet error",
            "main debug",
            "main info",
            "main warn",
            "main error"
        ]
    );
}

#[test]
fn an_inner_log_never_widens_its_caller() {
    let src = format!(
        "{NOISY}
fn loud() with Log {{ noisy(\"loud\") }}
fn wrapper() with Log[Warn] {{ loud() }}
pub fn main() with Log {{ wrapper() }}"
    );
    assert_eq!(logged(&src, "debug"), ["loud warn", "loud error"]);
}

#[test]
fn the_host_level_narrows_too() {
    let src = format!("{NOISY}pub fn main() with Log {{ noisy(\"lib\") }}");
    assert_eq!(logged(&src, "warn"), ["lib warn", "lib error"]);
    let src = format!("{NOISY}pub fn main() with Log[Error] {{ noisy(\"lib\") }}");
    assert_eq!(logged(&src, "debug"), ["lib error"]);
}

#[test]
fn early_returns_put_the_level_back() {
    let src = format!(
        "{NOISY}
fn quiet(n: Int) -> Int with Log[Error] {{
  if n > 0 {{ return n }}
  noisy(\"never\")
  0
}}
pub fn main() with Log {{ let _ = quiet(1); noisy(\"after\") }}"
    );
    assert_eq!(
        logged(&src, "debug"),
        ["after debug", "after info", "after warn", "after error"]
    );
}

#[test]
fn a_spawned_task_logs_as_its_spawner() {
    let src = "
fn work(n: Int) -> Int { log_info(t\"info ${n}\"); log_warn(t\"warn ${n}\"); n }
fn quiet() -> Int with Spawn, Log[Warn] {
  school { let t = spawn work(1); t.join().unwrap_or(-1) }
}
pub fn main() with Spawn, Log {
  let a = school { let t = spawn work(0); t.join().unwrap_or(-1) }
  let b = quiet()
  log_info(t\"done ${a} ${b}\")
}";
    assert_eq!(
        logged(src, "debug"),
        ["info 0", "warn 0", "warn 1", "done 0 1"]
    );
}

#[test]
fn only_log_takes_a_level() {
    assert!(
        check_error("fn f() with Stdio[Warn] {}")
            .contains("'Stdio' takes no argument: only `Log` does"),
    );
    assert!(
        check_error("fn f() with Log[Loud] {}")
            .contains("'Loud' is not a level of `Log`: write Debug, Info, Warn or Error"),
    );
}

#[test]
fn log_is_never_an_unused_capability() {
    let src = format!(
        "{NOISY}fn quiet() with Log[Error] {{ noisy(\"q\") }}\npub fn main() with Log {{ quiet() }}\n"
    );
    let dir = std::env::temp_dir().join(format!("ayu-log-lint-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ayu"), src).unwrap();
    let rules: Vec<&str> = ayu::lint::lint(&dir)
        .unwrap()
        .iter()
        .map(|f| f.rule.name)
        .collect();
    assert!(!rules.contains(&"unused_capability"), "{rules:?}");
}
