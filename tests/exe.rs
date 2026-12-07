//! Executables (`ayu build --exe`, SPEC §12.9) on a runner: precompiled code,
//! a damaged or mismatched payload, the first format, and the mode an
//! executable runs in.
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
    build_with(dir, src, &[])
}

/// [`build`], with more flags.
fn build_with(dir: &Path, src: &str, flags: &[&str]) -> (PathBuf, String) {
    let program = dir.join("main.ayu");
    std::fs::write(&program, src).unwrap();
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
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{err}");
    (exe, err)
}

fn run(exe: &Path, args: &[&str]) -> Output {
    output(
        Command::new(exe)
            .args(args)
            .current_dir(std::env::temp_dir())
            .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
            .env_remove("AYU_ADMIN_PORT")
            .env_remove("AYU_MODE"),
    )
}

/// Runs an executable that a test has just written, and waits for it.
///
/// On Linux a file cannot be run while any process has it open for writing
/// ("Text file busy"), and the tests run at once: a process that another
/// test starts in the moment between this test's write and its close holds
/// the file open until it has started. So that failure is tried again.
fn output(command: &mut Command) -> Output {
    /// `ETXTBSY`.
    const BUSY: i32 = 26;
    for _ in 0..200 {
        match command.output() {
            Err(e) if e.raw_os_error() == Some(BUSY) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            out => return out.unwrap(),
        }
    }
    command.output().unwrap()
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
    write_exe(
        &path,
        &exe::pack(base, Kind::Precompiled, &other.encode(), false),
    );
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
        &exe::pack(base, Kind::Precompiled, &foreign.encode(), false),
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
        ("v2", exe::pack(base, Kind::Wasm, &wasm, false)),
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

#[test]
fn an_executable_runs_in_release_mode_unless_built_or_run_otherwise() {
    let dir = scratch("mode");
    let src = r#"
struct E derives Eq { message: String, found: String }
impl Show for E { fn to_string(self) -> String = self.message }
impl Detailed for E { fn detailed(self) -> String = "${self.message}: ${self.found}" }
pub fn main() {
  assert_eq(Err(E { message: "expected an Int", found: "Ayu" }), Ok(1))
}
"#;
    let shown = |out: Output| {
        assert_eq!(out.status.code(), Some(1));
        let err = stderr(&out);
        err.split_once("left = ")
            .map(|(_, s)| s.trim().to_string())
            .unwrap_or(err)
    };
    let release = "Err(expected an Int), right = Ok(1)";
    let debug = "Err(expected an Int: Ayu), right = Ok(1)";
    let (exe, _) = build(&dir, src);
    assert_eq!(shown(run(&exe, &[])), release);
    let with = |exe: &Path, mode: &str| {
        output(
            Command::new(exe)
                .current_dir(std::env::temp_dir())
                .env("AYU_MODE", mode),
        )
    };
    assert_eq!(shown(with(&exe, "debug")), debug);
    // Built with `--debug`, it runs in debug mode, and `AYU_MODE` still decides.
    // (Into another directory: macOS stops an executable rewritten in place.)
    let other = scratch("mode-debug");
    let (exe, _) = build_with(&other, src, &["--debug"]);
    assert_eq!(shown(run(&exe, &[])), debug);
    assert_eq!(shown(with(&exe, "release")), release);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

/// An executable calls another server with `std/http`'s client (SPEC
/// §13.6): the runner has the client too. The server is a thread of this
/// test, on port 0.
#[test]
fn an_executable_calls_out() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 1024];
        while !got.ends_with(b"\r\n\r\n") {
            let n = conn.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nfrom!")
            .unwrap();
        String::from_utf8(got).unwrap()
    });
    let dir = scratch("http");
    let src = format!(
        "import \"std/http\"\npub fn main() with Net, Stdio {{\n  match http.fetch(\"http://127.0.0.1:{port}/x\") {{\n    Ok(res) => print(\"${{res.status}} ${{res.text().unwrap_or(\"\")}}\")\n    Err(e) => print(\"error: ${{e}}\")\n  }}\n}}\n"
    );
    let (exe, _) = build(&dir, &src);
    let out = run(&exe, &[]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "200 from!\n",
        "{}",
        stderr(&out)
    );
    assert!(server.join().unwrap().starts_with("GET /x HTTP/1.1\r\n"));
    let _ = std::fs::remove_dir_all(&dir);
}
