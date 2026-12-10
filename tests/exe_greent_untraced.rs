//! An executable's code for greent is of the program built without trace
//! points, which a run on greent never uses (SPEC §12.9): a run that traces
//! goes to the other code. That module numbers its sites differently, so the
//! executable carries its sites too, and a failure on greent is explained
//! with them: what the run says is what it says on OS threads.
use ayu::exe::{self, Kind, Precompiled};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SRC: &str = r#"
fn half(n: Int) -> Int = 100 / (n - 3)

fn pick(a: Array[Int], i: Int) -> Int = a.at(i)

fn work(kind: Int) -> Int {
  if kind == 1 { return half(3) }
  if kind == 2 { return pick([1, 2, 3], 5) }
  if kind == 3 { assert(kind == 0) }
  kind * 9223372036854775807
}

pub fn main() with Stdio, Spawn, Env {
  let kind = args().at(0).to_int().unwrap_or(0)
  let inside = args().len() > 1
  if inside {
    let t = spawn work(kind)
    match t.join() {
      Ok(n) => print(n),
      Err(e) => print("task: " + e),
    }
  } else {
    print(work(kind))
  }
}
"#;

fn runner() -> PathBuf {
    std::env::var_os("AYU_RUNNER_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_ayu")))
}

fn build(name: &str, flags: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-exe-untraced-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("main.ayu");
    std::fs::write(&program, SRC).unwrap();
    let exe = dir.join("main");
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("build")
        .arg(&program)
        .arg("--exe")
        .args(flags)
        .arg("--runner")
        .arg(runner())
        .arg("-o")
        .arg(&exe)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    exe
}

fn run(exe: &Path, args: &[&str], runtime: &str) -> Output {
    Command::new(exe)
        .args(args)
        .env("AYU_RUNTIME", runtime)
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .output()
        .unwrap()
}

/// What a run printed and said, without the directory the program was in.
fn said(out: &Output) -> String {
    format!(
        "{:?}\n{}\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_failure_on_greent_is_explained_as_on_os_threads() {
    let exe = build("fails", &[]);
    let mut texts = Vec::new();
    for kind in ["0", "1", "2", "3", "4"] {
        for args in [vec![kind], vec![kind, "in a task"]] {
            let (green, threads) = (run(&exe, &args, "greent"), run(&exe, &args, "threads"));
            assert_eq!(said(&green), said(&threads), "{args:?}");
            texts.push(said(&green));
        }
    }
    let all = texts.join("\n");
    // Each failure names its own place in the program.
    for place in [
        "division by zero at 2:30 in 'half'",
        "precondition failed at 4:42",
        "assertion failed at 9:18 in 'work'",
        "integer overflow in `*` at 10:8 in 'work'",
    ] {
        assert_eq!(all.matches(place).count(), 2, "{place}\n{all}");
    }
}

#[test]
fn the_code_for_greent_has_its_own_sites() {
    let payload_of = |path: &Path| -> Vec<u8> {
        let bytes = std::fs::read(path).unwrap();
        let (kind, payload) = exe::unpack(&bytes).unwrap().unwrap();
        assert_eq!(kind, Kind::Precompiled);
        payload.to_vec()
    };
    let traced = payload_of(&build("traced", &[]));
    let traced = Precompiled::decode(&traced).unwrap();
    let green = traced.greent_sites.expect("the sites of greent's module");
    assert_ne!(green, traced.sites);
    // Without trace points there is one module, and one set of sites: the
    // one greent's code has above.
    let plain = payload_of(&build("plain", &["--no-trace"]));
    let plain = Precompiled::decode(&plain).unwrap();
    assert_eq!(plain.greent_sites, None);
    assert_eq!(plain.sites, green);
    assert_eq!(plain.greent, traced.greent);
    assert!(plain.greent.is_some());
}

/// A payload whose two codes are of programs that differ by a line: each
/// run explains its failure with the sites of the code it ran.
#[test]
fn each_code_is_explained_with_its_own_sites() {
    let module = |src: &str, trace: bool| {
        let typed = ayu::check(src).unwrap();
        ayu::generate_with(
            &typed,
            ayu::codegen::Options {
                trace,
                ..ayu::codegen::Options::default()
            },
        )
    };
    // The program for OS threads is a line further down.
    let (green, other) = (module(SRC, false), module(&format!("\n{SRC}"), true));
    let runner_bytes = std::fs::read(runner()).unwrap();
    let base = exe::base(&runner_bytes);
    let info = exe::RunnerInfo::find(base).unwrap();
    assert!(info.greent_sites);
    let greent = ayu::runtime::precompile_greent(&green, &info.target).unwrap();
    let (code, threaded) = ayu::runtime::precompile(&other, &info.target).unwrap();
    let (sites, green_sites) = (exe::custom_sections(&other), exe::custom_sections(&green));
    let payload = Precompiled {
        threaded,
        sites: &sites,
        greent: Some(&greent),
        greent_sites: Some(&green_sites),
        code: &code,
        net: false,
        fs: false,
        modules: false,
    }
    .encode();
    let dir = std::env::temp_dir().join(format!("ayu-exe-untraced-two-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main");
    std::fs::write(&path, exe::pack(base, Kind::Precompiled, &payload, false)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for args in [vec!["1"], vec!["1", "in a task"]] {
        let (green, threads) = (run(&path, &args, "greent"), run(&path, &args, "threads"));
        assert!(
            said(&green).contains("division by zero at 2:30 in 'half'"),
            "{}",
            said(&green)
        );
        assert!(
            said(&threads).contains("division by zero at 3:30 in 'half'"),
            "{}",
            said(&threads)
        );
    }
}
