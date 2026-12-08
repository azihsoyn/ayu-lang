//! Where the files are (SPEC §12.5): `[fs]` in `ayu.toml`, read when the
//! program is built, held by the host when it runs (on greent and on OS
//! threads, recorded and replayed; an executable's in `tests/exe.rs`),
//! checked against the dependencies' lists, and shown by `ayu caps`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A project in a directory of its own, removed when dropped.
struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Project {
    /// A project with this `ayu.toml` and `main.ayu`, and the directories
    /// `data`, `data2` and `out` with a file or two, and `secret.txt`.
    fn new(name: &str, toml: &str, main: &str) -> Project {
        let dir = std::env::temp_dir().join(format!("ayu-dirs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["data", "data2", "out"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("data/a.txt"), "a").unwrap();
        std::fs::write(dir.join("data2/b.txt"), "b").unwrap();
        std::fs::write(dir.join("secret.txt"), "secret").unwrap();
        std::fs::write(dir.join("ayu.toml"), toml).unwrap();
        std::fs::write(dir.join("main.ayu"), main).unwrap();
        Project(dir)
    }

    fn path(&self, p: &str) -> PathBuf {
        self.0.join(p)
    }

    /// Runs `ayu <args>` here, with `env`: (success, stdout, stderr).
    fn ayu_env(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ayu"));
        cmd.args(args)
            .current_dir(&self.0)
            .env("AYU_NO_CACHE", "1")
            .env_remove("AYU_ADMIN_PORT")
            .env_remove("AYU_RUNTIME");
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

    /// Runs `ayu <args> main.ayu` here.
    fn ayu(&self, args: &[&str]) -> (bool, String, String) {
        let mut all = args.to_vec();
        all.push("main.ayu");
        self.ayu_env(&all, &[])
    }
}

const MANIFEST: &str = "[package]\nname = \"dirs\"\nayu = \"0.1\"\n";

/// What the programs below use to show a result.
const SHOW: &str = r#"
fn show(r: Result[String, String]) -> String = match r {
  Ok(s) => "ok ${s}",
  Err(e) => e,
}

fn done(r: Result[(), String]) -> String = match r {
  Ok(_) => "ok",
  Err(e) => e,
}
"#;

/// A mistake in `[fs]` fails the build, and `ayu check`, saying where.
#[test]
fn fs_tables_are_checked_when_the_program_is_built() {
    let main = "pub fn main() with Stdio {\n  print(1)\n}\n";
    for (fs, wanted) in [
        (
            "[fs]\nread = \"data\"\n",
            "ayu.toml: [fs]: line 5: read must be a list of strings, as [\"data\", \"/etc/ssl/certs\"]",
        ),
        (
            "[fs]\nwrite = [\"\"]\n",
            "ayu.toml: [fs]: line 5: write: \"\" is not a directory: write \".\" for the directory the program starts in",
        ),
        (
            "[fs]\nexec = []\n",
            "ayu.toml: [fs]: line 5: [fs] has read and write, not \"exec\"",
        ),
    ] {
        let p = Project::new("parse", &format!("{MANIFEST}{fs}"), main);
        for cmd in ["check", "run", "build"] {
            let (ok, _, err) = p.ayu(&[cmd]);
            assert!(!ok, "{cmd} {fs}");
            assert!(err.contains(wanted), "{cmd}: {err}");
        }
    }
}

/// The program every runtime runs below: each `Fs` builtin inside and
/// outside the lists, in `main` and in a task.
fn held_program() -> String {
    format!(
        r#"{SHOW}
fn sized(path: String) -> String with Fs = match file_size(path) {{
  Ok((n, _)) => "ok ${{n}}",
  Err(e) => e,
}}

fn chunks(path: String) -> String with Fs = match fold_chunks(path, 0, fn(n: Int, chunk: Bytes) -> Step[Int] {{ Continue(n + 1) }}) {{
  Ok(n) => "ok ${{n}}",
  Err(e) => e,
}}

fn ranged_fold(path: String) -> String with Fs = match fold_range(path, 0, fn(n: Int, chunk: Bytes) -> Step[Int] {{ Continue(n + 1) }}, from: 0, len: 1) {{
  Ok(n) => "ok ${{n}}",
  Err(e) => e,
}}

// The version of a file inside, for a range of one outside: the range is
// checked itself.
fn ranged(path: String) -> String with Fs = match file_size("data/a.txt") {{
  Ok((_, version)) => match read_range(path, 0, 1, version: version) {{
    Ok(b) => "ok ${{b.len()}}",
    Err(e) => e,
  }},
  Err(e) => e,
}}

fn listed(path: String) -> String with Fs = match read_dir(path) {{
  Ok(names) => "ok ${{names.len()}}",
  Err(e) => e,
}}

// The new files of `write_chunks` in `out`.
fn new_files() -> Int with Fs = match read_dir("out") {{
  Ok(names) => names.filter(fn(n: String) -> Bool {{ n.ends_with(".ayu-new") }}).len(),
  Err(_) => -1,
}}

fn secret() -> String with Fs = show(read_file("secret.txt"))

pub fn main() with Stdio, Fs, Spawn {{
  print(show(read_file("data/a.txt")))
  print(show(read_file("data/../secret.txt")))
  print(show(read_file("data2/b.txt")))
  print("${{file_exists("secret.txt")}} ${{file_exists("data/a.txt")}} ${{file_exists("data/none.txt")}}")
  print(done(write_file("out/new.txt", "x")))
  print(show(read_file("out/new.txt")))
  print(done(write_file("data/new.txt", "x")))
  print(sized("secret.txt"))
  print(chunks("secret.txt"))
  print(ranged_fold("secret.txt"))
  print(ranged("secret.txt"))
  print(ranged("data/a.txt"))
  print(listed("."))
  print(listed("data"))
  print(done(write_chunks("out/rows.csv", 0, fn(i: Int) -> Option[(Bytes, Int)] with Fs, Stdio {{
    if i == 1 {{
      print("new files in out: ${{new_files()}}")
    }}
    if i < 2 {{ Some(("row ${{i}}\n".to_bytes(), i + 1)) }} else {{ None }}
  }})))
  print("new files in out: ${{new_files()}}")
  print(done(write_chunks("rows.csv", 0, fn(i: Int) -> Option[(Bytes, Int)] {{ None }})))
  let t = spawn secret()
  print(t.join().unwrap_or("?"))
}}
"#
    )
}

/// What [`held_program`] prints under `read = ["data"]`, `write = ["out"]`.
const HELD: &str = "ok a\n\
data/../secret.txt is outside [fs] read (data) and write (out)\n\
data2/b.txt is outside [fs] read (data) and write (out)\n\
false true false\n\
ok\n\
ok x\n\
data/new.txt is outside [fs] write (out)\n\
secret.txt is outside [fs] read (data) and write (out)\n\
secret.txt is outside [fs] read (data) and write (out)\n\
secret.txt is outside [fs] read (data) and write (out)\n\
secret.txt is outside [fs] read (data) and write (out)\n\
ok 1\n\
. is outside [fs] read (data) and write (out)\n\
ok 1\n\
new files in out: 1\n\
ok\n\
new files in out: 0\n\
rows.csv is outside [fs] write (out)\n\
secret.txt is outside [fs] read (data) and write (out)\n";

/// Every `Fs` builtin is held to `[fs]`, by whole directories, after `..`
/// is resolved; write implies read, and read does not imply write. The
/// same on greent and on OS threads. A refusal is recorded as the error it
/// was, and a replay gives it back without the files, and without
/// checking again: with `data` gone, it still replays.
#[test]
fn every_fs_call_is_held_to_the_directories() {
    let p = Project::new(
        "held",
        &format!("{MANIFEST}\n[fs]\nread = [\"data\"] # inputs\nwrite = [\"out\"]\n"),
        &held_program(),
    );
    for env in [&[][..], &[("AYU_RUNTIME", "threads")][..]] {
        let _ = std::fs::remove_file(p.path("out/new.txt"));
        let _ = std::fs::remove_file(p.path("out/rows.csv"));
        let (ok, out, err) = p.ayu_env(&["run", "main.ayu"], env);
        assert!(ok, "{env:?}: {err}");
        assert_eq!(out, HELD, "{env:?}: {err}");
        assert_eq!(
            std::fs::read_to_string(p.path("out/rows.csv")).unwrap(),
            "row 0\nrow 1\n"
        );
        assert!(!p.path("data/new.txt").exists());
        assert!(!p.path("rows.csv").exists());
    }
    // Recorded, then replayed where the directories are gone.
    let rec = std::env::temp_dir().join(format!("ayu-dirs-held-{}.ayurec", std::process::id()));
    let rec = rec.to_str().unwrap();
    let (ok, out, err) = p.ayu(&["run", &format!("--record={rec}")]);
    assert!(ok, "{err}");
    assert_eq!(out, HELD);
    std::fs::remove_dir_all(p.path("data")).unwrap();
    std::fs::remove_dir_all(p.path("out")).unwrap();
    let (ok, replayed, err) = p.ayu_env(&["replay", rec], &[]);
    let _ = std::fs::remove_file(rec);
    assert!(ok, "{replayed}\n{err}");
    assert_eq!(replayed, HELD);
    assert!(err.contains("the run matched the recording"), "{err}");
    // Run again, `data` being gone stops the start, naming it.
    let (ok, _, err) = p.ayu(&["run"]);
    assert!(!ok);
    assert!(
        err.contains(
            "[fs] in ayu.toml lists \"data\" under read, but there is no such directory in "
        ),
        "{err}"
    );
}

/// A link inside a listed directory that leads outside is refused, for
/// reading and for writing; one that stays inside is followed.
#[cfg(unix)]
#[test]
fn links_out_of_the_directories_are_refused() {
    let main = format!(
        r#"{SHOW}
pub fn main() with Stdio, Fs {{
  print(show(read_file("data/escape.txt")))
  print(show(read_file("data/up/secret.txt")))
  print(show(read_file("data/inside.txt")))
  print(done(write_file("out/escape.txt", "overwritten")))
  print(done(write_file("out/nowhere.txt", "made")))
  print(done(write_chunks("out/escape.txt", 0, fn(i: Int) -> Option[(Bytes, Int)] {{ None }})))
}}
"#
    );
    let p = Project::new(
        "links",
        &format!("{MANIFEST}\n[fs]\nread = [\"data\"]\nwrite = [\"out\"]\n"),
        &main,
    );
    let link = |to: &str, at: &str| std::os::unix::fs::symlink(to, p.path(at)).unwrap();
    link("../secret.txt", "data/escape.txt");
    link("..", "data/up");
    link("a.txt", "data/inside.txt");
    link("../secret.txt", "out/escape.txt");
    link("../made.txt", "out/nowhere.txt");
    let (ok, out, err) = p.ayu(&["run"]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "data/escape.txt is outside [fs] read (data) and write (out)\n\
         data/up/secret.txt is outside [fs] read (data) and write (out)\n\
         ok a\n\
         out/escape.txt is outside [fs] write (out)\n\
         out/nowhere.txt is outside [fs] write (out)\n\
         out/escape.txt is outside [fs] write (out)\n"
    );
    assert_eq!(
        std::fs::read_to_string(p.path("secret.txt")).unwrap(),
        "secret"
    );
    assert!(!p.path("made.txt").exists());
}

/// Without `[fs]` nothing is held; with an empty `[fs]`, every file is.
#[test]
fn no_fs_means_no_limit_and_an_empty_one_means_none() {
    let main = format!(
        "{SHOW}\npub fn main() with Stdio, Fs {{\n  print(show(read_file(\"secret.txt\")))\n  print(show(read_file(\"data/a.txt\")))\n  print(done(write_file(\"out/x.txt\", \"x\")))\n}}\n"
    );
    let p = Project::new("none", MANIFEST, &main);
    let (ok, out, err) = p.ayu(&["run"]);
    assert!(ok, "{err}");
    assert_eq!(out, "ok secret\nok a\nok\n");
    let p = Project::new("empty", &format!("{MANIFEST}\n[fs]\nread = []\n"), &main);
    let (ok, out, err) = p.ayu(&["run"]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "secret.txt is outside [fs] read (none)\n\
         data/a.txt is outside [fs] read (none)\n\
         out/x.txt is outside [fs] write (none)\n"
    );
}

/// `ayu test` is not held to `[fs]`: tests make files of their own.
#[test]
fn tests_are_not_held_to_fs() {
    let main = "fn secret() -> String with Fs = read_file(\"secret.txt\").unwrap_or(\"refused\")\n\
                test \"reads outside the lists\" with Fs {\n  assert_eq(secret(), \"secret\")\n}\n";
    let p = Project::new("test", &format!("{MANIFEST}\n[fs]\nread = []\n"), main);
    let (ok, out, err) = p.ayu(&["test"]);
    assert!(ok, "{out}\n{err}");
}

/// A dependency's `read` and `write` must be within the program's `[fs]`:
/// the build fails naming both, before anything is fetched.
#[test]
fn dependencies_outside_the_programs_directories_fail_the_build() {
    let main = "pub fn main() with Stdio {\n  print(1)\n}\n";
    let dep = |entry: &str| {
        format!(
            "{MANIFEST}\n[fs]\nread = [\"data\", \"/etc/ssl/certs\"]\nwrite = [\"out\"]\n\n[dependencies]\n\"github.com/example/csv\" = {entry}\n"
        )
    };
    for (entry, wanted) in [
        (
            "{ version = \"v1.0.0\", caps = [\"Fs\"], read = [\"data/in\", \"secrets\"] }",
            "ayu.toml: github.com/example/csv is given read \"secrets\", which is not within a directory the program's [fs] lists under read or write: add \"secrets\" to read under [fs], or take it out of the dependency's entry",
        ),
        (
            "{ version = \"v1.0.0\", caps = [\"Fs\"], read = [\"data/../secret.txt\"] }",
            "is given read \"data/../secret.txt\", which is not within",
        ),
        (
            "{ version = \"v1.0.0\", caps = [\"Fs\"], read = [\"data2\"] }",
            "is given read \"data2\", which is not within",
        ),
        (
            "{ version = \"v1.0.0\", caps = [\"Fs\"], write = [\"data\"] }",
            "is given write \"data\", which is not within a directory the program's [fs] lists under write: add \"data\" to write under [fs]",
        ),
    ] {
        let p = Project::new("deps", &dep(entry), main);
        let (ok, _, err) = p.ayu(&["build"]);
        assert!(!ok);
        assert!(err.contains(wanted), "{entry}: {err}");
    }
    // Within it, the build goes on to what it needs next: the lock.
    let p = Project::new(
        "deps-within",
        &dep(
            "{ version = \"v1.0.0\", caps = [\"Fs\"], read = [\"./data/in\", \"out\", \"/etc/ssl/certs\"], write = [\"out/csv\"] }",
        ),
        main,
    );
    let (ok, _, err) = p.ayu(&["build"]);
    assert!(!ok);
    assert!(err.contains("ayu.lock does not have it"), "{err}");
}

/// `ayu caps` ends with the program's `[fs]`, in text and in JSON.
#[test]
fn caps_shows_the_directories() {
    let main = format!(
        "{SHOW}\npub fn main() with Stdio, Fs {{\n  print(show(read_file(\"data/a.txt\")))\n}}\n"
    );
    let p = Project::new(
        "caps",
        &format!("{MANIFEST}\n[fs]\nread = [\"data\", \"/etc/ssl/certs\"]\nwrite = [\"out\"]\n"),
        &main,
    );
    let (ok, out, err) = p.ayu(&["caps"]);
    assert!(ok, "{err}");
    assert!(
        out.ends_with(
            "\nfs ([fs] in ayu.toml: the host refuses any other file; write implies read):\n  read   \"data\", \"/etc/ssl/certs\"\n  write  \"out\"\n"
        ),
        "{out}"
    );
    let (ok, json, err) = p.ayu(&["caps", "--json"]);
    assert!(ok, "{err}");
    let v = ayu::json::parse(&json).unwrap();
    assert_eq!(
        v.get("fs").unwrap().render(),
        r#"{"read":["data","/etc/ssl/certs"],"write":["out"]}"#
    );
    // Without [fs], nothing limits it, and the JSON says so.
    let p = Project::new("caps-none", MANIFEST, &main);
    let (_, out, _) = p.ayu(&["caps"]);
    assert!(
        out.ends_with(
            "\nfs: no [fs] in ayu.toml, so the host does not limit which files the program reads and writes\n"
        ),
        "{out}"
    );
    let (_, json, _) = p.ayu(&["caps", "--json"]);
    assert!(json.trim_end().ends_with(",\"fs\":null}"), "{json}");
}

/// The threads of a run in this process (`run_with`), on greent and on
/// OS threads, find `[fs]` from the module: here with absolute directories.
#[test]
fn fs_holds_every_task_on_both_runtimes() {
    use ayu::runtime::{RunOptions, run_with};
    let p = Project::new("tasks", MANIFEST, "");
    let data = p.path("data").display().to_string();
    let secret = p.path("secret.txt").display().to_string();
    let dirs = ayu::dirs::read(&format!("[fs]\nread = [{data:?}]\n"))
        .unwrap()
        .unwrap();
    let src = format!(
        "{SHOW}\nfn load(path: String) -> String with Fs = show(read_file(path))\n\
         pub fn main() with Fs, Spawn, Stdio {{\n  \
           let a = spawn load({:?})\n  let b = spawn load({secret:?})\n  \
           print(a.join().unwrap_or(\"?\"))\n  print(b.join().unwrap_or(\"?\"))\n}}\n",
        Path::new(&data).join("a.txt").display().to_string()
    );
    let wasm = ayu::dirs::embed(ayu::compile(&src).unwrap(), &dirs);
    for greent in [true, false] {
        let options = RunOptions {
            greent,
            ..RunOptions::default()
        };
        let (_, host) = run_with(&wasm, "main", &[], options).unwrap();
        let out: Vec<String> = host.output.iter().map(|v| v.to_string()).collect();
        assert_eq!(
            out,
            [
                "ok a".to_string(),
                format!("{secret} is outside [fs] read ({data})")
            ],
            "greent: {greent}"
        );
    }
}
