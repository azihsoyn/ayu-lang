//! Executables (`ayu build --exe`, SPEC §12.9) on a runner: precompiled code,
//! a damaged or mismatched payload, the first format, and the mode an
//! executable runs in.
//!
//! The runner is `ayu` itself, unless `AYU_RUNNER_BIN` names another, such as
//! an `ayu-runner` built without Cranelift (CI builds one and runs these
//! tests with it).

mod modules_util;
mod streamed;
mod tls_util;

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
    run_env(exe, args, &[])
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

    // Code compiled with other engine settings (here: without threads), whole,
    // on OS threads (without greent's code).
    let p = Precompiled::decode(payload).unwrap();
    let other = Precompiled {
        threaded: !p.threaded,
        greent: None,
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
        greent: None,
        greent_sites: None,
        code: &code,
        net: false,
        fs: false,
        modules: false,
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
/// §13.6): the runner has the client too, also in a task on greent, where
/// the call waits on greent's pool of threads. The server is a thread of
/// this test, on port 0, and answers three requests.
#[test]
fn an_executable_calls_out() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for _ in 0..3 {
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
            requests.push(String::from_utf8(got).unwrap());
        }
        requests
    });
    let dir = scratch("http");
    let get = format!(
        "import \"std/http\"\nfn get() -> String with Net = match http.fetch(\"http://127.0.0.1:{port}/x\") {{\n  Ok(res) => \"${{res.status}} ${{res.text().unwrap_or(\"\")}}\"\n  Err(e) => \"error: ${{e}}\"\n}}\n"
    );
    let (exe, _) = build(
        &dir,
        &format!("{get}pub fn main() with Net, Stdio {{ print(get()) }}\n"),
    );
    let out = run(&exe, &[]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "200 from!\n",
        "{}",
        stderr(&out)
    );
    let (exe, _) = build(
        &dir,
        &format!(
            "{get}pub fn main() with Net, Stdio, Spawn {{\n  let t = spawn get()\n  print(get())\n  print(t.join().unwrap_or(\"?\"))\n}}\n"
        ),
    );
    let out = run(&exe, &[]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "200 from!\n200 from!\n",
        "{}",
        stderr(&out)
    );
    let requests = server.join().unwrap();
    assert!(
        requests
            .iter()
            .all(|r| r.starts_with("GET /x HTTP/1.1\r\n")),
        "{requests:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Building over an executable writes a new file and renames it into place:
/// rewritten in place, a binary keeps its inode, and macOS, which caches a
/// binary's code signature by inode, at times killed the new program as it
/// started. No file is left beside it.
#[cfg(unix)]
#[test]
fn rebuilding_an_executable_replaces_the_file() {
    use std::os::unix::fs::MetadataExt;
    let dir = scratch("rebuild");
    let (exe, _) = build(&dir, "pub fn main() with Stdio { print(\"one\") }\n");
    let first = std::fs::metadata(&exe).unwrap().ino();
    let (exe, _) = build(&dir, "pub fn main() with Stdio { print(\"two\") }\n");
    assert_ne!(std::fs::metadata(&exe).unwrap().ino(), first);
    assert_eq!(String::from_utf8_lossy(&run(&exe, &[]).stdout), "two\n");
    let left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ayu-new"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An executable holds the program to the `[net]` of the `ayu.toml` it was
/// built with (SPEC §16, "Where the network goes"), which its payload
/// carries: run where there is no `ayu.toml`, it refuses what the lists do
/// not have, in `main` and in a task. A runner from before `[net]`, which
/// would run it without them, is refused when building.
#[test]
fn an_executable_holds_its_net_limits_without_ayu_toml() {
    let dir = scratch("peers");
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"p\"\nayu = \"0.1\"\n\n[net]\nlisten = [\"127.0.0.1:0\"]\nconnect = [\"api.internal:443\"]\n",
    )
    .unwrap();
    let src = "import \"std/http\"\n\
         fn get() -> String with Net = match http.fetch(\"http://127.0.0.1:1/\") {\n  Ok(_) => \"called\"\n  Err(e) => \"${e}\"\n}\n\
         pub fn main() with Net, Stdio, Spawn {\n  let t = spawn get()\n  print(t.join().unwrap_or(\"?\"))\n  \
           match listen_on(\"0.0.0.0\", 0) {\n    Ok(_) => print(\"listening\")\n    Err(e) => print(e)\n  }\n}\n";
    let (exe, _) = build(&dir, src);
    let bytes = std::fs::read(&exe).unwrap();
    if let Some((Kind::Precompiled, payload)) = exe::unpack(&bytes).unwrap() {
        assert!(Precompiled::decode(payload).unwrap().net);
    }
    // Elsewhere, with no ayu.toml beside it.
    let away = scratch("peers-away");
    let moved = away.join("main");
    std::fs::copy(&exe, &moved).unwrap();
    let out = run(&moved, &[]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "[net] in ayu.toml does not list 127.0.0.1:1 to connect to: add \"127.0.0.1:1\" to its connect list to allow it\n\
         [net] in ayu.toml does not list 0.0.0.0:0 to listen on: add \"0.0.0.0:0\" (or \":0\", every address) to its listen list to allow it\n",
        "{}",
        stderr(&out)
    );
    // A runner that does not say it holds programs to [net].
    let mut old = std::fs::read(runner()).unwrap();
    let said: Vec<usize> = old
        .windows(7)
        .enumerate()
        .filter(|(_, w)| *w == b";net=1;")
        .map(|(i, _)| i)
        .collect();
    assert!(!said.is_empty(), "the runner says net=1");
    for at in said {
        old[at + 5] = b'0';
    }
    assert!(!exe::RunnerInfo::find(&old).unwrap().net);
    let old_runner = away.join("old-runner");
    write_exe(&old_runner, &old);
    drop(old);
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("build")
        .arg(dir.join("main.ayu"))
        .args(["--exe", "--runner"])
        .arg(&old_runner)
        .arg("-o")
        .arg(away.join("refused"))
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains(
            "is from before [net] in ayu.toml: it would run the program without the limits"
        ),
        "{}",
        stderr(&out)
    );
    assert!(!away.join("refused").exists());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&away);
}

