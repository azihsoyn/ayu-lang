//! Debug and release runs (SPEC §12.12): the mode changes only what the
//! runtime writes for a person, a failed `assert_eq` and a log line, and
//! never what the program computes.

use ayu::runtime::{TestOptions, run_tests_with};
use std::path::PathBuf;
use std::process::Command;

/// An error whose `Show` leaves out what was found, and whose `Detailed`
/// has it, as `std/json`'s does.
const ERROR: &str = r#"
struct ParseError derives Eq { message: String, found: String }

impl Show for ParseError { fn to_string(self) -> String = self.message }
impl Detailed for ParseError { fn detailed(self) -> String = "${self.message}: ${self.found}" }
impl Hole[LogValue] for ParseError { fn hole(self) -> LogValue = self.to_string().hole() }

fn parse(s: String) -> Result[Int, ParseError] =
  Err(ParseError { message: "expected an Int, found a String", found: "\"${s}\"" })
"#;

/// The failure of each test, in a debug run or a release run.
fn failures(src: &str, debug: bool) -> Vec<String> {
    let wasm = ayu::compile_tests(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    let options = TestOptions {
        debug,
        ..TestOptions::default()
    };
    run_tests_with(&wasm, "", options)
        .into_iter()
        .map(|r| r.failure.unwrap_or_default())
        .collect()
}

#[test]
fn a_failed_assert_eq_shows_the_detailed_text_in_a_debug_run() {
    let src = format!(
        r#"{ERROR}
struct Plain derives Eq, Show {{ n: Int }}

test "the error" {{
  assert_eq(ParseError {{ message: "m", found: "1" }}, ParseError {{ message: "m", found: "2" }})
}}

test "in a Result" {{
  assert_eq(parse("Ayu"), Ok(1))
}}

test "in an Option" {{
  assert_eq(Some(ParseError {{ message: "m", found: "1" }}), None)
}}

test "a type without it" {{
  assert_eq(Plain {{ n: 1 }}, Plain {{ n: 2 }})
}}
"#
    );
    let at = |line: usize, col: usize, name: &str| {
        format!("assertion failed at {line}:{col} in test \"{name}\": ")
    };
    assert_eq!(
        failures(&src, true),
        [
            at(14, 3, "the error") + "left = m: 1, right = m: 2",
            at(18, 3, "in a Result")
                + r#"left = Err(expected an Int, found a String: "Ayu"), right = Ok(1)"#,
            at(22, 3, "in an Option") + "left = Some(m: 1), right = None",
            at(26, 3, "a type without it") + "left = Plain { n: 1 }, right = Plain { n: 2 }",
        ]
    );
    assert_eq!(
        failures(&src, false),
        [
            at(14, 3, "the error") + "left = m, right = m",
            at(18, 3, "in a Result") + "left = Err(expected an Int, found a String), right = Ok(1)",
            at(22, 3, "in an Option") + "left = Some(m), right = None",
            at(26, 3, "a type without it") + "left = Plain { n: 1 }, right = Plain { n: 2 }",
        ]
    );
}

/// The `ayu` command, without the environment that would change its output.
fn ayu() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ayu"));
    cmd.env("AYU_NO_CACHE", "1")
        .env_remove("AYU_MODE")
        .env_remove("AYU_LOG_LEVEL")
        .env_remove("AYU_LOG_FORMAT")
        .env_remove("AYU_ADMIN_PORT")
        .env_remove("OTEL_SERVICE_NAME")
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT");
    cmd
}

fn scratch(name: &str, src: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("ayu-debug-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    (dir, file)
}

/// What `cmd` printed, each log line without its time.
fn output(cmd: &mut Command) -> Vec<String> {
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| match l.strip_prefix("{\"time\":\"") {
            Some(rest) => format!("{{{}", rest.split_once("\",").unwrap().1),
            None => l.to_string(),
        })
        .collect()
}

