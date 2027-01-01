//! `ayu build`, `ayu run`, `ayu test`, `ayu bench` and `ayu replay --against` with `--selfhost` (SPEC §14, step 15): a module built by the
//! compiler written in Ayu runs as the one this compiler builds does, and
//! the host holds it to the same limits.

use greent_wasmtime::wasmtime;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A project in a directory of its own, removed when dropped.
struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Where the Ayu compiler is built, once for these tests.
fn home() -> PathBuf {
    // (Kept between runs: its directories are by what they hold.)
    std::env::temp_dir().join("ayu-selfhost-home")
}

impl Project {
    fn new(name: &str, toml: &str, main: &str) -> Project {
        let dir =
            std::env::temp_dir().join(format!("ayu-selfhost-build-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/a.txt"), "a").unwrap();
        std::fs::write(dir.join("secret.txt"), "secret").unwrap();
        std::fs::write(dir.join("ayu.toml"), toml).unwrap();
        std::fs::write(dir.join("main.ayu"), main).unwrap();
        Project(dir)
    }

    /// Runs `ayu <args>` here: (success, stdout, stderr).
    fn ayu(&self, args: &[&str]) -> (bool, String, String) {
        self.ayu_with(args, &[])
    }

    /// The same with the variables `envs` set.
    fn ayu_with(&self, args: &[&str], envs: &[(&str, &str)]) -> (bool, String, String) {
        // (The first build builds the compiler: one at a time.)
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .current_dir(&self.0)
            .env("AYU_HOME", home())
            .env("AYU_NO_CACHE", "1")
            .env_remove("AYU_ADMIN_PORT")
            .env_remove("AYU_RUNTIME")
            .env_remove("AYU_RECORD_KEY_FILE")
            .env_remove("AYU_RECORD_REDACT")
            .envs(envs.iter().copied())
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// Builds `main.ayu` with `flags` and runs the module: what the run
    /// gives.
    fn built_and_run(&self, flags: &[&str], wasm: &str) -> (bool, String, String) {
        let mut build = vec!["build", "main.ayu", "-o", wasm];
        build.extend(flags);
        let (ok, _, err) = self.ayu(&build);
        assert!(ok, "ayu {build:?}: {err}");
        self.ayu(&["run", &format!("--built={wasm}"), "main.ayu"])
    }
}

const MANIFEST: &str = "[package]\nname = \"selfhosted\"\nayu = \"0.1\"\n";

/// What a run gives: whether it ended well, and what it printed.
fn said(r: (bool, String, String)) -> (bool, String) {
    (r.0, r.1)
}

/// The two modules print the same, and end with the same status.
#[test]
fn runs_as_this_compilers_module_does() {
    let p = Project::new(
        "runs",
        MANIFEST,
        "fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }\n\npub fn main() -> Int with Stdio {\n  let xs = [3, 1, 2].sort_by(fn(a: Int, b: Int) -> Int { a - b })\n  print(\"${fib(20)} ${xs}\")\n  print(\"${\"a,b\".split(\",\").len()}\")\n  7\n}\n",
    );
    let ours = p.built_and_run(&["--selfhost"], "self.wasm");
    let rust = p.built_and_run(&[], "rust.wasm");
    assert_eq!(said(ours.clone()), said(rust), "{}", ours.2);
    assert!(ours.1.contains("6765 [1, 2, 3]"), "{}", ours.1);
}

/// The compiler written in Ayu makes stage 1 of std/json check escapes as
/// this one's does: `json.read` refuses a bad escape, or half a surrogate
/// pair, in a value it skips, as `json.parse` does, wherever in a 64-byte
/// block it is; and takes a pair and JSON's own escapes.
#[test]
fn checks_a_skipped_strings_escapes_as_this_compilers_module_does() {
    let main = r#"import "std/json"

struct T derives Json {
  id: Int
}

fn text(v: String, off: Int) -> String = "{\"id\":1,\"x\":[\"" + "p".repeat(200) + "\"," + " ".repeat(off) + "\"" + v + "\"]}" + " ".repeat(8000)

pub fn main() -> Int with Stdio {
  var same = 0
  var taken = 0
  for v in ["\\x", "a\\u12G4", "\\ud800", "\\udc00", "\\ud83d\\ude00", "\\ud800\\u0041", "\\n\\t\\/\\\\\\\"", "\\u00e9\\uABCD", "\\ud83dx\\ude00", "\\\\\\x"] {
    for off in 0..70 {
      let t = text(v, off)
      let r: Result[T, json.Error] = json.read(t)
      if r.is_ok() == json.parse(t).is_ok() {
        same = same + 1
      }
      if r.is_ok() {
        taken = taken + 1
      }
    }
  }
  print("${same} ${taken}")
  0
}
"#;
    let p = Project::new("escapes", MANIFEST, main);
    let ours = p.built_and_run(&["--selfhost"], "self.wasm");
    let rust = p.built_and_run(&[], "rust.wasm");
    assert_eq!(said(ours.clone()), said(rust), "{}", ours.2);
    // Ten strings at 70 places each; three of them are JSON.
    assert_eq!(ours.1, "700 210\n", "{}", ours.2);
}

/// Trees made and let go of in a loop are made in regions
/// (`src/region.rs`): small ones, which the site then goes without for a
/// while, and ones past what a region must make to be worth it. What lives
/// on past them is still there.
#[test]
fn runs_regions_as_this_compilers_module_does() {
    let main = "enum Tree {\n  Leaf\n  Node(Tree, Tree)\n}\n\nfn make(depth: Int) -> Tree = if depth == 0 { Leaf } else { Node(make(depth - 1), make(depth - 1)) }\n\nfn count(t: Tree) -> Int = match t {\n  Leaf => 1,\n  Node(l, r) => 1 + count(l) + count(r),\n}\n\npub fn main() -> Int with Stdio {\n  let kept = make(10)\n  var total = 0\n  var depth = 2\n  while depth <= 14 {\n    var i = 0\n    while i < 70 {\n      total = total + count(make(depth))\n      i = i + 1\n    }\n    depth = depth + 4\n  }\n  print(\"${total} ${count(kept)}\")\n  0\n}\n";
    let p = Project::new("regions", MANIFEST, main);
    let ours = p.built_and_run(&["--selfhost"], "self.wasm");
    let rust = p.built_and_run(&[], "rust.wasm");
    assert_eq!(said(ours.clone()), said(rust), "{}", ours.2);
    // 70 * (7 + 127 + 2047 + 32767) and 2047.
    assert_eq!(ours.1, "2446360 2047\n", "{}", ours.2);
    // (`i32.const 65536`: what a region must make to be worth it.)
    let module = std::fs::read(p.0.join("self.wasm")).unwrap();
    assert!(
        module.windows(4).any(|w| w == [0x41, 0x80, 0x80, 0x04]),
        "the module has no regions"
    );
}

/// A `main` that returns an `Int` that is not a status fails as it does
/// with this compiler's module: how `main` ends is in the module.
#[test]
fn says_how_main_ends() {
    let p = Project::new("ends", MANIFEST, "pub fn main() -> Int = 300\n");
    let (ok, _, err) = p.built_and_run(&["--selfhost"], "self.wasm");
    assert!(!ok);
    assert!(
        err.contains("main returned 300, which is not an exit status"),
        "{err}"
    );
}

/// A `main` that returns a `Result` ends with status 1 and its error, as
/// the Ayu compiler said (`--ends`): `ayu` does not check the program again
/// for it.
#[test]
fn says_a_result_main_ends_with_its_error() {
    let main = "pub fn main() -> Result[(), String] with Stdio {\n  print(\"before\")\n  Err(\"no luck\")\n}\n";
    let p = Project::new("result", MANIFEST, main);
    let (ok, out, err) = p.built_and_run(&["--selfhost"], "self.wasm");
    assert!(!ok);
    assert_eq!(out, "before\n");
    assert!(err.contains("no luck"), "{err}");
}

/// The host holds the module to the `[fs]` of the program's `ayu.toml`.
#[test]
fn is_held_to_the_programs_limits() {
    let toml = format!("{MANIFEST}\n[fs]\nread = [\"data\"]\n");
    let main = "fn show(r: Result[String, String]) -> String = match r {\n  Ok(s) => \"ok ${s}\",\n  Err(e) => e,\n}\n\npub fn main() with Stdio, Fs {\n  print(show(read_file(\"data/a.txt\")))\n  print(show(read_file(\"secret.txt\")))\n}\n";
    let p = Project::new("limits", &toml, main);
    let (ok, out, err) = p.built_and_run(&["--selfhost"], "self.wasm");
    assert!(ok, "{err}");
    assert_eq!(out, "ok a\nsecret.txt is outside [fs] read (data)\n");
}

/// `ayu run --selfhost` runs the module the Ayu compiler builds, with the
/// program's arguments and its limits, as `ayu build --selfhost` and a run
/// of that would; and says which of `run`'s flags it does not take.
#[test]
fn runs_with_ayu_run() {
    let toml = format!("{MANIFEST}\n[fs]\nread = [\"data\"]\n");
    let main = "pub fn main() -> Int with Stdio, Fs, Env {\n  print(\"${args()} ${read_file(\"secret.txt\").is_err()}\")\n  3\n}\n";
    let p = Project::new("run", &toml, main);
    let ours = p.ayu(&["run", "--selfhost", "main.ayu", "--", "x", "y"]);
    let rust = p.ayu(&["run", "main.ayu", "--", "x", "y"]);
    assert_eq!(said(ours.clone()), said(rust), "{}", ours.2);
    assert_eq!(ours.1, "[\"x\", \"y\"] true\n", "{}", ours.2);
    for flag in ["--sample", "--counts"] {
        let (ok, _, err) = p.ayu(&["run", "--selfhost", flag, "main.ayu"]);
        assert!(!ok);
        assert!(
            err.contains("--selfhost runs the program as"),
            "{flag}: {err}"
        );
    }
}

/// `ayu test --selfhost` runs the tests the Ayu compiler builds: those that
/// pass and those that fail, cases and tasks too, as `ayu test` says of the
/// ones this compiler builds.
#[test]
fn runs_the_tests_with_ayu_test() {
    let main = "fn double(n: Int) -> Int = n * 2\n\npub fn main() with Stdio {\n  print(\"${double(2)}\")\n}\n\ntest \"doubles\" {\n  assert_eq(double(3), 6)\n}\n\ntest \"is wrong\" {\n  assert_eq(double(3), 7)\n}\n\ntest \"by cases\" {\n  each case {\n    run case(2)\n  }\n  case \"two\" (n: Int) {\n    assert_eq(double(n), 4)\n  }\n}\n\ntest \"in a task\" with Spawn {\n  let t = spawn double(5)\n  assert_eq(t.join().unwrap_or(0), 10)\n}\n";
    let p = Project::new("tests", MANIFEST, main);
    let summary = |out: &str| {
        let mut lines: Vec<String> = out
            .lines()
            .filter(|l| l.starts_with("ok") || l.starts_with("FAIL") || l.contains("passed"))
            .map(|l| l.split(" (").next().unwrap_or(l).to_string())
            .collect();
        lines.sort();
        lines
    };
    let ours = p.ayu(&["test", "--selfhost", "main.ayu"]);
    let rust = p.ayu(&["test", "main.ayu"]);
    assert!(!ours.0 && !rust.0, "{}", ours.2);
    assert_eq!(summary(&ours.1), summary(&rust.1), "{}\n{}", ours.1, ours.2);
    assert!(ours.1.contains("3 passed, 1 failed"), "{}", ours.1);
    let (ok, _, err) = p.ayu(&["test", "--selfhost", "--mutate", "main.ayu"]);
    assert!(!ok);
    assert!(err.contains("without --selfhost"), "{err}");
}

/// `ayu run --selfhost --record` records the run of the Ayu compiler's
/// module, and `ayu replay` runs it again. What the program makes a `Secret`
/// is kept out of the recording, as a fingerprint, and a replay stops there.
#[test]
fn records_with_ayu_run_and_seals_secrets() {
    let main = "fn key() -> Secret[String] with Env = Secret.new(env_var(\"API_KEY\").unwrap_or(\"\"))\n\npub fn main() with Stdio, Env {\n  let k = key()\n  let region = env_var(\"REGION\").unwrap_or(\"none\")\n  print(\"region ${region}, key of ${k.expose().len()} chars\")\n}\n";
    let p = Project::new("record", MANIFEST, main);
    let envs = [("API_KEY", "made-up-key-1234"), ("REGION", "tokyo")];
    let (ok, out, err) = p.ayu_with(
        &["run", "--selfhost", "main.ayu", "--record=run.ayurec"],
        &envs,
    );
    assert!(ok, "{err}");
    assert!(out.starts_with("region tokyo, key of 16 chars\n"), "{out}");
    let recording = std::fs::read_to_string(p.0.join("run.ayurec")).unwrap();
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    assert!(!recording.contains(&hex("made-up-key")), "{recording}");
    assert!(!recording.contains("made-up-key"), "{recording}");
    assert!(recording.contains(&hex("tokyo")), "{recording}");
    assert!(recording.contains(&hex("ayu:sealed")), "{recording}");
    // The recording holds the module: a replay needs no --selfhost.
    let (ok, _, err) = p.ayu(&["replay", "run.ayurec"]);
    assert!(!ok);
    assert!(
        err.contains(
            "env.lookup(\"API_KEY\") in task 0 read a value that was sealed in the recording"
        ),
        "{err}"
    );
    let (ok, out, err) = p.ayu(&["replay", "run.ayurec", "--override", "env.lookup#1=other"]);
    assert!(ok, "{err}");
    assert!(out.contains("region tokyo, key of 5 chars"), "{out}");
}

/// `ayu replay --against <program> --selfhost` replays a recording on the
/// program the Ayu compiler builds: the same program ends as recorded, and
/// a changed one is reported, with exit status 1.
#[test]
fn replays_a_recording_against_what_it_builds() {
    let main = "pub fn main() with Stdio, Env {\n  print(\"region ${env_var(\"REGION\").unwrap_or(\"none\")}\")\n}\n";
    let p = Project::new("against", MANIFEST, main);
    let (ok, out, err) = p.ayu_with(
        &["run", "main.ayu", "--record=run.ayurec"],
        &[("REGION", "tokyo")],
    );
    assert!(ok, "{err}");
    assert_eq!(out, "region tokyo\n");
    let against = [
        "replay",
        "run.ayurec",
        "--against",
        "main.ayu",
        "--selfhost",
    ];
    let (ok, out, err) = p.ayu(&against);
    assert!(ok, "{out}{err}");
    assert!(out.contains("region tokyo"), "{out}");
    std::fs::write(p.0.join("main.ayu"), main.replace("region ", "area ")).unwrap();
    let (ok, out, err) = p.ayu(&against);
    assert!(!ok, "{out}{err}");
    assert!(out.contains("area tokyo"), "{out}");
    // Only with --against.
    let (ok, _, err) = p.ayu(&[
        "replay",
        "run.ayurec",
        "--override",
        "env.lookup#1=x",
        "--selfhost",
    ]);
    assert!(!ok);
    assert!(
        err.contains("--selfhost builds the program --against names"),
        "{err}"
    );
}

/// `ayu bench --selfhost` measures the benches the Ayu compiler builds, and
/// with `--compare` measures them in turn with those this compiler built.
#[test]
fn measures_the_benches_with_ayu_bench() {
    let main = "fn build(n: Int) -> List[Int] {\n  var xs: List[Int] = Nil\n  for i in 0..n {\n    xs = Cons(i, xs)\n  }\n  xs\n}\n\npub fn main() -> Int = build(3).len()\n\nbench \"builds\" {\n  measure { build(100) }\n}\n\nbench \"walks\" {\n  let xs = build(1000)\n  measure { xs.len() }\n}\n";
    let p = Project::new("bench", MANIFEST, main);
    let quick = ["--time", "20", "--samples", "2"];
    let mut args = vec!["bench", "--selfhost", "main.ayu", "--json"];
    args.extend(quick);
    let (ok, out, err) = p.ayu(&args);
    assert!(ok, "{err}");
    let names: Vec<&str> = out
        .lines()
        .filter_map(|l| l.split("\"name\":\"").nth(1))
        .filter_map(|l| l.split('"').next())
        .collect();
    assert_eq!(names, ["builds", "walks"], "{out}");
    let mut save = vec!["bench", "main.ayu", "--save", "rust"];
    save.extend(quick);
    let (ok, _, err) = p.ayu(&save);
    assert!(ok, "{err}");
    let mut compare = vec!["bench", "--selfhost", "main.ayu", "--compare", "rust"];
    compare.extend(quick);
    let (ok, out, err) = p.ayu(&compare);
    assert!(ok, "{err}");
    assert!(out.contains("builds") && out.contains("walks"), "{out}");
}

/// A struct built of a variable's own fields takes its memory: a thousand
/// steps make no more objects than the start does.
#[test]
fn makes_no_object_for_a_field_that_is_assigned() {
    let main = "struct Scan {\n  text: Array[Int]\n  at: Int\n}\n\nfn step(s: Scan) -> Scan = Scan { text: s.text, at: s.at + s.text.at(0) }\n\nfn run(n: Int) -> Int {\n  var s = Scan { text: [1], at: 0 }\n  for i in 0..n {\n    s.at += i\n    s = step(s)\n  }\n  s.at\n}\n\npub fn main() -> Int = run(3)\n\nbench \"none\" {\n  measure { run(0) }\n}\n\nbench \"steps\" {\n  measure { run(1000) }\n}\n";
    let p = Project::new("shells", MANIFEST, main);
    let args = ["bench", "--selfhost", "main.ayu", "--json"];
    let (ok, out, err) = p.ayu(&[&args[..], &["--time", "20", "--samples", "2"]].concat());
    assert!(ok, "{err}");
    let objects: Vec<&str> = out
        .lines()
        .filter_map(|l| l.split("\"objects\":").nth(1))
        .filter_map(|l| l.split([',', '}']).next())
        .collect();
    assert_eq!(objects.len(), 2, "{out}");
    assert_eq!(objects[0], objects[1], "{out}");
}

const VERIFIED: &str = r#"// The same check twice in a function: the verifier proves one of them, which
// is first in one function and last in the other.
fn first(a: Int, b: Int) -> Int
  requires 0 <= a
{
  let x = a
  assert(x >= 0)
  let y = {
    let x = b
    assert(x >= 0)
    x
  }
  x + y
}

fn last(a: Int, b: Int) -> Int
  requires 0 <= a
{
  let y = {
    let x = b
    assert(x >= 0)
    x
  }
  let x = a
  assert(x >= 0)
  x + y
}

pub fn main() -> Int with Stdio, Env {
  let b = if args().len() > 0 { -1 } else { 3 }
  print("${first(5, 3)} ${last(5, 3)}")
  if args().contains("last") { print("${last(5, b)}") } else { print("${first(5, b)}") }
  0
}
"#;

/// `--verify`: this compiler's verifier proves checks of the program's own,
/// and the Ayu compiler leaves those out and no other. Of two checks with
/// the same text in a function, the one not proved fails as it does in this
/// compiler's module, whichever comes first.
#[test]
fn leaves_out_what_the_verifier_proves() {
    let p = Project::new("verify", MANIFEST, VERIFIED);
    let (ok, _, err) = p.ayu(&[
        "build",
        "main.ayu",
        "--selfhost",
        "--verify",
        "-o",
        "self.wasm",
    ]);
    assert!(ok, "{err}");
    assert!(err.contains("verify: 4 of 6 contract check(s)"), "{err}");
    let (ok, _, err) = p.ayu(&["build", "main.ayu", "--verify", "-o", "rust.wasm"]);
    assert!(ok, "{err}");
    let (ok, _, err) = p.ayu(&["build", "main.ayu", "--selfhost", "-o", "plain.wasm"]);
    assert!(ok, "{err}");
    for (which, line) in [("first", 10), ("last", 21)] {
        let ours = p.ayu(&["run", "--built=self.wasm", "main.ayu", "--", which]);
        let rust = p.ayu(&["run", "--built=rust.wasm", "main.ayu", "--", which]);
        assert_eq!(
            said(ours.clone()),
            said(rust.clone()),
            "{which}: {}",
            ours.2
        );
        assert!(!ours.0, "{which}");
        assert!(
            ours.2
                .contains(&format!("assertion failed at {line}:5 in '{which}'")),
            "{which}: {}",
            ours.2
        );
        assert_eq!(ours.1, "8 8\n");
    }
    // (Without what was proved, the module is smaller.)
    let size = |f: &str| std::fs::metadata(p.0.join(f)).unwrap().len();
    assert!(
        size("self.wasm") < size("plain.wasm"),
        "nothing was left out"
    );
}

/// What `func(a, b)` of a module gives, or `None` where it traps (a failed
/// check calls the host, which is not there).
fn called(wasm: &[u8], func: &str, a: i64, b: i64) -> Option<i64> {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<(i64, i64), i64>(&mut store, func)
        .unwrap_or_else(|e| panic!("{func}: {e}"));
    f.call(&mut store, (a, b)).ok()
}

/// The module of a page that `ayu build --target web -o <dir>` wrote.
fn page_module(dir: &Path) -> Vec<u8> {
    let wasm = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "wasm"))
        .unwrap_or_else(|| panic!("no module in {}", dir.display()));
    std::fs::read(wasm).unwrap()
}

