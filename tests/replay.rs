//! Counterfactual replay: `ayu replay <recording> --override` and `--inject`
//! (SPEC §12.8), on recorded runs and on recordings written here, which
//! need no database or client.

use std::path::{Path, PathBuf};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("ayu-cf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().to_string()
    }

    fn write(&self, file: &str, text: &str) -> String {
        std::fs::write(self.0.join(file), text).unwrap();
        self.path(file)
    }

    /// Runs `ayu` here with `env`: (success, stdout, stderr).
    fn ayu(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .current_dir(&self.0)
            .env("AYU_NO_CACHE", "1")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// `ayu` that must succeed: its stdout.
    fn ok(&self, args: &[&str]) -> String {
        let (ok, out, err) = self.ayu(args, &[]);
        assert!(ok, "ayu {args:?} failed:\n{out}\n{err}");
        out
    }

    /// `ayu` that must fail: its stderr.
    fn fails(&self, args: &[&str]) -> String {
        let (ok, out, err) = self.ayu(args, &[]);
        assert!(!ok, "ayu {args:?} succeeded:\n{out}");
        err
    }
}

fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "-".to_string();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A recording of `program` with the events `events`, written as
/// `ayu run --record` writes them: the module is the one it would record.
fn recording(dir: &Dir, program: &str, file: &str, events: &[String]) -> String {
    let mut files = Vec::new();
    let typed = ayu::check_path(Path::new(program), ayu::Mode::Build, &mut files)
        .unwrap_or_else(|e| panic!("{}", ayu::package::describe(&files, &e)));
    let options = ayu::codegen::Options {
        record: true,
        trace: true,
        ..ayu::codegen::Options::default()
    };
    let wasm = ayu::generate_with(&typed, options);
    let mut text = format!("ayu-recording 2\nentry main \nmodule {}\n", hex(&wasm));
    for e in events {
        text.push_str(e);
        text.push('\n');
    }
    text.push_str("E\n");
    dir.write(file, &text)
}

/// A recorded call that answered `ret`, with `bytes` or a network error.
fn call(name: &str, ret: i64, bytes: &str, error: Option<&str>) -> String {
    let error = error.map_or("-".to_string(), |e| hex(e.as_bytes()));
    format!("N 0 {name} {ret} {} {error}", hex(bytes.as_bytes()))
}

fn printed(text: &str) -> String {
    format!("O 0 {}", hex(text.as_bytes()))
}

const CONFIG: &str = r#"
fn load(path: String) -> String with Fs {
  match read_file(path) {
    Ok(text) => text
    Err(e) => "unreadable: ${e}"
  }
}

pub fn main() with Stdio, Env, Fs {
  let path = env_var("CONFIG").unwrap_or("a.txt")
  let text = load(path)
  print("config ${text}")
  match write_file(path + ".out", "copy of ${text}") {
    Ok(_) => print("wrote")
    Err(e) => print("write failed: ${e}")
  }
}
"#;