const LOGS: &str = r#"
pub fn main() with Stdio, Log, Spawn {
  let e = ParseError { message: "expected an Int", found: "\"Ayu\"" }
  log_error(t"could not read: ${e}")
  match parse("Ayu Kawa") {
    Ok(n) => print(n),
    Err(err) => log_warn(t"line ${3}: ${err}"),
  }
  // What the program computes is the same in both modes.
  let m: LogMessage = t"${e}"
  print("${e} | ${m.text} | ${m.attrs}")
  log_info(m)
  let t = spawn in_a_task(7)
  print(t.join().unwrap_or(0))
}

fn in_a_task(n: Int) -> Int with Log {
  let e = ParseError { message: "task ${n}", found: "${n * 2}" }
  log_info(t"${e}")
  n
}
"#;

#[test]
fn a_log_line_has_the_detailed_text_in_a_debug_run() {
    let (dir, file) = scratch("logs", &format!("{ERROR}{LOGS}"));
    let debug = [
        r#"{"level":"error","msg":"could not read: expected an Int: \"Ayu\"","template":"could not read: {e}","e":"expected an Int: \"Ayu\""}"#,
        r#"{"level":"warn","msg":"line 3: expected an Int, found a String: \"Ayu Kawa\"","template":"line {arg0}: {err}","arg0":3,"err":"expected an Int, found a String: \"Ayu Kawa\"","err.trace":["main.ayu:9 parse"],"err.notes":[]}"#,
        r#"expected an Int | expected an Int | "e":"expected an Int""#,
        // A message the program holds is made as it is in a release run.
        r#"{"level":"info","msg":"expected an Int","template":"{e}","e":"expected an Int"}"#,
        r#"{"level":"info","msg":"task 7: 14","template":"{e}","e":"task 7: 14"}"#,
        "7",
    ];
    let release = [
        r#"{"level":"error","msg":"could not read: expected an Int","template":"could not read: {e}","e":"expected an Int"}"#,
        r#"{"level":"warn","msg":"line 3: expected an Int, found a String","template":"line {arg0}: {err}","arg0":3,"err":"expected an Int, found a String","err.trace":["main.ayu:9 parse"],"err.notes":[]}"#,
        r#"expected an Int | expected an Int | "e":"expected an Int""#,
        r#"{"level":"info","msg":"expected an Int","template":"{e}","e":"expected an Int"}"#,
        r#"{"level":"info","msg":"task 7","template":"{e}","e":"task 7"}"#,
        "7",
    ];
    // `ayu run` is a debug run unless `--release` or `AYU_MODE` says. The
    // program has a task, so it runs on greent unless `AYU_RUNTIME` says
    // otherwise: there too, every task's instance is in the run's mode.
    for runtime in ["greent", "threads"] {
        let ayu = || {
            let mut cmd = ayu();
            cmd.env("AYU_RUNTIME", runtime);
            cmd
        };
        assert_eq!(output(ayu().arg("run").arg(&file)), debug, "{runtime}");
        assert_eq!(
            output(ayu().args(["run", "--release"]).arg(&file)),
            release,
            "{runtime}"
        );
        assert_eq!(
            output(ayu().arg("run").arg(&file).env("AYU_MODE", "release")),
            release,
            "{runtime}"
        );
        assert_eq!(
            output(
                ayu()
                    .args(["run", "--debug"])
                    .arg(&file)
                    .env("AYU_MODE", "Release")
            ),
            debug,
            "{runtime}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_module_serves_both_modes() {
    let with = ayu::compile(&format!("{ERROR}{LOGS}")).unwrap();
    let exports = |wasm: &[u8]| -> Vec<String> {
        wasmparser::Parser::new(0)
            .parse_all(wasm)
            .filter_map(|p| match p {
                Ok(wasmparser::Payload::ExportSection(r)) => Some(
                    r.into_iter()
                        .map(|e| e.unwrap().name.to_string())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect()
    };
    assert!(exports(&with).contains(&"ayu_debug".to_string()));
    // A program that writes no `Detailed` value has no switch: nothing in
    // its code tests the mode.
    let without = ayu::compile(&format!(
        "{ERROR}pub fn main() with Log {{ log_info(t\"${{1}}\") }}\n"
    ))
    .unwrap();
    assert!(!exports(&without).contains(&"ayu_debug".to_string()));
}

#[test]
fn a_replay_runs_in_the_mode_of_the_recorded_run() {
    let (dir, file) = scratch("replay", &format!("{ERROR}{LOGS}"));
    let rec = dir.join("run.ayurec");
    let recorded = output(
        ayu()
            .arg("run")
            .arg(&file)
            .arg(format!("--record={}", rec.display())),
    );
    assert!(recorded[0].contains(r#"Int: \"Ayu\""#), "{recorded:?}");
    // Asked for the other mode, it still replays the recording exactly.
    for mode in ["release", "debug"] {
        let replayed = output(ayu().arg("replay").arg(&rec).env("AYU_MODE", mode));
        assert_eq!(replayed, recorded);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_secret_stays_hidden_in_a_debug_run() {
    // A `Secret` has neither `Show` nor `Detailed`, and nothing derives
    // `Detailed`: a type that holds one says what it wants in its own
    // `detailed()`, and takes the secret out only with `expose()`.
    let src = r#"
struct Login { name: String, password: Secret[String] }
impl Eq for Login { fn eq(self, other: Login) -> Bool = self.name == other.name }
impl Show for Login { fn to_string(self) -> String = "a login" }
impl Detailed for Login { fn detailed(self) -> String = "a login of ${self.name}" }
impl Hole[LogValue] for Login { fn hole(self) -> LogValue = self.to_string().hole() }

fn sign_in(name: String) -> Result[Int, Login] = Err(Login { name: name, password: Secret.new("hunter2") })

test "a login" {
  assert_eq(sign_in("ayu"), sign_in("kawa"))
}
"#;
    let failure = &failures(src, true)[0];
    assert!(
        failure.ends_with("left = Err(a login of ayu), right = Err(a login of kawa)"),
        "{failure}"
    );
    assert!(!failure.contains("hunter2"));
    // Logging the secret itself, or deriving `Detailed`, is refused in either
    // mode: the mode is not known when the program is compiled.
    let logged =
        ayu::compile("pub fn main() with Log { let s = Secret.new(\"pw\"); log_error(t\"${s}\") }")
            .unwrap_err()
            .to_string();
    assert!(logged.contains("a Secret is never shown"), "{logged}");
    let derived = ayu::compile("struct Login derives Detailed { password: Secret[String] }")
        .unwrap_err()
        .to_string();
    assert!(derived.contains("cannot derive 'Detailed'"), "{derived}");
}

#[test]
fn a_program_with_its_own_trait_of_the_name_keeps_it() {
    let src = r#"
trait Detailed { fn detailed(self) -> Int }
struct E { n: Int }
impl Detailed for E { fn detailed(self) -> Int = self.n }
impl Hole[LogValue] for E { fn hole(self) -> LogValue = "e".hole() }
pub fn main() with Log, Stdio {
  let e = E { n: 3 }
  log_info(t"${e}")
  print(e.detailed())
}
"#;
    let (dir, file) = scratch("own", src);
    assert_eq!(
        output(ayu().arg("run").arg(&file)),
        [
            r#"{"level":"info","msg":"e","template":"{e}","e":"e"}"#,
            "3"
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_mode_is_the_hosts_not_the_modules() {
    let (dir, file) = scratch("build", "pub fn main() with Stdio { print(1) }\n");
    let out = ayu()
        .arg("build")
        .arg(&file)
        .arg("--debug")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--debug and --release go with --exe"),
        "{out:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