/// An executable holds the program to the `[fs]` it was built with (SPEC
/// §12.5), with no `ayu.toml` beside it: its relative directories are
/// those of the directory it starts in, on greent and on OS threads. A
/// listed directory that is not there stops it as it starts, and a runner
/// from before `[fs]` is refused when building.
#[test]
fn an_executable_holds_its_fs_limits_without_ayu_toml() {
    let dir = scratch("dirs");
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"p\"\nayu = \"0.1\"\n\n[fs]\nread = [\"data\"]\nwrite = [\"out\"]\n",
    )
    .unwrap();
    let src = "fn show(r: Result[String, String]) -> String = match r {\n  Ok(s) => \"ok ${s}\",\n  Err(e) => e,\n}\n\
         fn secret() -> String with Fs = show(read_file(\"data/../secret.txt\"))\n\
         pub fn main() with Fs, Stdio, Spawn {\n  print(show(read_file(\"data/a.txt\")))\n  \
           let t = spawn secret()\n  print(t.join().unwrap_or(\"?\"))\n  \
           match write_file(\"data/b.txt\", \"b\") {\n    Ok(_) => print(\"wrote\")\n    Err(e) => print(e)\n  }\n}\n";
    let (exe, _) = build(&dir, src);
    let bytes = std::fs::read(&exe).unwrap();
    if let Some((Kind::Precompiled, payload)) = exe::unpack(&bytes).unwrap() {
        assert!(Precompiled::decode(payload).unwrap().fs);
    }
    // Elsewhere, with no ayu.toml beside it, and directories of its own.
    let away = scratch("dirs-away");
    std::fs::create_dir_all(away.join("data")).unwrap();
    std::fs::create_dir_all(away.join("out")).unwrap();
    std::fs::write(away.join("data/a.txt"), "a").unwrap();
    std::fs::write(away.join("secret.txt"), "s").unwrap();
    let moved = away.join("main");
    std::fs::copy(&exe, &moved).unwrap();
    let start = |at: &Path, env: &[(&str, &str)]| {
        let mut cmd = Command::new(&moved);
        cmd.current_dir(at)
            .env_remove("AYU_ADMIN_PORT")
            .env_remove("AYU_RUNTIME");
        for (k, v) in env {
            cmd.env(k, v);
        }
        output(&mut cmd)
    };
    for env in [&[][..], &[("AYU_RUNTIME", "threads")][..]] {
        let out = start(&away, env);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "ok a\n\
             data/../secret.txt is outside [fs] read (data) and write (out)\n\
             data/b.txt is outside [fs] write (out)\n",
            "{env:?}: {}",
            stderr(&out)
        );
    }
    assert!(!away.join("data/b.txt").exists());
    // Started where there is no `data`.
    let out = start(&dir, &[]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains(
            "[fs] in ayu.toml lists \"data\" under read, but there is no such directory in "
        ),
        "{}",
        stderr(&out)
    );
    // A runner that does not say it holds programs to [fs].
    let mut old = std::fs::read(runner()).unwrap();
    let said: Vec<usize> = old
        .windows(6)
        .enumerate()
        .filter(|(_, w)| *w == b";fs=1;")
        .map(|(i, _)| i)
        .collect();
    assert!(!said.is_empty(), "the runner says fs=1");
    for at in said {
        old[at + 4] = b'0';
    }
    assert!(!exe::RunnerInfo::find(&old).unwrap().fs);
    let old_runner = away.join("old-runner");
    write_exe(&old_runner, &old);
    drop(old);
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("build")
        .arg(dir.join("main.ayu"))
        .args(["--exe", "--runner"])
        .arg(&old_runner)
        .arg("-o")
        .arg(away.join("refused"))
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains(
            "is from before [fs] in ayu.toml: it would run the program without the limits"
        ),
        "{}",
        stderr(&out)
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&away);
}