/// A verified page (`--verify --target web`): the Ayu compiler leaves out
/// what this compiler's verifier proves of the page as it is built, updated
/// by code of its own or (`--vdom`) drawn by `view`, and no other check: of
/// two with the same text in a function, the one not proved fails as in
/// this compiler's page, whichever comes first.
#[test]
fn leaves_out_what_the_verifier_proves_of_a_page() {
    let checks = VERIFIED
        .split("pub fn main")
        .next()
        .unwrap()
        .replace("fn first", "pub fn first")
        .replace("fn last", "pub fn last");
    let main = format!(
        "import \"std/browser\"\nimport \"std/html\"\n\n{checks}struct S {{\n  n: Int\n}}\n\nfn view(s: S) -> html.Html[S] = <p>${{first(5, s.n)}} ${{last(5, s.n)}}</p>\n\npub fn main() -> browser.App[S] with Dom = browser.page_app(S {{ n: 3 }}, view, fn(s, _) {{ s }})\n"
    );
    let p = Project::new("verified-page", MANIFEST, &main);
    for vdom in [false, true] {
        let mut built = Vec::new();
        for (flags, dir) in [
            (&["--selfhost", "--verify"][..], "self"),
            (&["--verify"][..], "rust"),
            (&["--selfhost"][..], "plain"),
        ] {
            let dir = format!("{dir}-{vdom}");
            let mut build = vec![
                "build", "main.ayu", "--target", "web", "--debug", "-o", &dir,
            ];
            build.extend(flags);
            if vdom {
                build.push("--vdom");
            }
            let (ok, _, err) = p.ayu(&build);
            assert!(ok, "ayu {build:?}: {err}");
            if flags.contains(&"--verify") {
                assert!(err.contains("verify: "), "{build:?}: {err}");
            }
            built.push(page_module(&p.0.join(&dir)));
        }
        let [ours, rust, plain] = [&built[0], &built[1], &built[2]];
        for func in ["first", "last"] {
            for b in [3, -1] {
                let want = if b < 0 { None } else { Some(8) };
                assert_eq!(called(rust, func, 5, b), want, "{func}({b}), vdom {vdom}");
                assert_eq!(called(ours, func, 5, b), want, "{func}({b}), vdom {vdom}");
                assert_eq!(called(plain, func, 5, b), want, "{func}({b}), vdom {vdom}");
            }
        }
        // (Without what was proved, the module is smaller.)
        assert!(
            ours.len() < plain.len(),
            "nothing was left out, vdom {vdom}"
        );
    }
}

