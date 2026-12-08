//! A project with two dependencies, each given its own `connect` and
//! `read` lists in `ayu.toml` (SPEC §13.2), for the tests of each module
//! held to its own lists at run time (SPEC §12.5): `tests/module_limits.rs`,
//! and the executables' in `tests/exe.rs`.
//!
//! The modules are git repositories in a mirror (`AYU_GIT_MIRROR`), fetched
//! by `ayu get` into an `AYU_HOME` of the project's own. Three HTTP servers
//! on port 0 of 127.0.0.1 answer `200 hi`: one each module may reach, and
//! one only the program may. All of it is removed, and the servers stopped,
//! when the project is dropped.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// An HTTP server on port 0 of 127.0.0.1 that answers every request with
/// `200 hi`, and counts them; it stops when dropped.
pub struct Server {
    pub port: u16,
    pub served: Arc<std::sync::atomic::AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    pub fn new() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let served = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let thread = {
            let (stop, served) = (stop.clone(), served.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let Ok((mut conn, _)) = listener.accept() else {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    conn.set_nonblocking(false).unwrap();
                    conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    let mut got = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                        match conn.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => got.extend_from_slice(&buf[..n]),
                        }
                    }
                    served.fetch_add(1, Ordering::SeqCst);
                    let _ = conn.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi",
                    );
                }
            })
        };
        Server {
            port,
            served,
            stop,
            thread: Some(thread),
        }
    }

    pub fn served(&self) -> usize {
        self.served.load(Ordering::SeqCst)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// `github.com/test/alpha` and `github.com/test/beta`: the same code, each
/// calling `std/http` and the prelude's file functions for whoever calls it.
const MODULE: &str = r#"import "std/http"

// An HTTP call through std/http: the module's, as std's code runs for it.
pub fn get(url: String) -> String with Net = match http.fetch(url) {
  Ok(res) => "ok ${res.status}",
  Err(e) => "error: ${e}",
}

pub fn read(path: String) -> String with Fs = match read_file(path) {
  Ok(s) => "ok ${s}",
  Err(e) => e,
}

// The prelude's fold reads `path` in pieces, and runs this module's closure
// for each, which reads `other`.
pub fn fold(path: String, other: String) -> String with Fs {
  let each = fn(acc: String, chunk: Bytes) -> Step[String] with Fs {
    Stop(acc + match read_file(other) {
      Ok(s) => "ok ${s}",
      Err(e) => e,
    })
  }
  match fold_chunks(path, "", each) {
    Ok(s) => s,
    Err(e) => e,
  }
}

// A body small enough for any inliner: a builtin's call and nothing else.
pub fn peek(path: String) -> Bool with Fs = file_exists(path)

// A small `Result` from a call, of a scalar: a body the compiler would
// expand in its caller's and return without its cell (`inlinable`), were
// the caller this module's.
pub fn try_read(k: Int) -> Result[Int, Int] with Fs = read_nth(k)

fn read_nth(k: Int) -> Result[Int, Int] with Fs {
  let path = if k == 0 { "a/x.txt" } else { "b/y.txt" }
  match read_file(path) {
    Ok(s) => Ok(s.len()),
    Err(_) => Err(k),
  }
}

// A closure of this module, for its caller to run in a task.
pub fn reader(path: String) -> fn() -> String with Fs = fn() -> String with Fs {
  match read_file(path) {
    Ok(s) => "ok ${s}",
    Err(e) => e,
  }
}

// Runs what its caller gives it: the caller's closure is the caller's code.
pub fn call[e](f: fn() -> String with e) -> String with e = f()
"#;

/// The program: each module's calls inside and outside its own lists,
/// the program's own, a closure of each kind, and tasks.
const MAIN: &str = r#"import "std/http"
import "github.com/test/alpha"
import "github.com/test/beta"

fn mine(url: String) -> String with Net = match http.fetch(url) {
  Ok(res) => "ok ${res.status}",
  Err(e) => "error: ${e}",
}

// A task of the program's that runs a closure it is given, on a fresh fiber.
fn run_it(f: fn() -> String with Fs) -> String with Fs = f()

// Small callers too: Wasmtime inlines a small callee only into a caller
// whose size and its own stay under a bound, and main is over it.
fn peek_a() -> Bool with Fs = alpha.peek("a/x.txt")
fn peek_b() -> Bool with Fs = alpha.peek("b/y.txt")

fn mine_read(path: String) -> String with Fs = match read_file(path) {
  Ok(s) => "ok ${s}",
  Err(e) => e,
}

pub fn main() with Stdio, Net, Fs, Spawn, Env {
  let urls = args()
  let a = urls.get(0).unwrap_or("")
  let b = urls.get(1).unwrap_or("")
  let p = urls.get(2).unwrap_or("")
  print(alpha.get(a))
  print(alpha.get(b))
  print(beta.get(b))
  print(beta.get(a))
  print(alpha.get(p))
  print(mine(a))
  print(mine(b))
  print(mine(p))
  print(alpha.read("a/x.txt"))
  print(alpha.read("b/y.txt"))
  print(beta.read("b/y.txt"))
  print(beta.read("a/x.txt"))
  print(alpha.read("p/z.txt"))
  print(mine_read("p/z.txt"))
  print(alpha.fold("a/x.txt", "b/y.txt"))
  print(alpha.fold("a/x.txt", "a/x.txt"))
  print(alpha.fold("b/y.txt", "a/x.txt"))
  print(alpha.call(fn() -> String with Fs { mine_read("p/z.txt") }))
  print(alpha.call(fn() -> String with Net { mine(p) }))
  print("${peek_a()} ${peek_b()} ${file_exists("b/y.txt")}")
  match alpha.try_read(1) {
    Ok(n) => print("read ${n}"),
    Err(k) => print("refused ${k}"),
  }
  match alpha.try_read(0) {
    Ok(n) => print("read ${n}"),
    Err(k) => print("refused ${k}"),
  }
  let v = spawn run_it(alpha.reader("b/y.txt"))
  print(v.join().unwrap_or("?"))
  let w = spawn run_it(alpha.reader("a/x.txt"))
  print(w.join().unwrap_or("?"))
  let t = spawn alpha.get(b)
  print(t.join().unwrap_or("?"))
  let u = spawn beta.get(b)
  print(u.join().unwrap_or("?"))
}
"#;

/// The project, its mirror and its servers.
pub struct Project {
    pub base: PathBuf,
    pub app: PathBuf,
    /// alpha's, beta's and the program's own.
    pub servers: Vec<Server>,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

impl Project {
    pub fn new(name: &str) -> Project {
        let base =
            std::env::temp_dir().join(format!("ayu-module-limits-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mirror = base.join("mirror");
        for m in ["alpha", "beta"] {
            let dir = mirror.join("github.com/test").join(m);
            std::fs::create_dir_all(&dir).unwrap();
            git(&dir, &["init", "-q"]);
            std::fs::write(
                dir.join("ayu.toml"),
                "[package]\nname = \"m\"\nayu = \"0.1\"\n",
            )
            .unwrap();
            std::fs::write(dir.join(format!("{m}.ayu")), MODULE).unwrap();
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-qm", "v1.0.0"]);
            git(&dir, &["tag", "v1.0.0"]);
        }
        let app = base.join("app");
        for (d, f, text) in [
            ("a", "x.txt", "x"),
            ("b", "y.txt", "y"),
            ("p", "z.txt", "z"),
        ] {
            std::fs::create_dir_all(app.join(d)).unwrap();
            std::fs::write(app.join(d).join(f), text).unwrap();
        }
        std::fs::write(
            app.join("ayu.toml"),
            "[package]\nname = \"app\"\nayu = \"0.1\"\n",
        )
        .unwrap();
        std::fs::write(app.join("main.ayu"), MAIN).unwrap();
        let project = Project {
            base,
            app,
            servers: vec![Server::new(), Server::new(), Server::new()],
        };
        let (ok, out, err) = project.ayu(
            &["get", "github.com/test/alpha", "github.com/test/beta"],
            &[],
        );
        assert!(ok, "{out}\n{err}");
        project.manifest(true);
        project
    }

    /// Writes `ayu.toml`: `[net]` and `[fs]` with every server and
    /// directory, and with `own`, each module given its own server and
    /// directory.
    pub fn manifest(&self, own: bool) {
        let [a, b, p] = [0, 1, 2].map(|i| self.servers[i].port);
        let dep = |m: &str, port: u16, dir: &str| {
            if own {
                format!(
                    "\"github.com/test/{m}\" = {{ version = \"v1.0.0\", caps = [\"Net\", \"Fs\"], connect = [\"127.0.0.1:{port}\"], read = [\"{dir}\"] }}\n"
                )
            } else {
                format!(
                    "\"github.com/test/{m}\" = {{ version = \"v1.0.0\", caps = [\"Net\", \"Fs\"] }}\n"
                )
            }
        };
        std::fs::write(
            self.app.join("ayu.toml"),
            format!(
                "[package]\nname = \"app\"\nayu = \"0.1\"\n\n\
                 [net]\nconnect = [\"127.0.0.1:{a}\", \"127.0.0.1:{b}\", \"127.0.0.1:{p}\"]\n\n\
                 [fs]\nread = [\"a\", \"b\", \"p\"]\n\n\
                 [dependencies]\n{}{}",
                dep("alpha", a, "a"),
                dep("beta", b, "b")
            ),
        )
        .unwrap();
    }

    /// The program's arguments: each server's URL.
    pub fn urls(&self) -> Vec<String> {
        self.servers
            .iter()
            .map(|s| format!("http://127.0.0.1:{}/", s.port))
            .collect()
    }

    /// The environment that finds the modules.
    pub fn env(&self) -> Vec<(String, String)> {
        vec![
            (
                "AYU_HOME".to_string(),
                self.base.join("home").display().to_string(),
            ),
            (
                "AYU_GIT_MIRROR".to_string(),
                format!("file://{}", self.base.join("mirror").display()),
            ),
        ]
    }

    /// Runs `ayu <args>` in the project, with `env`: (success, stdout,
    /// stderr).
    pub fn ayu(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
        self.command(Path::new(env!("CARGO_BIN_EXE_ayu")), args, env)
    }

    /// Runs `program <args>` in the project, with `env`.
    pub fn command(
        &self,
        program: &Path,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> (bool, String, String) {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(&self.app)
            .env("AYU_NO_CACHE", "1")
            .env_remove("AYU_ADMIN_PORT")
            .env_remove("AYU_RUNTIME");
        for (k, v) in self.env() {
            cmd.env(k, v);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// What [`MAIN`] prints with each module held to its own lists.
    pub fn held(&self) -> String {
        let [a, b, p] = [0, 1, 2].map(|i| self.servers[i].port);
        let alpha = "github.com/test/alpha";
        let beta = "github.com/test/beta";
        let refused = |m: &str, port: u16, own: u16| {
            format!(
                "error: {m} may not connect to 127.0.0.1:{port}: its connect in ayu.toml is (\"127.0.0.1:{own}\"); add \"127.0.0.1:{port}\" to the connect list of its entry (and of [net]) to allow it\n"
            )
        };
        let outside = |path: &str, m: &str, own: &str| {
            format!("{path} is outside {m}'s read ({own}) and write (none) in ayu.toml\n")
        };
        [
            "ok 200\n".to_string(),
            refused(alpha, b, a),
            "ok 200\n".to_string(),
            refused(beta, a, b),
            refused(alpha, p, a),
            "ok 200\nok 200\nok 200\n".to_string(),
            "ok x\n".to_string(),
            outside("b/y.txt", alpha, "a"),
            "ok y\n".to_string(),
            outside("a/x.txt", beta, "b"),
            outside("p/z.txt", alpha, "a"),
            "ok z\n".to_string(),
            outside("b/y.txt", alpha, "a"),
            "ok x\n".to_string(),
            outside("b/y.txt", alpha, "a"),
            "ok z\n".to_string(),
            "ok 200\n".to_string(),
            "true false true\n".to_string(),
            "refused 1\nread 1\n".to_string(),
            outside("b/y.txt", alpha, "a"),
            "ok x\n".to_string(),
            refused(alpha, b, a),
            "ok 200\n".to_string(),
        ]
        .concat()
    }
}