/// An executable holds each dependency to its own `[net]` and `[fs]`
/// lists (SPEC §12.5, §13.2), on greent and on OS threads, with no
/// `ayu.toml` beside it: its payload carries them with flag 16. A runner
/// from before that flag is refused when building.
#[test]
fn an_executable_holds_each_module_to_its_own_lists() {
    let p = modules_util::Project::new("exe");
    let exe = p.app.join("main");
    let (ok, _, err) = p.command(
        Path::new(env!("CARGO_BIN_EXE_ayu")),
        &[
            "build",
            "main.ayu",
            "--exe",
            "--runner",
            runner().to_str().unwrap(),
            "-o",
            exe.to_str().unwrap(),
        ],
        &[],
    );
    assert!(ok, "{err}");
    let bytes = std::fs::read(&exe).unwrap();
    if let Some((Kind::Precompiled, payload)) = exe::unpack(&bytes).unwrap() {
        let payload = Precompiled::decode(payload).unwrap();
        assert!(payload.net && payload.fs && payload.modules);
    }
    drop(bytes);
    std::fs::remove_file(p.app.join("ayu.toml")).unwrap();
    let urls = p.urls();
    let args: Vec<&str> = urls.iter().map(String::as_str).collect();
    for env in [&[][..], &[("AYU_RUNTIME", "threads")][..]] {
        let (ok, out, err) = p.command(&exe, &args, env);
        assert!(ok, "{env:?}: {err}");
        assert_eq!(out, p.held(), "{env:?}: {err}");
    }
    // A runner that does not say it holds each module to its own lists.
    p.manifest(true);
    let mut old = std::fs::read(runner()).unwrap();
    let said: Vec<usize> = old
        .windows(11)
        .enumerate()
        .filter(|(_, w)| *w == b";modules=1;")
        .map(|(i, _)| i)
        .collect();
    assert!(!said.is_empty(), "the runner says modules=1");
    for at in said {
        old[at + 9] = b'0';
    }
    assert!(!exe::RunnerInfo::find(&old).unwrap().modules);
    let old_runner = p.base.join("old-runner");
    write_exe(&old_runner, &old);
    drop(old);
    let (ok, _, err) = p.command(
        Path::new(env!("CARGO_BIN_EXE_ayu")),
        &[
            "build",
            "main.ayu",
            "--exe",
            "--runner",
            old_runner.to_str().unwrap(),
            "-o",
            p.base.join("refused").to_str().unwrap(),
        ],
        &[],
    );
    assert!(!ok);
    assert!(
        err.contains("is from before dependencies' own [net] and [fs] lists"),
        "{err}"
    );
}

/// What [`THREADED`] prints without arguments.
const THREADED_OUT: &str = "a trap\ndivision by zero at 2:37 in 'ratio'\n3\n";

/// A program with tasks: a task that stops on a trap and one whose check
/// fails, both seen by `try_join`; with `naps`, five tasks that sleep; with
/// `fail`, a failed check in `main`.
const THREADED: &str = r#"fn deep(n: Int) -> Int = if n == 0 { 0 } else { 1 + deep(n - 1) }
fn ratio(a: Int, b: Int) -> Int = a / b
fn nap(i: Int) -> Int with Clock {
  let _ = sleep(Duration.ms(300))
  i
}
pub fn main() with Stdio, Env, Spawn, Clock {
  if args() == ["naps"] {
    let a = spawn nap(1)
    let b = spawn nap(2)
    let c = spawn nap(3)
    let d = spawn nap(4)
    let e = spawn nap(5)
    print([a.join(), b.join(), c.join(), d.join(), e.join()].to_list().fold(0, fn(t, r) { t + r.unwrap_or(0) }))
  } else if args() == ["fail"] {
    let t = spawn ratio(7, 2)
    assert_eq(t.join().unwrap_or(0), 4)
  } else {
    let t = spawn deep(100000000)
    let u = spawn ratio(7, 0)
    match t.try_join() {
      Ok(_) => print("no")
      Err(m) => print(if m.starts_with("the task stopped on a Wasm trap") { "a trap" } else { m })
    }
    match u.try_join() {
      Ok(_) => print("no")
      Err(m) => print(m)
    }
    print((spawn ratio(7, 2)).join().unwrap_or(0))
  }
}
"#;

/// `exe` run with `env`, and without the variables of SPEC §12.9 that the
/// test's environment may have set.
fn run_env(exe: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(std::env::temp_dir())
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("AYU_ADMIN_PORT")
        .env_remove("AYU_MODE")
        .env_remove("AYU_RUNTIME")
        .env_remove("AYU_WORKERS")
        .env_remove("AYU_DEBUG_HASH_SEED");
    for (k, v) in env {
        cmd.env(k, v);
    }
    output(&mut cmd)
}

