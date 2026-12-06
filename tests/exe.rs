//! Executables (`ayu build --exe`, SPEC §12.9) on a runner: precompiled code,
//! a damaged or mismatched payload, and the first format.
//!
//! The runner is `ayu` itself, unless `AYU_RUNNER_BIN` names another, such as
//! an `ayu-runner` built without Cranelift (CI builds one and runs these
//! tests with it).

use ayu::exe::{self, Kind, Precompiled};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PROGRAM: &str = r#"
pub fn main() with Stdio, Env, Spawn {
  for a in args() { print("arg ${a}") }
  let t = spawn square(7)
  print(t.join().unwrap_or(0))
  if args().len() > 2 { assert(false) }
}
fn square(n: Int) -> Int = n * n
"#;

fn runner() -> PathBuf {
    std::env::var_os("AYU_RUNNER_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_ayu")))
}

/// Whether the runner can compile a module itself.
fn runner_has_jit() -> bool {
    let bytes = std::fs::read(runner()).unwrap();
    exe::RunnerInfo::find(&bytes).unwrap().jit
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-exe-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `ayu build <program> --exe --runner <runner> -o <exe>`: its stderr.
fn build(dir: &Path, src: &str) -> (PathBuf, String) {
    let program = dir.join("main.ayu");
    std::fs::write(&program, src).unwrap();
    let exe = dir.join("main");
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("build")
        .arg(&program)
        .arg("--exe")
        .arg("--runner")
        .arg(runner())
        .arg("-o")
        .arg(&exe)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{err}");
    (exe, err)
}

fn run(exe: &Path, args: &[&str]) -> Output {
    Command::new(exe)
        .args(args)
        .current_dir(std::env::temp_dir())
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("AYU_ADMIN_PORT")
        .output()
        .unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Writes `bytes` as an executable file.
fn write_exe(path: &Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn precompiled_executables_run_on_the_runner() {
    let dir = scratch("precompiled");
    let (exe, err) = build(&dir, PROGRAM);
    assert!(
        err.contains("runs `main`") && err.contains("compiled for"),
        "{err}"
    );
    let bytes = std::fs::read(&exe).unwrap();
    let (kind, payload) = exe::unpack(&bytes).unwrap().unwrap();
    assert_eq!(kind, Kind::Precompiled);
    assert!(Precompiled::decode(payload).unwrap().threaded);
    let out = run(&exe, &["run", "two words"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "arg run\narg two words\n49\n"
    );
    // A failure names its site: the sites come with the code.
    let out = run(&exe, &["a", "b", "c"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("error: assertion failed at 6:25 in 'main'"),
        "{out:?}"
    );
    // A module without threads has other engine settings.
    let (exe, _) = build(&dir, "pub fn main() with Stdio { print(6 * 7) }\n");
    let out = run(&exe, &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_or_mismatched_payload_is_refused() {
    let dir = scratch("refused");
    let (exe, _) = build(&dir, PROGRAM);
    let bytes = std::fs::read(&exe).unwrap();
    let found = exe::locate(&bytes).unwrap().unwrap();
    let payload = &bytes[found.start..found.start + found.len];
    let base = &bytes[..found.start];

    // A byte of the code changed.
    let mut damaged = bytes.clone();
    damaged[found.start + found.len / 2] ^= 0x40;
    let path = dir.join("damaged");
    write_exe(&path, &damaged);
    let out = run(&path, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("checksum does not match"), "{out:?}");

    // Code compiled with other engine settings (here: without threads), whole.
    let p = Precompiled::decode(payload).unwrap();
    let other = Precompiled {
        threaded: !p.threaded,
        ..p.clone()
    };
    let path = dir.join("settings");
    write_exe(&path, &exe::pack(base, Kind::Precompiled, &other.encode()));
    let out = run(&path, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("precompiled code does not fit this runner"),
        "{out:?}"
    );

    // Code compiled for another architecture.
    let wasm = ayu::compile(PROGRAM).unwrap();
    let elsewhere = if cfg!(target_arch = "aarch64") {
        "x86_64-unknown-linux-gnu"
    } else {
        "aarch64-unknown-linux-gnu"
    };
    let (code, threaded) = ayu::runtime::precompile(&wasm, elsewhere).unwrap();
    let sites = exe::custom_sections(&wasm);
    let foreign = Precompiled {
        threaded,
        sites: &sites,
        code: &code,
    };
    let path = dir.join("foreign");
    write_exe(
        &path,
        &exe::pack(base, Kind::Precompiled, &foreign.encode()),
    );
    let out = run(&path, &[]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("does not fit this runner") && err.contains("architecture"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wasm_payload_runs_on_a_runner_with_a_compiler_only() {
    let dir = scratch("wasm");
    let (exe, _) = build(&dir, PROGRAM);
    let bytes = std::fs::read(&exe).unwrap();
    let base = exe::base(&bytes);
    let wasm = ayu::compile(PROGRAM).unwrap();
    // The first format, which executables made before precompiled code have,
    // and a module in the current one.
    for (name, packed) in [
        ("v1", exe::pack_v1(base, &wasm)),
        ("v2", exe::pack(base, Kind::Wasm, &wasm)),
    ] {
        let path = dir.join(name);
        write_exe(&path, &packed);
        let out = run(&path, &["x"]);
        if runner_has_jit() {
            assert!(out.status.success(), "{name}: {out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "arg x\n49\n");
        } else {
            assert_eq!(out.status.code(), Some(1));
            assert!(stderr(&out).contains("has no compiler"), "{name}: {out:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