/// A run recorded for real, replayed with its answers changed.
#[test]
fn overrides_change_what_the_program_saw() {
    let dir = Dir::new("override");
    let program = dir.write("config.ayu", CONFIG);
    dir.write("a.txt", "hello");
    let (ok, out, err) = dir.ayu(
        &["run", &program, "--record=run.ayurec"],
        &[("CONFIG", "a.txt")],
    );
    assert!(ok, "{err}");
    assert_eq!(out, "config hello\nwrote\n");
    std::fs::remove_file(dir.0.join("a.txt.out")).unwrap();

    // The calls that can be changed, by their selectors. The environment's
    // answers are not shown.
    let list = dir.ok(&["replay", "run.ayurec", "--list"]);
    let lines: Vec<&str> = list.lines().map(str::trim_end).collect();
    assert_eq!(
        lines[0].split_whitespace().collect::<Vec<_>>(),
        ["selector", "task", "call", "answer"]
    );
    assert!(
        lines[1].starts_with("env.lookup#1  0     env.lookup(\"CONFIG\")"),
        "{list}"
    );
    assert!(lines[1].ends_with("***"), "{list}");
    assert!(
        lines[2].contains("fs.read(\"a.txt\")") && lines[2].ends_with("\"hello\""),
        "{list}"
    );
    assert!(
        lines[3].contains("fs.write(\"a.txt.out\")") && lines[3].ends_with("ok"),
        "{list}"
    );
    let json = dir.ok(&["replay", "run.ayurec", "--list", "--json"]);
    assert!(json.contains(r#""selector":"fs.write#1","task":"0","call":"fs.write","nth":1,"nth_in_task":1,"asked":"\"a.txt.out\"","answer":"ok","faults":["error:<message>"]"#), "{json}");

    // A faithful replay is unchanged.
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(out, "config hello\nwrote\n");

    // Another file's contents, and a write that fails.
    let report = dir.ok(&[
        "replay",
        "run.ayurec",
        "--override",
        "fs.read#1=bye",
        "--inject=fs.write=error:disk full",
    ]);
    assert!(
        report.contains("fs.read#1 (task 0): \"hello\" -> \"bye\"  (overridden)"),
        "{report}"
    );
    assert!(
        report.contains("fs.write#1 (task 0): ok -> error:disk full  (injected)"),
        "{report}"
    );
    assert!(
        report.contains("recorded (a faithful replay):\n  | config hello\n  | wrote\n  returned\n"),
        "{report}"
    );
    assert!(
        report
            .contains("counterfactual:\n  | config bye\n  | write failed: disk full\n  returned\n"),
        "{report}"
    );
    assert!(report.contains("writes that wrote something else (the recorded answer was kept):\n  fs.write#1 (task 0): recorded \"copy of hello\", now \"copy of bye\"\n"), "{report}");
    assert!(
        report.ends_with("the output differs from line 1; 1 write(s) differ\n"),
        "{report}"
    );
    // Nothing real happened.
    assert!(!dir.0.join("a.txt.out").exists());

    // No change at all is the faithful replay.
    let same = dir.ok(&["replay", "run.ayurec", "--override", "fs.read#1=hello"]);
    assert!(same.ends_with("the same outcome as recorded\n"), "{same}");

    // The counterfactual run is recorded, and replays exactly.
    let json = dir.ok(&[
        "replay",
        "run.ayurec",
        "--override",
        "fs.read=bye",
        "--json",
        "--record=bye.ayurec",
    ]);
    assert!(json.contains(r#""counterfactual":{"output":["config bye","wrote"],"result":null,"failure":null,"cut_short":false}"#), "{json}");
    assert!(json.contains(r#""unmodeled":null"#), "{json}");
    let (ok, out, err) = dir.ayu(&["replay", "bye.ayurec"], &[]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(out, "config bye\nwrote\n");
    // ...and `ayu why` explains it.
    let why = dir.ok(&[
        "why",
        "bye.ayurec",
        "config.ayu",
        "--output",
        "1",
        "--depth",
        "2",
    ]);
    assert!(why.starts_with("why output #1 is \"config bye\""), "{why}");
}

/// After a change the program asks for something the recording has no
/// answer for: the replay stops there, and makes no call.
#[test]
fn a_call_the_recording_has_no_answer_for_stops_the_replay() {
    let dir = Dir::new("unmodeled");
    let program = dir.write("config.ayu", CONFIG);
    dir.write("a.txt", "hello");
    dir.write("b.txt", "the other file");
    let (ok, _, err) = dir.ayu(
        &["run", &program, "--record=run.ayurec"],
        &[("CONFIG", "a.txt")],
    );
    assert!(ok, "{err}");
    let report = dir.ok(&["replay", "run.ayurec", "--override", "env.lookup=b.txt"]);
    // The value given is shown; the recorded one is not.
    assert!(
        report.contains("env.lookup#1 (task 0): *** -> \"b.txt\""),
        "{report}"
    );
    assert!(
        report.contains(r#"failed: runtime error: unmodeled call: the run left the recording at fs.read("b.txt") in task 0, where the recording has fs.read("a.txt") (fs.read#1) in read_file <- load <- main"#),
        "{report}"
    );
    assert!(
        report.contains("the run left the recording (an unmodeled call)"),
        "{report}"
    );
    assert!(!report.contains("the other file"), "{report}");
    assert!(!dir.0.join("b.txt.out").exists());
    let json = dir.ok(&[
        "replay",
        "run.ayurec",
        "--override",
        "env.lookup=b.txt",
        "--json",
    ]);
    assert!(json.contains(r#""unmodeled":"unmodeled call: the run left the recording at fs.read(\"b.txt\") in task 0"#), "{json}");
}

/// Changes that cannot be made are refused before anything runs.
#[test]
fn changes_a_call_cannot_have_are_rejected() {
    let dir = Dir::new("rejected");
    let program = dir.write("config.ayu", CONFIG);
    dir.write("a.txt", "hello");
    let (ok, _, err) = dir.ayu(&["run", &program, "--record=run.ayurec"], &[]);
    assert!(ok, "{err}");
    let rec = "run.ayurec";
    let err = dir.fails(&["replay", rec, "--inject", "fs.read=timeout"]);
    assert!(
        err.contains("fs.read cannot return `timeout`: what it can return is error:<message>"),
        "{err}"
    );
    let err = dir.fails(&["replay", rec, "--inject", "fs.read=cancelled"]);
    assert!(err.contains("fs.read cannot return `cancelled`"), "{err}");
    let err = dir.fails(&["replay", rec, "--inject", "fs.read=error"]);
    assert!(err.contains("say what failed"), "{err}");
    let err = dir.fails(&["replay", rec, "--inject", "clock.now=timeout"]);
    assert!(
        err.contains("clock.now cannot fail in a way the program handles"),
        "{err}"
    );
    let err = dir.fails(&["replay", rec, "--override", "clock.now=5"]);
    assert!(err.contains("the recording has no clock.now call"), "{err}");
    let err = dir.fails(&["replay", rec, "--override", "log.write=x"]);
    assert!(err.contains("log.write cannot be changed"), "{err}");
    let err = dir.fails(&["replay", rec, "--override", "fs.reed=x"]);
    assert!(err.contains("fs.reed is not a call this recording has, or one that can be changed; it has env.lookup, fs.read, fs.write"), "{err}");
    let err = dir.fails(&["replay", rec, "--override", "fs.read#2=x"]);
    assert!(
        err.contains("the recording has 1 fs.read call: there is no #2"),
        "{err}"
    );
    let err = dir.fails(&["replay", rec, "--override", "fs.write=done"]);
    assert!(err.contains("fs.write answers only `ok`"), "{err}");
    let err = dir.fails(&[
        "replay",
        rec,
        "--override",
        "fs.read=a",
        "--override",
        "fs.read#*=b",
    ]);
    assert!(err.contains("fs.read#1 is changed twice"), "{err}");
    let err = dir.fails(&["replay", rec, "--override", "fs.read"]);
    assert!(err.contains("expected <selector>=<value>"), "{err}");
}

const SIGNUP: &str = r#"
import "std/db"

pub fn main() with Stdio, Db, Env {
  let url = Secret.new(env_var("DATABASE_URL").unwrap_or(""))
  match db.open(url) {
    Ok(pool) => match pool.run(t"insert into users (email) values (${"a@example.com"})") {
      Ok(n) => print("inserted ${n}")
      Err(db.Unique(c)) => print("taken: ${c}")
      Err(db.Cancelled) => print("cancelled")
      Err(db.Connect(why)) => print("not sent: ${why}")
      Err(db.Lost(why)) => print("may have run: ${why}")
      Err(e) => print("failed: ${e}")
    }
    Err(e) => print("no database: ${e}")
  }
}
"#;

/// A unique violation injected into a recorded insert takes the program's
/// `db.Unique` branch. The recording is written here, so no database is
/// needed.
#[test]
fn a_unique_violation_takes_the_unique_branch() {
    let dir = Dir::new("unique");
    let program = dir.write("signup.ayu", SIGNUP);
    let events = [
        call("env.lookup", 18, "postgres://db/shop", None),
        call("db.open", 1, "", None),
        call("db.exec", 1, "", None),
        printed("inserted 1"),
    ];
    let rec = recording(&dir, &program, "signup.ayurec", &events);
    let (ok, out, err) = dir.ayu(&["replay", &rec], &[]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(out, "inserted 1\n");
    let list = dir.ok(&["replay", &rec, "--list"]);
    // A recording without what calls were asked shows `…`.
    assert!(list.contains("db.exec#1     0     db.exec(…)"), "{list}");
    let report = dir.ok(&[
        "replay",
        &rec,
        "--inject",
        "db.exec#1=unique:users_email_key",
    ]);
    assert!(
        report.contains("counterfactual:\n  | taken: users_email_key\n  returned\n"),
        "{report}"
    );
    let report = dir.ok(&["replay", &rec, "--inject", "db.exec=cancelled"]);
    assert!(
        report.contains("counterfactual:\n  | cancelled\n"),
        "{report}"
    );
    let report = dir.ok(&["replay", &rec, "--inject", "db.exec=timeout"]);
    assert!(
        report.contains("| failed: the statement took too long"),
        "{report}"
    );
    let report = dir.ok(&["replay", &rec, "--override", "db.exec=3"]);
    assert!(report.contains("| inserted 3"), "{report}");
    // The driver's own JSON, as recorded.
    let report = dir.ok(&[
        "replay",
        &rec,
        "--inject",
        r#"db.exec=error:{"kind":"query","code":"42P01","message":"relation \"users\" does not exist"}"#,
    ]);
    assert!(
        report.contains(r#"| failed: relation "users" does not exist (42P01)"#),
        "{report}"
    );
    // A connection lost under a statement is not one that could not be made:
    // the statement may have run. The server's word that it is going away is
    // the same.
    for (error, said) in [
        (
            r#"{"kind":"connect","message":"refused"}"#,
            "| not sent: refused",
        ),
        (
            r#"{"kind":"connect","code":"57P03","message":"starting up"}"#,
            "| not sent: starting up",
        ),
        (
            r#"{"kind":"connection","message":"connection closed"}"#,
            "| may have run: connection closed",
        ),
        (
            r#"{"kind":"query","code":"57P01","message":"shutting down"}"#,
            "| may have run: shutting down",
        ),
        (
            r#"{"kind":"query","code":"08006","message":"failure"}"#,
            "| may have run: failure",
        ),
    ] {
        let report = dir.ok(&[
            "replay",
            &rec,
            "--inject",
            &format!("db.exec=error:{error}"),
        ]);
        assert!(report.contains(said), "{error}: {report}");
    }
    let err = dir.fails(&["replay", &rec, "--inject", "db.open=unique"]);
    assert!(err.contains("db.open cannot return `unique`"), "{err}");
    let err = dir.fails(&["replay", &rec, "--override", "db.exec=many"]);
    assert!(err.contains("db.exec answers a number"), "{err}");
}

/// A database URL is recorded without its password, and a replay cannot
/// show it.
#[test]
fn recordings_leave_out_a_database_password() {
    let dir = Dir::new("password");
    let program = dir.write("signup.ayu", SIGNUP);
    let (_, out, _) = dir.ayu(
        &["run", &program, "--record=run.ayurec"],
        &[("DATABASE_URL", "postgres://ayu:hunter2@127.0.0.1:1/shop")],
    );
    assert!(out.starts_with("no database"), "{out}");
    let text = std::fs::read_to_string(dir.0.join("run.ayurec")).unwrap();
    let list = dir.ok(&["replay", "run.ayurec", "--list"]);
    assert!(
        list.contains(r#"db.open("postgres://ayu:***@127.0.0.1:1/shop""#),
        "{list}"
    );
    assert!(!list.contains("hunter2"), "{list}");
    // The program makes the URL a `Secret`, so the environment's answer is
    // sealed, and `db.open` asks without the password: it is nowhere in the
    // recording. A replay is given the URL back.
    assert!(!text.contains(&hex(b"hunter2")), "{text}");
    let asked = text.lines().find(|l| l.starts_with("N 0 db.open")).unwrap();
    assert!(!asked.contains(&hex(b"hunter2")), "{asked}");
    let report = dir.ok(&[
        "replay",
        "run.ayurec",
        "--override",
        "env.lookup#1=postgres://ayu:hunter2@127.0.0.1:1/shop",
        "--override",
        "db.open=1",
    ]);
    assert!(!report.contains("hunter2"), "{report}");
    assert!(report.contains("unmodeled call: the run left the recording in task 0, which waits for the result of db.exec(1, \"insert into users (email) values ($1)\""), "{report}");
}

const SERVER: &str = r#"
pub fn main() with Net, Stdio {
  match listen(8080) {
    Ok(l) => match l.accept() {
      Ok(c) => {
        c.set_deadline(Duration.ms(1000))
        match c.read() {
          Ok(text) => {
            print("got ${text}")
            let _ = c.write("echo ${text}")
          }
          Err(e) => print("gave up: ${e}")
        }
        c.close()
      }
      Err(e) => print(e)
    }
    Err(e) => print(e)
  }
}
"#;

/// A read that timed out, or was cancelled, instead of what the client sent.
#[test]
fn network_reads_time_out_or_are_cancelled() {
    let dir = Dir::new("net");
    let program = dir.write("server.ayu", SERVER);
    let events = [
        call("listen", 1, "", None),
        call("accept", 2, "", None),
        call("set_deadline", 0, "", None),
        call("read", 2, "hi", None),
        printed("got hi"),
        call("write", 0, "", None),
    ];
    let rec = recording(&dir, &program, "server.ayurec", &events);
    let (ok, out, err) = dir.ayu(&["replay", &rec], &[]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(out, "got hi\n");
    // The program takes its error arm, and makes no write the recording
    // would have to answer: the replay ends where the recorded run did.
    let report = dir.ok(&["replay", &rec, "--inject", "read#1=timeout"]);
    assert!(
        report.contains(
            "read#1 (task 0): \"hi\" -> error:read: the connection's deadline passed  (injected)"
        ),
        "{report}"
    );
    assert!(
        report.contains(
            "counterfactual:\n  | gave up: read: the connection's deadline passed\n  returned\n"
        ),
        "{report}"
    );
    let report = dir.ok(&["replay", &rec, "--inject", "0/read=cancelled"]);
    assert!(
        report.contains("counterfactual:\n  | gave up: cancelled\n"),
        "{report}"
    );
    let report = dir.ok(&["replay", &rec, "--inject", "read=error:connection reset"]);
    assert!(report.contains("| gave up: connection reset"), "{report}");
    // What a write wrote does not decide its answer: a different response
    // keeps the recorded answer and is reported.
    let report = dir.ok(&["replay", &rec, "--override", "read=HI"]);
    assert!(report.contains("| got HI"), "{report}");
    let err = dir.fails(&["replay", &rec, "--inject", "accept=timeout"]);
    assert!(
        err.contains(
            "accept cannot return `timeout`: what it can return is error:<message>, cancelled"
        ),
        "{err}"
    );
    let err = dir.fails(&["replay", &rec, "--inject", "1/read=timeout"]);
    assert!(
        err.contains("the recording has no read call in task 1"),
        "{err}"
    );
}

/// Cancellations that timing decides: a `cancel` from another thread seen
/// by a `recv` and by a loop that counts until `cancelled()`, a school's
/// deadline ending a `sleep`, such a loop and a `recv`, and (in `waits`)
/// a `join` and an unbuffered `send`'s wait for its value to be taken.
const CANCELS: &str = include_str!("data/cancels.ayu");

/// A replay gives every check of a cancellation the answer it had in the
/// recorded run, so what timing decided then is decided the same way in
/// every replay (SPEC §8.2, §12.8).
#[test]
fn cancellations_and_deadlines_replay_exactly() {
    let dir = Dir::new("cancels");
    let program = dir.write("cancels.ayu", CANCELS);
    for (entry, file, kind) in [("main", "c.ayurec", "check"), ("waits", "w.ayurec", "wait")] {
        let record = format!("--record={file}");
        let (ok, recorded, err) = dir.ayu(&["run", &program, entry, &record], &[]);
        assert!(ok, "{recorded}\n{err}");
        let text = std::fs::read_to_string(dir.0.join(file)).unwrap();
        assert!(text.starts_with("ayu-recording 2\n"));
        let decided: Vec<&str> = text.lines().filter(|l| l.starts_with("C ")).collect();
        assert!(
            decided.iter().any(|l| l.ends_with(kind)),
            "{entry}: {decided:?}"
        );
        for _ in 0..20 {
            let (ok, out, err) = dir.ayu(&["replay", file], &[]);
            assert!(ok && err.contains("the run matched the recording"), "{err}");
            assert_eq!(out, recorded, "{entry}");
        }
    }
}

/// A recording made before cancellations were recorded (`ayu-recording 1`,
/// by the `ayu` before them, of a task that sends twice on an unbuffered
/// channel to `main`, then `env_var("GREETING")`) still replays, with a
/// warning. (Its module has no `ayu:replay.cancelled`: a cancellation in
/// such a recording is decided by timing, as it was then.)
#[test]
fn a_recording_without_cancellations_still_replays() {
    let dir = Dir::new("v1");
    let rec = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/v1_threads.recording");
    let (ok, out, err) = dir.ayu(&["replay", rec.to_str().unwrap()], &[]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(out, "Ok(20) Ok(22) Ok(Ok(2))\nhello\n");
    assert!(
        err.contains("warning: this recording was made before cancellations were recorded"),
        "{err}"
    );
}

/// A recording of the lines written before files were read in pieces
/// (SPEC §12.8): a file read whole, its bytes in the line, and no
/// arguments kept, still replays, with no blobs beside it.
#[test]
fn a_recording_from_before_pieces_still_replays() {
    let dir = Dir::new("before-pieces");
    let program = dir.write("config.ayu", CONFIG);
    let rec = recording(
        &dir,
        &program,
        "old.ayurec",
        &[
            call("env.lookup", -1, "", None),
            call("fs.read", 5, "hello", None),
            printed("config hello"),
            call("fs.write", 0, "", None),
            printed("wrote"),
        ],
    );
    let (ok, out, err) = dir.ayu(&["replay", &rec], &[]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(out, "config hello\nwrote\n");
    assert!(!dir.0.join("old.blobs").exists());
}

const SECRETS: &str = r#"
pub fn main() with Stdio, Env {
  let key = env_var("API_KEY").unwrap_or("none")
  print("greeting ${env_var("GREETING").unwrap_or("none")}")
  print("key has ${key.len()} characters")
}
"#;

/// `AYU_RECORD_REDACT` keeps the values of the variables it names out of a
/// recording; a replay that reads one stops, unless `--override` gives it.
#[test]
fn redacted_variables_are_left_out_of_a_recording() {
    let dir = Dir::new("redact");
    let program = dir.write("secrets.ayu", SECRETS);
    let (ok, out, err) = dir.ayu(
        &["run", &program, "--record=s.ayurec"],
        &[
            ("API_KEY", "s3cret-value"),
            ("GREETING", "hello"),
            ("AYU_RECORD_REDACT", "DB_PASSWORD, API_KEY"),
        ],
    );
    assert!(ok, "{err}");
    assert_eq!(out, "greeting hello\nkey has 12 characters\n");
    let text = std::fs::read_to_string(dir.0.join("s.ayurec")).unwrap();
    assert!(!text.contains(&hex(b"s3cret-value")), "{text}");
    assert!(text.contains(&hex(b"hello")));
    let err = dir.fails(&["replay", "s.ayurec"]);
    assert!(
        err.contains(r#"env.lookup("API_KEY") in task 0 read a value that was redacted in the recording (AYU_RECORD_REDACT): give it with `ayu replay <recording> --override env.lookup#1=<value>`"#),
        "{err}"
    );
    let list = dir.ok(&["replay", "s.ayurec", "--list"]);
    assert!(list.contains("redacted"), "{list}");
    let report = dir.ok(&["replay", "s.ayurec", "--override", "env.lookup#1=abc"]);
    assert!(
        report.contains("counterfactual:\n  | greeting hello\n  | key has 3 characters\n"),
        "{report}"
    );
}

/// What `secure_bytes` drew is never in a recording, and a replay asks for
/// it; what `random_bytes` drew is, so a replay of it is exact.
#[test]
fn secure_bytes_are_left_out_of_a_recording() {
    let dir = Dir::new("secure");
    let program = dir.write(
        "keys.ayu",
        r#"
pub fn main() with Stdio, Random {
  let id = random_bytes(16)
  let key = secure_bytes(8).expose()
  print("id ${id}")
  print("key ${key.len()} ${key.at(0)}")
}
"#,
    );
    let (ok, out, err) = dir.ayu(&["run", &program, "--record=k.ayurec"], &[]);
    assert!(ok, "{err}");
    let id = out.lines().next().unwrap().to_string();
    let text = std::fs::read_to_string(dir.0.join("k.ayurec")).unwrap();
    assert_eq!(text.matches("random.bits").count(), 2, "{text}");
    assert!(
        text.lines()
            .filter(|l| l.contains("random.secure"))
            .all(|l| l.contains(&hex(b"ayu:redacted"))),
        "{text}"
    );
    let err = dir.fails(&["replay", "k.ayurec"]);
    assert!(
        err.contains("read a value that was redacted in the recording (secure_bytes): give it with `ayu replay <recording> --override random.secure#1=<value>`"),
        "{err}"
    );
    let report = dir.ok(&["replay", "k.ayurec", "--override", "random.secure#1=258"]);
    assert!(
        report.contains(&format!("counterfactual:\n  | {id}\n  | key 8 2\n")),
        "{report}"
    );
}

/// `eprint` writes to standard error, and a replay writes it there again.
#[test]
fn standard_error_is_recorded_and_replayed() {
    let dir = Dir::new("stderr");
    let program = dir.write(
        "p.ayu",
        "pub fn main() with Stdio {\n  print(\"out\")\n  eprint(\"usage: p <file>\")\n  eprint(2)\n}\n",
    );
    let (ok, out, err) = dir.ayu(&["run", &program, "--record=run.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "out\n");
    assert!(err.contains("usage: p <file>\n2\n"), "{err}");
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(ok, "{err}");
    assert!(out.contains("out\n") && !out.contains("usage"), "{out}");
    assert!(err.contains("usage: p <file>\n2\n"), "{err}");
}

/// A new version of the program, replayed on a recorded run of the old one
/// (`--against`): it gets the recorded answers and touches nothing real.
/// Reads `a.txt` twice and `b.txt` once, then writes `out.txt`.
const READS: &str = r#"
fn load(path: String) -> String with Fs {
  match read_file(path) {
    Ok(text) => text
    Err(e) => "unreadable: ${e}"
  }
}

pub fn main() with Stdio, Fs {
  let a = load("a.txt")
  let b = load("b.txt")
  let again = load("a.txt")
  print("${a} ${b} ${again}")
  match write_file("out.txt", a + b) {
    Ok(_) => print("wrote")
    Err(e) => print("write failed: ${e}")
  }
}
"#;

/// Reads `API_KEY` into a `Secret` and `REGION` into a plain `String`.
const SECRET: &str = r#"
fn key() -> Secret[String] with Env = Secret.new(env_var("API_KEY").unwrap_or(""))

pub fn main() with Stdio, Env {
  let k = key()
  let region = env_var("REGION").unwrap_or("none")
  print("region ${region}, key of ${k.expose().len()} chars")
}
"#;

/// What a program makes a `Secret` is kept out of its recording, as a
/// fingerprint; a replay stops there and asks for it. Other reads are kept.
#[test]
fn a_value_the_program_makes_a_secret_is_sealed_in_its_recording() {
    let dir = Dir::new("sealed");
    let program = dir.write("main.ayu", SECRET);
    let (ok, out, err) = dir.ayu(
        &["run", &program, "--record=run.ayurec"],
        &[("API_KEY", "made-up-key-1234"), ("REGION", "tokyo")],
    );
    assert!(ok, "{err}");
    assert!(out.starts_with("region tokyo, key of 16 chars\n"), "{out}");
    let recording = std::fs::read_to_string(dir.0.join("run.ayurec")).unwrap();
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    assert!(!recording.contains(&hex("made-up-key")), "{recording}");
    assert!(!recording.contains("made-up-key"), "{recording}");
    // The other variable is recorded as ever, and the fingerprint is there.
    assert!(recording.contains(&hex("tokyo")), "{recording}");
    let sha: String = {
        use sha2::Digest;
        sha2::Sha256::digest(b"made-up-key-1234")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    assert!(
        recording.contains(&hex(&format!("{sha}:16"))),
        "{recording}"
    );
    assert!(recording.contains(&hex("ayu:sealed")), "{recording}");

    // A replay stops at it, and says how to give it.
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(!ok);
    assert!(
        err.contains(
            "env.lookup(\"API_KEY\") in task 0 read a value that was sealed in the recording"
        ),
        "{err}"
    );
    assert!(err.contains("--override env.lookup#1=<value>"), "{err}");
    // Given, the run goes on.
    let (_, out, err) = dir.ayu(
        &["replay", "run.ayurec", "--override", "env.lookup#1=other"],
        &[],
    );
    assert!(out.contains("region tokyo, key of 5 chars"), "{out}{err}");
    // The report does not show what was given, only whether it is the
    // recorded value.
    assert!(
        out.contains("env.lookup#1 (task 0): sealed -> (given, not the recorded value)"),
        "{out}"
    );
    assert!(!out.contains("other"), "{out}");
    let out = dir.ok(&[
        "replay",
        "run.ayurec",
        "--override",
        "env.lookup#1=made-up-key-1234",
    ]);
    assert!(
        out.contains("sealed -> (given, the recorded value)"),
        "{out}"
    );
    assert!(!out.contains("made-up-key"), "{out}");
    // `--list` says it was sealed.
    let list = dir.ok(&["replay", "run.ayurec", "--list"]);
    assert!(list.contains("sealed"), "{list}");

    // A recording build of a program that makes no `Secret` or `PII` from
    // a call with capabilities imports nothing for it: it pays nothing.
    assert!(seals(SECRET));
    assert!(!seals(&SECRET.replace(
        "fn key() -> Secret[String] with Env = Secret.new(env_var(\"API_KEY\").unwrap_or(\"\"))",
        "fn key() -> Secret[String] = Secret.new(\"fixed\")"
    )));
}

/// A read whose `Result` is matched, the value of an arm made a `Secret`,
/// is sealed too, also where the read's body is expanded into the `match`.
#[test]
fn a_secret_read_through_a_match_is_sealed() {
    let dir = Dir::new("sealed-match");
    let program = dir.write(
        "main.ayu",
        r#"
fn load() -> Int with Fs {
  let text = match read_file("key.txt") {
    Ok(t) => t.trim(),
    Err(_) => "none",
  }
  let k = Secret.new(text)
  k.expose().len()
}

pub fn main() with Fs, Stdio {
  print(load())
}
"#,
    );
    dir.write("key.txt", "made-up-key-1234\n");
    let (ok, out, err) = dir.ayu(&["run", &program, "--record=run.ayurec"], &[]);
    assert!(ok, "{err}");
    assert!(out.starts_with("16\n"), "{out}");
    let recording = std::fs::read_to_string(dir.0.join("run.ayurec")).unwrap();
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    assert!(!recording.contains(&hex("made-up-key")), "{recording}");
    assert!(recording.contains(&hex("ayu:sealed")), "{recording}");
}

/// Whether a recording build of `src` marks a call as sealed: it imports
/// `ayu:replay.seal`.
fn seals(src: &str) -> bool {
    let typed = ayu::check(src).unwrap();
    let wasm = ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            record: true,
            ..Default::default()
        },
    );
    wasmparser::validate(&wasm).expect("a valid module");
    wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .filter_map(Result::ok)
        .any(|p| match p {
            wasmparser::Payload::ImportSection(s) => s
                .into_imports()
                .filter_map(Result::ok)
                .any(|i| i.name == "seal"),
            _ => false,
        })
}

/// A value a decoder makes a `Secret` (a field of the settings
/// `std/config` reads, a column of a row `std/db` reads) is sealed too: the
/// call whose result holds it is.
#[test]
fn a_secret_a_decoder_makes_is_sealed_in_the_recording() {
    let dir = Dir::new("sealed-config");
    let program = dir.write(
        "main.ayu",
        r#"
import "std/config"
import "std/json"

struct Settings derives FromJson {
  api_key: Secret[String]
  region: String
}

pub fn main() with Env, Stdio {
  let read: Result[Settings, json.Error] = config.read()
  match read {
    Ok(s) => print("region ${s.region}, key of ${s.api_key.expose().len()} chars")
    Err(why) => print("cannot start: ${why}")
  }
}
"#,
    );
    let (ok, out, err) = dir.ayu(
        &["run", &program, "--record=run.ayurec"],
        &[("API_KEY", "made-up-key-1234"), ("REGION", "tokyo")],
    );
    assert!(ok, "{err}");
    assert!(out.starts_with("region tokyo, key of 16 chars\n"), "{out}");
    let recording = std::fs::read_to_string(dir.0.join("run.ayurec")).unwrap();
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    assert!(!recording.contains(&hex("made-up-key")), "{recording}");
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(!ok);
    assert!(
        err.contains("env.list() in task 0 read a value that was sealed in the recording"),
        "{err}"
    );

    let rows = |field: &str| {
        format!(
            r#"
import "std/db"

struct User derives Row {{
  email: String
  {field}
}}

pub fn main() with Db, Stdio {{
  match db.open(Secret.new("postgres://db/shop")) {{
    Ok(pool) => {{
      let u: Result[User, db.Error] = pool.one(t"select email, token from users")
      match u {{
        Ok(u) => print(u.email)
        Err(e) => print("failed: ${{e}}")
      }}
    }}
    Err(e) => print("no database: ${{e}}")
  }}
}}
"#
        )
    };
    assert!(seals(&rows("token: Secret[String]")));
    assert!(seals(&rows("token: Option[PII[String]]")));
    assert!(!seals(&rows("token: String")));
}

/// With `AYU_RECORD_KEY_FILE`, a sealed answer is recorded encrypted as
/// well, and a replay with the same key runs on; one without it, or with
/// another key, stops and says why. A key file others may read is refused.
#[test]
fn a_sealed_value_is_given_back_with_the_key_it_was_recorded_with() {
    let dir = Dir::new("sealed-key");
    let program = dir.write("main.ayu", SECRET);
    let key = |name: &str, hex: &str| {
        let path = dir.write(name, &format!("{hex}\n"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        path
    };
    let k1 = key("k1", &"ab".repeat(32));
    let k2 = key("k2", &"cd".repeat(32));
    let (ok, out, err) = dir.ayu(
        &["run", &program, "--record=run.ayurec"],
        &[
            ("API_KEY", "made-up-key-1234"),
            ("REGION", "tokyo"),
            ("AYU_RECORD_KEY_FILE", &k1),
        ],
    );
    assert!(ok, "{err}");
    assert!(out.starts_with("region tokyo, key of 16 chars\n"), "{out}");
    let recording = std::fs::read_to_string(dir.0.join("run.ayurec")).unwrap();
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    assert!(!recording.contains(&hex("made-up-key")), "{recording}");
    assert!(!recording.contains(&"ab".repeat(32)), "{recording}");

    // With the key, the replay is the run it recorded.
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[("AYU_RECORD_KEY_FILE", &k1)]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("region tokyo, key of 16 chars"), "{out}");
    // What is listed stays sealed.
    let (ok, list, _) = dir.ayu(
        &["replay", "run.ayurec", "--list"],
        &[("AYU_RECORD_KEY_FILE", &k1)],
    );
    assert!(ok);
    assert!(
        list.contains("sealed") && !list.contains("made-up-key"),
        "{list}"
    );

    // Without it, or with another, the replay stops and says why.
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(!ok);
    assert!(
        err.contains("set AYU_RECORD_KEY_FILE to the key it was recorded with"),
        "{err}"
    );
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"], &[("AYU_RECORD_KEY_FILE", &k2)]);
    assert!(!ok);
    assert!(err.contains("encrypted with another key"), "{err}");

    // A key file that others may read is not used.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&k2, std::fs::Permissions::from_mode(0o644)).unwrap();
        let (ok, _, err) = dir.ayu(
            &["run", &program, "--record=other.ayurec"],
            &[("AYU_RECORD_KEY_FILE", &k2)],
        );
        assert!(!ok);
        assert!(err.contains("readable by its owner only"), "{err}");
    }
}

/// Another build is replayed with its calls matched by content: reads in
/// another order, or fewer of them, are answered; a read moved past a
/// write is not, as the write may change what it reads.
#[test]
fn a_new_version_may_read_in_another_order_but_not_past_a_write() {
    let dir = Dir::new("matched");
    let program = dir.write("reads.ayu", READS);
    dir.write("a.txt", "A");
    dir.write("b.txt", "B");
    let (ok, _, err) = dir.ayu(&["run", &program, "--record=run.ayurec"], &[]);
    assert!(ok, "{err}");
    std::fs::remove_file(dir.0.join("out.txt")).unwrap();
    let against = |name: &str, src: &str| -> (bool, String) {
        let p = dir.write(name, src);
        let (ok, out, err) = dir.ayu(&["replay", "run.ayurec", "--against", &p], &[]);
        (ok, format!("{out}{err}"))
    };

    // `a.txt` read once, as a cache would: one recorded read not made.
    let (ok, report) = against(
        "cached.ayu",
        &READS.replace("let again = load(\"a.txt\")", "let again = a"),
    );
    assert!(ok, "{report}");
    assert!(
        report.ends_with("the same outcome as recorded, with 1 of the recorded calls not made\n"),
        "{report}"
    );

    // `b.txt` read first.
    let (ok, report) = against(
        "swapped.ayu",
        &READS.replace(
            "  let a = load(\"a.txt\")\n  let b = load(\"b.txt\")",
            "  let b = load(\"b.txt\")\n  let a = load(\"a.txt\")",
        ),
    );
    assert!(ok, "{report}");
    assert!(
        report.ends_with("the same outcome as recorded, with 1 made in another order\n"),
        "{report}"
    );

    // `a.txt` read again after the write: the recording has no answer
    // there, and no file is written.
    let moved = READS
        .replace("  let again = load(\"a.txt\")\n", "")
        .replace("  print(\"${a} ${b} ${again}\")\n", "")
        .replace(
            "    Err(e) => print(\"write failed: ${e}\")\n  }\n",
            "    Err(e) => print(\"write failed: ${e}\")\n  }\n  let again = load(\"a.txt\")\n  print(\"${a} ${b} ${again}\")\n",
        );
    let (ok, report) = against("moved.ayu", &moved);
    assert!(!ok, "{report}");
    assert!(
        report.contains("the run left the recording (an unmodeled call)"),
        "{report}"
    );
    assert!(!dir.0.join("out.txt").exists());

    // The recorded build itself is still replayed in order: exactly.
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(ok, "{out}{err}");
}

#[test]
fn a_new_version_is_replayed_on_a_recorded_run() {
    let dir = Dir::new("against");
    let program = dir.write("config.ayu", CONFIG);
    dir.write("a.txt", "hello");
    let (ok, _, err) = dir.ayu(
        &["run", &program, "--record=run.ayurec"],
        &[("CONFIG", "a.txt")],
    );
    assert!(ok, "{err}");
    std::fs::remove_file(dir.0.join("a.txt.out")).unwrap();
    let against = |name: &str, src: &str| -> (bool, String) {
        let p = dir.write(name, src);
        let (ok, out, err) = dir.ayu(&["replay", "run.ayurec", "--against", &p], &[]);
        (ok, format!("{out}{err}"))
    };

    // Rewritten, with the same calls and output.
    let refactored = CONFIG.replace("print(\"config ${text}\")", "print(\"config \" + text)");
    let (ok, report) = against("refactored.ayu", &refactored);
    assert!(ok, "{report}");
    assert!(report.contains("replay of run.ayurec against"), "{report}");
    assert!(
        report.ends_with("the same outcome as recorded\n"),
        "{report}"
    );

    // Another output: exit 1, and where.
    let (ok, report) = against(
        "worded.ayu",
        &CONFIG.replace("print(\"config ${text}\")", "print(\"configured ${text}\")"),
    );
    assert!(!ok, "{report}");
    assert!(
        report.contains("the output differs from line 1"),
        "{report}"
    );

    // The write left out: the same output, but what the run did outside
    // changed, so it differs.
    let (ok, report) = against(
        "no_copy.ayu",
        &CONFIG.replace(
            "match write_file(path + \".out\", \"copy of ${text}\") {\n    Ok(_) => print(\"wrote\")\n    Err(e) => print(\"write failed: ${e}\")\n  }",
            "print(\"wrote\")",
        ),
    );
    assert!(!ok, "{report}");
    assert!(
        report.ends_with("1 recorded write(s) or other call(s) that keep their order not made\n"),
        "{report}"
    );

    // A call the recording has no answer for stops it, and is not made: no
    // file is written, and what the environment answered is not shown.
    let (ok, report) = against(
        "elsewhere.ayu",
        &CONFIG.replace("path + \".out\"", "\"elsewhere.out\""),
    );
    assert!(!ok, "{report}");
    assert!(
        report.contains("the run left the recording (an unmodeled call)"),
        "{report}"
    );
    assert!(!dir.0.join("elsewhere.out").exists());
    assert!(!dir.0.join("a.txt.out").exists());
    assert!(!report.contains("env.lookup"), "{report}");

    // Several recordings: a line each, then the count.
    let refactored = dir.path("refactored.ayu");
    let (ok, out, err) = dir.ayu(
        &[
            "replay",
            "--against",
            &refactored,
            "run.ayurec",
            "run.ayurec",
        ],
        &[],
    );
    assert!(ok, "{err}");
    assert!(
        out.ends_with(&format!(
            "run.ayurec: the same outcome as recorded\nrun.ayurec: the same outcome as recorded\n2 recordings against {refactored}: 2 the same, 0 different\n"
        )),
        "{out}"
    );
    let json = dir.ok(&["replay", "run.ayurec", "--against", &refactored, "--json"]);
    assert!(
        json.contains(r#""not_made":0,"reordered":0,"kept_not_made":0,"same":true"#),
        "{json}"
    );
}

/// `ayu diff --inputs --from=<recording>`: the arguments a recorded run
/// calls a changed function with, replayed on the new version, are compared
/// too, and where the versions differ only which call of which recording is
/// said: never the values, which may be personal data.
#[test]
fn a_recorded_runs_arguments_are_compared_and_never_shown() {
    let dir = Dir::new("inputs");
    let old = r#"
fn greeting(name: String) -> String = "Hello, " + name

pub fn main() with Stdio, Env {
  print(greeting(env_var("CUSTOMER").unwrap_or("nobody")))
}
"#;
    // Different on one name only, which generated inputs never are.
    let new = r#"
fn greeting(name: String) -> String = if name == "Ada Quill" { "Hi" } else { "Hello, " + name }

pub fn main() with Stdio, Env {
  print(greeting(env_var("CUSTOMER").unwrap_or("nobody")))
}
"#;
    let program = dir.write("old.ayu", old);
    let (ok, _, err) = dir.ayu(
        &["run", &program, "--record=prod.ayurec"],
        &[("CUSTOMER", "Ada Quill")],
    );
    assert!(ok, "{err}");
    let load = |src: &str| ayu::package::load_text_with(src, &mut Vec::new(), None).unwrap();
    let names = vec!["greeting".to_string()];
    let mut recorded = ayu::diff_inputs::Recorded::new();
    let recording = dir.0.join("prod.ayurec");
    ayu::diff_inputs::record_replayed(&recording, &load(new), &[], "", &names, &mut recorded)
        .expect("it records");
    let calls = &recorded["greeting"];
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].from, Some((recording.display().to_string(), 1)));
    let found = ayu::diff_inputs::compare(&load(old), &load(new), &[], "", &names, &recorded);
    let on_recorded = found.iter().find(|f| f.recorded).expect("compared");
    let line = on_recorded.describe();
    assert!(
        line.starts_with(&format!(
            "inputs: 'greeting': different for recorded call 1 of {} (not shown): ",
            recording.display()
        )),
        "{line}"
    );
    let all: Vec<String> = found.iter().map(|f| f.describe()).collect();
    assert!(!format!("{all:?}").contains("Quill"), "{all:?}");
    // On a version that gives the same, the recorded call is the same.
    let mut again = ayu::diff_inputs::Recorded::new();
    ayu::diff_inputs::record_replayed(&recording, &load(old), &[], "", &names, &mut again)
        .expect("it records");
    let found = ayu::diff_inputs::compare(&load(old), &load(old), &[], "", &names, &again);
    assert!(found.is_empty(), "the same text is not compared: {found:?}");
}