/// A page (`--target web`): updated by code of its own, or with `--vdom`
/// drawn by `view`, and with `--debug` keeping its names. The directory
/// holds what this compiler's does: the same runtime (that of a lean app
/// here), the same page and the same report of its updates.
#[test]
fn builds_a_page() {
    let main = include_str!("../examples/counter.ayu");
    let p = Project::new("page", MANIFEST, main);
    for flags in [&[][..], &["--vdom"][..], &["--debug"][..]] {
        let mut dirs = Vec::new();
        for (selfhost, dir) in [(true, "self-web"), (false, "rust-web")] {
            let mut build = vec!["build", "main.ayu", "--target", "web", "-o", dir];
            build.extend(flags);
            if selfhost {
                build.push("--selfhost");
            }
            let (ok, _, err) = p.ayu(&build);
            assert!(ok, "ayu {build:?}: {err}");
            dirs.push(p.0.join(dir));
        }
        for file in ["index.html", "ayu.js", "updates.json"] {
            let [ours, rust] = [&dirs[0], &dirs[1]].map(|d| std::fs::read(d.join(file)).ok());
            assert_eq!(ours, rust, "{file} with {flags:?}");
        }
        assert_eq!(
            dirs[0].join("updates.json").exists(),
            flags.is_empty() || flags == ["--debug"],
            "{flags:?}"
        );
        assert!(dirs[0].join("main.wasm").exists());
        let _ = std::fs::remove_dir_all(&dirs[0]);
        let _ = std::fs::remove_dir_all(&dirs[1]);
    }
}