/// An executable reads a file in pieces (SPEC §6.1, `fold_chunks`) on the
/// runner, in a task (greent's) and in the main thread, and writes one
/// with `write_chunks`.
#[test]
fn an_executable_folds_over_a_file() {
    let dir = scratch("pieces");
    let data = dir.join("data.txt");
    std::fs::write(&data, "one\ntwö\nthree\n").unwrap();
    let src = r#"
fn lines(path: String) -> Int with Fs {
  fold_chunks(path, 0, fn(n: Int, chunk: Bytes) -> Step[Int] {
    Continue(chunk.fold(n, fn(k: Int, b: Int) -> Int { if b == 10 { k + 1 } else { k } }))
  }).unwrap_or(-1)
}
pub fn main() with Stdio, Env, Fs, Spawn {
  let path = args().get(0).unwrap_or("")
  let t = spawn lines(path)
  print(t.join().unwrap_or(-2))
  print(lines(path))
  let copy = "${path}.copy"
  let w = write_chunks(copy, 0, fn(i: Int) -> Option[(Bytes, Int)] {
    if i < 2 { Some(("${i}\n".to_bytes(), i + 1)) } else { None }
  })
  print(read_file(copy).unwrap_or("none"))
  print("${w.is_ok()}")
}
"#;
    let (exe, _) = build(&dir, src);
    let path = data.to_str().unwrap();
    for runtime in ["greent", "threads"] {
        let out = run_env(
            &exe,
            &[path],
            &[("AYU_RUNTIME", runtime), ("AYU_TEST_FS_CHUNK", "3")],
        );
        assert!(out.status.success(), "{runtime}: {}", stderr(&out));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "3\n3\n0\n1\n\ntrue\n",
            "{runtime}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An executable folds over an HTTP body and sends one as an unfold (SPEC
/// §13.6, "Bodies in pieces") on the runner, in a task on each runtime,
/// against a server of the test's on port 0.
#[test]
fn an_executable_sends_and_reads_http_bodies_in_pieces() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Two runtimes, two calls each.
    let server = std::thread::spawn(move || {
        for _ in 0..4 {
            let (mut conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 1024];
            // A GET ends at its head; the upload at its last chunk.
            while !(got.ends_with(b"\r\n\r\n")
                && (got.starts_with(b"GET") || got.ends_with(b"\r\n0\r\n\r\n")))
            {
                let n = conn.read(&mut buf).unwrap();
                assert!(n > 0, "{}", String::from_utf8_lossy(&got));
                got.extend_from_slice(&buf[..n]);
            }
            let answer: &[u8] = if got.starts_with(b"GET") {
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\none\nt\r\n7\r\nwo\nthre\r\n2\r\ne\n\r\n0\r\n\r\n"
            } else {
                b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\n\r\nok"
            };
            conn.write_all(answer).unwrap();
        }
    });
    let dir = scratch("http-pieces");
    let src = r#"
import "std/http"

fn lines(url: String) -> Int with Net {
  match http.client().get_fold(url, 0, fn(n: Int, piece: Bytes) -> Step[Int] {
    Continue(piece.fold(n, fn(k: Int, b: Int) -> Int { if b == 10 { k + 1 } else { k } }))
  }, limit: 1000) {
    Ok((_, n)) => n
    Err(_) => -1
  }
}

fn upload(url: String) -> Int with Net {
  match http.client().send_unfold(http.request("POST", url), 0, fn(i: Int) -> Option[(Bytes, Int)] {
    if i < 2 { Some(("${i}\n".to_bytes(), i + 1)) } else { None }
  }) {
    Ok(res) => res.status
    Err(_) => -1
  }
}

pub fn main() with Stdio, Env, Net, Spawn {
  let base = args().get(0).unwrap_or("")
  let t = spawn lines("${base}/data")
  print(t.join().unwrap_or(-2))
  print(upload("${base}/up"))
}
"#;
    let (exe, _) = build(&dir, src);
    let base = format!("http://127.0.0.1:{port}");
    for runtime in ["greent", "threads"] {
        let out = run_env(
            &exe,
            &[&base],
            &[("AYU_RUNTIME", runtime), ("AYU_TEST_HTTP_CHUNK", "3")],
        );
        assert!(out.status.success(), "{runtime}: {}", stderr(&out));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "3\n201\n",
            "{runtime}"
        );
    }
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A module with threads runs its tasks on greent in an executable, as
/// under `ayu run` (SPEC §8.4, §12.9): the payload carries greent's code
/// and Wasmtime's, and `AYU_RUNTIME=threads` runs the second. Only greent
/// reads `AYU_WORKERS`, so `0` fails there and is ignored on OS threads.
#[test]
fn a_threaded_executable_runs_on_greent() {
    let dir = scratch("greent");
    let (exe, err) = build(&dir, THREADED);
    assert!(err.contains("for greent and for OS threads"), "{err}");
    let bytes = std::fs::read(&exe).unwrap();
    let (_, payload) = exe::unpack(&bytes).unwrap().unwrap();
    let p = Precompiled::decode(payload).unwrap();
    assert!(p.threaded && p.greent.is_some_and(|g| !g.is_empty()));

    for runtime in ["greent", "threads"] {
        let env = [("AYU_RUNTIME", runtime)];
        // Failures in tasks: `try_join` sees them, and the run goes on.
        let out = run_env(&exe, &[], &env);
        assert!(out.status.success(), "{runtime}: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            THREADED_OUT,
            "{runtime}"
        );
        // A failed check names its site.
        let out = run_env(&exe, &["fail"], &env);
        assert_eq!(out.status.code(), Some(1), "{runtime}: {out:?}");
        assert!(
            stderr(&out).contains("error: assertion failed at 17:5 in 'main': left = 3, right = 4"),
            "{runtime}: {out:?}"
        );
    }
    // On greent a sleeping task parks its green thread only, so five on one
    // worker take the time of one.
    let started = std::time::Instant::now();
    let out = run_env(&exe, &["naps"], &[("AYU_WORKERS", "1")]);
    let took = started.elapsed();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "15\n", "{out:?}");
    assert!(took < std::time::Duration::from_millis(1300), "{took:?}");
    let out = run_env(&exe, &[], &[("AYU_WORKERS", "0")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("error: AYU_WORKERS is a number of threads, 1 or more, not `0`"),
        "{out:?}"
    );
    // On OS threads `AYU_WORKERS` is not read.
    let out = run_env(
        &exe,
        &[],
        &[("AYU_RUNTIME", "threads"), ("AYU_WORKERS", "0")],
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        THREADED_OUT,
        "{out:?}"
    );
    let out = run_env(&exe, &[], &[("AYU_RUNTIME", "fibers")]);
    assert!(stderr(&out).contains("AYU_RUNTIME is `greent`"), "{out:?}");

    // A module without threads carries Wasmtime's code alone.
    let (exe, err) = build(&dir, "pub fn main() with Stdio { print(6 * 7) }\n");
    assert!(!err.contains("for greent"), "{err}");
    let bytes = std::fs::read(&exe).unwrap();
    let (_, payload) = exe::unpack(&bytes).unwrap().unwrap();
    assert_eq!(Precompiled::decode(payload).unwrap().greent, None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An executable draws one hash seed (SPEC §4, "The hash seed") as it
/// starts, and sets it in every instance, the main task's and each task's,
/// on greent and on OS threads; `AYU_DEBUG_HASH_SEED` fixes it, with a
/// warning. Programs cannot read the seed, so the module here is compiled
/// with its `seed` taken as the prelude's, and packed as `ayu build --exe`
/// packs one.
#[test]
fn an_executable_sets_one_hash_seed_in_every_task() {
    let dir = scratch("hash-seed");
    let src = r#"
fn seed() -> Int = hash_seed()
fn task(i: Int) -> Int = seed() + i - i
pub fn main() with Stdio, Spawn {
  print(seed())
  var i = 0
  while i < 10 {
    let t = spawn task(i)
    print(t.join().unwrap_or(0))
    i = i + 1
  }
}
"#;
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Build, &["seed"]).unwrap();
    let wasm = ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace: true,
            ..ayu::codegen::Options::default()
        },
    );
    let runner_bytes = std::fs::read(runner()).unwrap();
    let base = exe::base(&runner_bytes);
    let info = exe::RunnerInfo::find(base).unwrap();
    let greent = ayu::runtime::precompile_greent(&wasm, &info.target).unwrap();
    let (code, threaded) = ayu::runtime::precompile(&wasm, &info.target).unwrap();
    let sites = exe::custom_sections(&wasm);
    let payload = Precompiled {
        threaded,
        sites: &sites,
        greent: Some(&greent),
        greent_sites: None,
        code: &code,
        net: false,
        fs: false,
        modules: false,
    }
    .encode();
    let path = dir.join("seed");
    write_exe(&path, &exe::pack(base, Kind::Precompiled, &payload, false));

    // Each run's lines: all the same seed.
    let seed_of = |env: &[(&str, &str)]| -> (String, String) {
        let out = run_env(&path, &[], env);
        assert!(out.status.success(), "{env:?}: {out:?}");
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 11, "{text}");
        assert!(lines.iter().all(|l| *l == lines[0]), "{env:?}: {text}");
        (lines[0].to_string(), stderr(&out))
    };
    for runtime in ["greent", "threads"] {
        let env = [("AYU_RUNTIME", runtime)];
        let (a, err) = seed_of(&env);
        let (b, _) = seed_of(&env);
        assert_ne!(a, b, "{runtime}: two runs, two seeds");
        assert!(!err.contains("AYU_DEBUG_HASH_SEED"), "{err}");
        let (c, err) = seed_of(&[("AYU_RUNTIME", runtime), ("AYU_DEBUG_HASH_SEED", "4242")]);
        assert_eq!(c, "4242", "{runtime}");
        assert!(
            err.contains(ayu::runtime::HASH_SEED_WARNING),
            "{runtime}: {err}"
        );
    }
    let out = run_env(&path, &[], &[("AYU_DEBUG_HASH_SEED", "x")]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).is_empty(), "{out:?}");
    assert!(
        stderr(&out).contains("AYU_DEBUG_HASH_SEED is a 64-bit integer, not `x`"),
        "{out:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A traced run needs an OS thread per task (SPEC §8.4): with an OTLP
/// endpoint, a threaded executable runs on OS threads, so `AYU_WORKERS=0`
/// is not read, and its spans are exported. The collector is a thread of
/// this test.
#[test]
fn a_traced_threaded_executable_runs_on_os_threads() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let collector = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = conn.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&got);
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("Content-Length: "))
                    .and_then(|n| n.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if body.len() >= len {
                    break;
                }
            }
        }
        conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        String::from_utf8(got).unwrap()
    });
    let dir = scratch("traced");
    let (exe, _) = build(&dir, THREADED);
    let endpoint = format!("http://127.0.0.1:{port}");
    let out = run_env(
        &exe,
        &[],
        &[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
            ("AYU_WORKERS", "0"),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), THREADED_OUT);
    let request = collector.join().unwrap();
    assert!(
        request.starts_with("POST /v1/traces HTTP/1.1\r\n") && request.contains("resourceSpans"),
        "{request}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The mode (SPEC §12.12) reaches every task of a threaded executable: on
/// greent, which sets it in each instance it makes, and on OS threads. The
/// failed check is in a task.
#[test]
fn a_threaded_executable_runs_its_tasks_in_its_mode() {
    let dir = scratch("mode-threads");
    let src = r#"
struct E derives Eq { message: String, found: String }
impl Show for E { fn to_string(self) -> String = self.message }
impl Detailed for E { fn detailed(self) -> String = "${self.message}: ${self.found}" }
fn check(n: Int) -> Int {
  assert_eq(Err(E { message: "expected an Int", found: "Ayu" }), Ok(n))
  n
}
pub fn main() with Spawn {
  let _ = (spawn check(1)).join()
}
"#;
    let (exe, _) = build(&dir, src);
    let release =
        "error: assertion failed at 6:3 in 'check': left = Err(expected an Int), right = Ok(1)";
    let debug = "error: assertion failed at 6:3 in 'check': left = Err(expected an Int: Ayu), right = Ok(1)";
    for runtime in ["greent", "threads"] {
        for (mode, shown) in [
            (None, release),
            (Some("debug"), debug),
            (Some("release"), release),
        ] {
            let mut env = vec![("AYU_RUNTIME", runtime)];
            if let Some(m) = mode {
                env.push(("AYU_MODE", m));
            }
            let out = run_env(&exe, &[], &env);
            assert_eq!(out.status.code(), Some(1), "{runtime} {mode:?}: {out:?}");
            assert!(stderr(&out).contains(shown), "{runtime} {mode:?}: {out:?}");
        }
    }
    // Built with `--debug`, every task runs in debug mode.
    let other = scratch("mode-threads-debug");
    let (exe, _) = build_with(&other, src, &["--debug"]);
    for runtime in ["greent", "threads"] {
        let out = run_env(&exe, &[], &[("AYU_RUNTIME", runtime)]);
        assert!(stderr(&out).contains(debug), "{runtime}: {out:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

/// `ayu build --exe` compiles for a runner of the other architecture, for
/// greent too (SPEC §12.9). The runner here only says what it is. Its code
/// for greent is refused by this machine's runner, which says why.
#[test]
fn a_threaded_executable_builds_for_the_other_architecture() {
    let dir = scratch("cross");
    let this = exe::RunnerInfo::this();
    let elsewhere = if cfg!(target_arch = "aarch64") {
        "x86_64-unknown-linux-gnu"
    } else {
        "aarch64-unknown-linux-gnu"
    };
    let info = exe::RUNNER_INFO.replace(&this.target, elsewhere);
    let fake = dir.join("runner");
    write_exe(&fake, format!("not a binary\n{info}").as_bytes());
    let program = dir.join("main.ayu");
    std::fs::write(&program, THREADED).unwrap();
    let built = dir.join("built");
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("build")
        .arg(&program)
        .arg("--exe")
        .arg("--runner")
        .arg(&fake)
        .arg("-o")
        .arg(&built)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let err = stderr(&out);
    assert!(out.status.success(), "{err}");
    assert!(
        err.contains(&format!(
            "compiled for {elsewhere} (for greent and for OS threads)"
        )),
        "{err}"
    );
    let bytes = std::fs::read(&built).unwrap();
    let (_, payload) = exe::unpack(&bytes).unwrap().unwrap();
    let p = Precompiled::decode(payload).unwrap();
    assert!(p.greent.is_some());
    // On this machine's runner, on greent (the default): refused.
    let (mine, _) = build(&dir, THREADED);
    let mine = std::fs::read(&mine).unwrap();
    let foreign = dir.join("foreign");
    write_exe(
        &foreign,
        &exe::pack(exe::base(&mine), Kind::Precompiled, &p.encode(), false),
    );
    let out = run(&foreign, &[]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains("does not fit this runner") && err.contains("architecture"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `GET path` on localhost's `port`: the status and the body, or `None` if
/// nothing listens there.
fn http_get(port: u16, path: &str) -> Option<(u16, String)> {
    use std::io::{Read, Write};
    let mut conn = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    conn.set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    write!(
        conn,
        "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = String::new();
    conn.read_to_string(&mut response).ok()?;
    let status = response.get(9..12)?.parse().ok()?;
    let body = response.split_once("\r\n\r\n")?.1.to_string();
    Some((status, body))
}

/// A server executable that a test started, killed when dropped. The ports
/// it reports on stderr (`listening on ...:N`, `the admin server listens on
/// port N`) come through `lines`.
struct Server {
    child: std::process::Child,
    lines: std::sync::mpsc::Receiver<String>,
    reader: Option<std::thread::JoinHandle<String>>,
}

impl Server {
    fn start(exe: &Path, env: &[(&str, &str)]) -> Server {
        use std::io::BufRead;
        let mut cmd = Command::new(exe);
        cmd.current_dir(std::env::temp_dir())
            .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
            .env_remove("AYU_MODE")
            .env_remove("AYU_RUNTIME")
            .env_remove("AYU_WORKERS")
            .env_remove("AYU_DRAIN_MS")
            .env_remove("AYU_GRACE_MS")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        let pipe = child.stderr.take().unwrap();
        let reader = std::thread::spawn(move || {
            let mut all = String::new();
            for line in std::io::BufReader::new(pipe).lines() {
                let Ok(line) = line else { break };
                all.push_str(&line);
                all.push('\n');
                let _ = tx.send(line);
            }
            all
        });
        Server {
            child,
            lines,
            reader: Some(reader),
        }
    }

    /// The admin server's port and the program's, which it reports on
    /// stderr (`AYU_ADMIN_PORT=0` and port 0: the system chose them).
    fn ports(&self) -> (u16, u16) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let (mut admin, mut port) = (None, None);
        let number = |rest: &str, sep: char| -> u16 {
            let rest = rest.split(" (").next().unwrap();
            rest.rsplit(sep).next().unwrap().trim().parse().unwrap()
        };
        while admin.is_none() || port.is_none() {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .expect("the ports it listens on");
            if let Some(rest) = line.strip_prefix("the admin server listens on ") {
                admin = Some(number(rest, ' '));
            } else if let Some(rest) = line.strip_prefix("listening on ") {
                port = Some(number(rest, ':'));
            }
        }
        (admin.unwrap(), port.unwrap())
    }

    /// Waits for it to exit: its status, stdout and stderr.
    fn wait(mut self) -> (std::process::ExitStatus, String, String) {
        use std::io::Read;
        let mut stdout = String::new();
        self.child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut stdout)
            .unwrap();
        let status = self.child.wait().unwrap();
        let stderr = self.reader.take().unwrap().join().unwrap();
        (status, stdout, stderr)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// A server executable on greent and on OS threads (SPEC §12.9): the admin
/// port's probes, the program's readiness check (a green thread of its own
/// on greent), and a graceful shutdown on SIGTERM.
#[cfg(unix)]
#[test]
fn a_server_executable_has_probes_a_readiness_check_and_a_shutdown() {
    let dir = scratch("server");
    let state = dir.join("state");
    let src = format!(
        "import \"std/http\"\n\
         fn hello(req: http.Request) -> http.Response {{\n  http.text(200, \"hello\\n\")\n}}\n\
         @health(ready)\n\
         fn ready() -> Result[(), String] with Fs {{\n  let s = read_file({state:?})?.trim()\n  assert(s != \"fail\")\n  if s == \"ok\" {{ Ok(()) }} else {{ Err(\"the state is ${{s}}\") }}\n}}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {{\n  match http.serve(0, hello) {{\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }}\n}}\n"
    );
    let (exe, _) = build(&dir, &src);
    for runtime in ["greent", "threads"] {
        std::fs::write(&state, "starting").unwrap();
        let server = Server::start(
            &exe,
            &[
                ("AYU_ADMIN_PORT", "0"),
                ("AYU_DRAIN_MS", "300"),
                ("AYU_RUNTIME", runtime),
            ],
        );
        let (admin, port) = server.ports();
        assert_eq!(http_get(admin, "/livez"), Some((200, "ok\n".into())));
        assert_eq!(
            http_get(admin, "/readyz"),
            Some((503, "not ready: the state is starting\n".into())),
            "{runtime}"
        );
        std::fs::write(&state, "ok").unwrap();
        assert_eq!(http_get(admin, "/readyz"), Some((200, "ok\n".into())));
        std::fs::write(&state, "fail").unwrap();
        let (status, body) = http_get(admin, "/readyz").unwrap();
        assert_eq!(status, 503);
        assert!(
            body.starts_with("not ready: the readiness check failed: assertion failed"),
            "{runtime}: {body}"
        );
        assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));
        std::process::Command::new("kill")
            .args(["-TERM", &server.child.id().to_string()])
            .status()
            .unwrap();
        let (status, stdout, stderr) = server.wait();
        assert!(status.success(), "{runtime}: {stdout}{stderr}");
        assert!(stdout.contains("stopped cleanly"), "{runtime}: {stdout}");
        assert!(
            stderr.contains("SIGTERM: the drain is over: closing the listeners"),
            "{runtime}: {stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Db` in a threaded executable, on greent (the default), when
/// `AYU_DB_TEST_URL` names a Postgres: statements run on greent's pool of
/// threads while their tasks wait, and a running one stops when its task is
/// cancelled.
#[test]
fn a_threaded_executable_uses_the_database() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let dir = scratch("db");
    let src = format!(
        r#"
fn take(n: Int) -> String with Db = if n >= 0 {{ db_take(n) }} else {{ db_take(-1 - n) }}
fn handle(n: Int) -> Result[Int, String] with Db = if n >= 0 {{ Ok(n) }} else {{ Err(db_take(-1 - n)) }}
fn ask(pool: Int, i: Int) -> String with Db = take(db_query(pool, "select $1::bigint * 2 as n", "[{{\"int\":\"${{i}}\"}}]"))
fn sleeper(pool: Int) -> String with Db = take(db_query(pool, "select pg_sleep(10)", ""))

pub fn main() -> Result[(), String] with Db, Spawn, Clock, Stdio {{
  let pool = handle(db_open("{url}", "{{\"pool_size\": 2}}"))?
  let a = spawn ask(pool, 1)
  let b = spawn ask(pool, 2)
  print(a.join().unwrap_or("?"))
  print(b.join().unwrap_or("?"))
  let t = spawn sleeper(pool)
  let _ = sleep(Duration.ms(300))
  let start = Instant.now()
  t.cancel()
  print(t.join().unwrap_or("?"))
  print(if start.elapsed().as_ms() < 3000 {{ "promptly" }} else {{ "late" }})
  let _ = handle(db_close(pool))?
  Ok(())
}}
"#
    );
    let (exe, _) = build(&dir, &src);
    for runtime in ["greent", "threads"] {
        let out = run_env(&exe, &[], &[("AYU_RUNTIME", runtime), ("AYU_WORKERS", "1")]);
        assert!(out.status.success(), "{runtime}: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "[{\"n\":2}]\n[{\"n\":4}]\n{\"kind\":\"cancelled\",\"message\":\"cancelled\"}\npromptly\n",
            "{runtime}: {}",
            stderr(&out)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An executable calls an `https://` server, on greent's pool and on
/// threads of its own: the runner verifies the server's certificate, here
/// issued by the test's own authority, which the program trusts.
#[test]
fn an_executable_calls_https() {
    use tls_util::{Ca, TlsServer, literal, reply, server_config};
    let ca = Ca::new("Ayu test authority");
    let server = TlsServer::new(server_config(&ca.server(&["localhost"]), None), |req| {
        reply("200 OK", &[], req.split(' ').nth(1).unwrap_or(""))
    });
    let dir = scratch("https");
    let src = format!(
        r#"
import "std/http"

fn call(path: String) -> String with Net {{
  let c = http.client().trust({ca})
  match c.get("{base}" + path) {{
    Ok(res) => "${{res.status}} ${{res.text().unwrap_or("")}}"
    Err(e) => "error: ${{e}}"
  }}
}}

pub fn main() with Net, Spawn, Stdio {{
  let a = spawn call("/a")
  let b = spawn call("/b")
  print(a.join().unwrap_or("?"))
  print(b.join().unwrap_or("?"))
  match http.fetch("{base}/public") {{
    Ok(_) => print("trusted without trust")
    Err(e) => print("${{e}}")
  }}
}}
"#,
        ca = literal(&ca.pem()),
        base = server.url("localhost", ""),
    );
    let (exe, _) = build(&dir, &src);
    for runtime in ["greent", "threads"] {
        let out = run_env(&exe, &[], &[("AYU_RUNTIME", runtime)]);
        assert!(out.status.success(), "{runtime}: {out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "200 /a\n200 /b\nthe certificate of localhost is not trusted: no authority the client trusts issued it\n",
            "{runtime}: {}",
            stderr(&out)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server executable whose route reads its body in pieces (SPEC §13.6)
/// keeps a connection whose body was read to its end, and closes one whose
/// body was refused or not read to its end, on greent and on OS threads.
#[test]
fn a_server_executable_goes_on_after_a_body_read_in_pieces() {
    let dir = scratch("streamed");
    let (exe, _) = build(&dir, streamed::SERVER);
    for runtime in ["greent", "threads"] {
        let mut cmd = Command::new(&exe);
        cmd.current_dir(&dir)
            .env_remove("AYU_ADMIN_PORT")
            .env_remove("AYU_DRAIN_MS")
            .env_remove("AYU_GRACE_MS")
            .env("AYU_RUNTIME", runtime);
        streamed::serve(cmd);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