/// A page that runs a job (`browser.run`): the same as this compiler's.
#[test]
fn builds_a_page_with_a_job() {
    let main = "import \"std/browser\"\nimport \"std/html\"\n\nstruct S derives With {\n  said: String\n}\n\nfn work() -> String with Net, Spawn, Clock = \"done\"\n\nimpl S {\n  fn go(self) -> S with Dom {\n    browser.run(work, S.got)\n    self.with(said: \"going\")\n  }\n\n  fn got(self, x: String) -> S = self.with(said: x)\n}\n\nfn view(s: S) -> html.Html[S] = <button onclick=${s.go()}>${s.said}</button>\n\npub fn main() -> browser.App[S] with Dom =\n  browser.page_app(S { said: \"-\" }, view, fn(s, _) { s })\n";
    let p = Project::new("jobs", MANIFEST, main);
    let mut dirs = Vec::new();
    for (selfhost, dir) in [(true, "self-web"), (false, "rust-web")] {
        let mut build = vec!["build", "main.ayu", "--target", "web", "-o", dir];
        if selfhost {
            build.push("--selfhost");
        }
        let (ok, _, err) = p.ayu(&build);
        assert!(ok, "ayu {build:?}: {err}");
        dirs.push(p.0.join(dir));
    }
    for file in ["index.html", "ayu.js", "updates.json"] {
        let [ours, rust] = [&dirs[0], &dirs[1]].map(|d| std::fs::read(d.join(file)).ok());
        assert_eq!(ours, rust, "{file}");
    }
}

/// An executable holds the Ayu compiler's module, both with trace points and
/// without (greent's), and runs as this compiler's does, held to the
/// program's limits.
#[test]
fn builds_an_executable() {
    let toml = format!("{MANIFEST}\n[fs]\nread = [\"data\"]\n");
    let main = "fn show(r: Result[String, String]) -> String = match r {\n  Ok(s) => \"ok ${s}\",\n  Err(e) => e,\n}\n\npub fn main() -> Int with Stdio, Fs, Env {\n  print(show(read_file(\"data/a.txt\")))\n  print(show(read_file(\"secret.txt\")))\n  print(\"${args().len()}\")\n  3\n}\n";
    let p = Project::new("exe", &toml, main);
    let runner = env!("CARGO_BIN_EXE_ayu");
    let mut said = Vec::new();
    for (flags, exe) in [(&["--selfhost"][..], "self"), (&[][..], "rust")] {
        let mut build = vec!["build", "main.ayu", "--exe", "--runner", runner, "-o", exe];
        build.extend(flags);
        let (ok, _, err) = p.ayu(&build);
        assert!(ok, "ayu {build:?}: {err}");
        let out = Command::new(p.0.join(exe))
            .arg("x")
            .current_dir(&p.0)
            .output()
            .unwrap();
        said.push((
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        ));
    }
    assert_eq!(said[0], said[1]);
    assert_eq!(
        said[0],
        (
            Some(3),
            "ok a\nsecret.txt is outside [fs] read (data)\n1\n".to_string()
        )
    );
}

/// An error in the program is the Ayu compiler's to report.
#[test]
fn reports_the_programs_error() {
    let p = Project::new("error", MANIFEST, "pub fn main() -> Int = \"no\"\n");
    let (ok, _, err) = p.ayu(&["build", "main.ayu", "--selfhost", "-o", "x.wasm"]);
    assert!(!ok);
    assert!(
        err.contains("main.ayu:1:24: type mismatch: expected Int, found String"),
        "{err}"
    );
}
