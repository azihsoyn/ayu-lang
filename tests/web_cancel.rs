// A job stopped before its end (`browser.Job`, SPEC §10.4, "Calls that follow
// one another"). Each test is named after a failure that other languages and
// frameworks are known for.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"
import "std/http"
import "std/json"

struct At derives Json { id: String }

fn first() -> http.Endpoint[http.Path[At], String] = http.get("/first/:id")
fn then() -> http.Endpoint[http.Path[At], String] = http.post("/then/:id")

fn upload(id: String) -> Result[String, http.Error] with Net {
  let a = browser.call(first(), http.Path(At { id: id }))?
  let b = browser.call(then(), http.Path(At { id: id }))?
  Ok("${a}${b}")
}

fn both(a: String, b: String) -> Result[String, http.Error] with Net, Spawn {
  let x = spawn upload(a)
  let y = spawn upload(b)
  Ok("${http.join(x)?}+${http.join(y)?}")
}

fn later(id: String) -> Result[String, http.Error] with Net, Clock {
  let _ = sleep(Duration.ms(30))
  upload(id)
}

// Hides that it was stopped.
fn stubborn(id: String) -> Result[String, http.Error] with Net = Ok(upload(id).unwrap_or("nothing"))

struct File derives With { name: String, said: String, sending: Option[browser.Job] }

impl File {
  fn new(name: String) -> File = File { name: name, said: "-", sending: None }

  fn start(self, job: fn() -> Result[String, http.Error] with Net, Spawn, Clock) -> File with Dom {
    let sending = browser.run(job, File.sent)
    self.with_sending(Some(sending)).with_said("sending")
  }

  fn sent(self, r: Result[String, http.Error]) -> File = match r {
    Ok(x) => self.with_said("sent ${x}").with_sending(None)
    Err(e) => self.with_said("failed ${e.message}").with_sending(None)
  }

  fn cancel(self) -> File with Dom {
    match self.sending {
      Some(job) => job.cancel()
      None => {}
    }
    self.with_said("stopped")
  }

  fn view(self) -> html.Html[File] {
    let id = self.name
    <section>
      <button id=${"send-${id}"} onclick=${self.start(fn() { upload(id) })}>send</button>
      <button id=${"both-${id}"} onclick=${self.start(fn() { both("x", "y") })}>both</button>
      <button id=${"later-${id}"} onclick=${self.start(fn() { later(id) })}>later</button>
      <button id=${"stubborn-${id}"} onclick=${self.start(fn() { stubborn(id) })}>stubborn</button>
      <button id=${"cancel-${id}"} onclick=${self.cancel()}>cancel ${id}</button>
      <button id=${"never-${id}"} onclick=${self.start(fn() { upload(id) }).cancel()}>never</button>
      <button id=${"again-${id}"} onclick=${self.cancel().start(fn() { upload(id) })}>again</button>
      <p>${id} ${self.said}</p>
    </section>
  }
}

struct App derives With { a: File, b: File }

fn view(p: App) -> html.Html[App] = <main>${p.a.view()}${p.b.view()}</main>

pub fn main() -> browser.App[App] with Dom =
  browser.page_app(App { a: File.new("a"), b: File.new("b") }, view, fn(p, _) { p })
"#;

fn written(name: &str, src: &str) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("ayu-cancel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let app = app.to_str().unwrap().to_string();
    (dir, app)
}

/// What `script` prints, run against the app; `None` when there is no Node
/// that can wait inside a module (JSPI), unless the script does without.
fn driven(name: &str, before: &str, script: &str) -> Option<String> {
    let node = |args: &[&str]| std::process::Command::new("node").args(args).output();
    let can = node(&[
        "-e",
        "process.exit(typeof WebAssembly.promising === 'function' ? 0 : 1)",
    ]);
    if !can.is_ok_and(|o| o.status.success()) && before.is_empty() {
        eprintln!("no node with JSPI: not running the web app");
        return None;
    }
    let (dir, app) = written(name, APP);
    let out = dir.join("web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        &app,
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    let file = out.join("drive.mjs");
    let page = include_str!("common/page.mjs");
    std::fs::write(&file, format!("{before}\n{page}\n{script}")).unwrap();
    let run = node(&[file.to_str().unwrap()]).ok()?;
    let said = String::from_utf8_lossy(&run.stdout).to_string();
    assert!(
        run.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&run.stderr)
    );
    Some(said)
}

fn says(name: &str, script: &str, expected: &[&str]) {
    let script = format!("{script}\nconsole.log(failures.join(\"; \") || \"ok\");");
    if let Some(said) = driven(name, "", &script) {
        let mut expected = expected.to_vec();
        expected.push("ok");
        assert_eq!(said.lines().collect::<Vec<_>>(), expected);
    }
}

/// An `AbortError` shown as a failure: who stops a job is not told that it
/// failed. Its call is given up, and the one after it is never made.
#[test]
fn a_stopped_job_does_not_say_that_it_failed() {
    says(
        "abort",
        r#"
click("send-a");
await wait(5);
click("cancel-a");
say("at once");
await wait(5);
say("later");
console.log(asked.map((r) => `${r.what} ${r.init.signal.aborted}`).join(", "));
click("stubborn-a");
await wait(5);
click("cancel-a");
await wait(5);
say("stubborn");
"#,
        &[
            "at once: a stopped | b -",
            "later: a stopped | b -",
            "GET /first/a true",
            "stubborn: a stopped | b -",
        ],
    );
}

/// One signal for everything: of two jobs with the same functions, only the
/// one that is stopped stops.
#[test]
fn another_job_goes_on() {
    says(
        "other",
        r#"
click("send-a");
click("send-b");
await wait(5);
click("cancel-a");
asked[1].answer(200, '"1"');
await wait(5);
asked[2].answer(200, '"2"');
await wait(5);
say("b");
console.log(asked.map((r) => `${r.what} ${r.init.signal.aborted}`).join(", "));
"#,
        &[
            "b: a stopped | b sent 12",
            "GET /first/a true, GET /first/b false, POST /then/b false",
        ],
    );
}

/// The old answer over the new one: a job started again right after the last
/// was stopped is the one whose answer is shown.
#[test]
fn a_job_started_again_is_not_the_one_stopped() {
    says(
        "again",
        r#"
click("send-a");
await wait(5);
click("again-a");
await wait(5);
say("again");
asked[1].answer(200, '"1"');
await wait(5);
asked[2].answer(200, '"2"');
await wait(5);
say("done");
console.log(asked.map((r) => r.init.signal.aborted).join(" "));
"#,
        &[
            "again: a sending | b -",
            "done: a sent 12 | b -",
            "true false false",
        ],
    );
}

/// Children left running: the tasks a job started stop with it, and so does
/// what sleeps, which asks nothing when its time comes.
#[test]
fn the_tasks_of_a_stopped_job_stop() {
    says(
        "tasks",
        r#"
click("both-a");
await wait(5);
click("cancel-a");
click("later-b");
await wait(5);
click("cancel-b");
await wait(60);
say("stopped");
console.log(asked.map((r) => `${r.what} ${r.init.signal.aborted}`).join(", "));
"#,
        &[
            "stopped: a stopped | b stopped",
            "GET /first/x true, GET /first/y true",
        ],
    );
}

/// A cancel that is lost because it came too early, or that hits what came
/// after because it came too late.
#[test]
fn a_job_stopped_too_early_or_too_late() {
    says(
        "early",
        r#"
click("never-a");
await wait(5);
say("early");
console.log(asked.length);
click("send-a");
await wait(5);
asked[0].answer(200, '"1"');
await wait(5);
asked[1].answer(200, '"2"');
await wait(5);
click("cancel-a");
click("cancel-a");
click("send-b");
await wait(5);
click("cancel-a");
asked[2].answer(200, '"3"');
await wait(5);
asked[3].answer(200, '"4"');
await wait(5);
say("late");
"#,
        &["early: a stopped | b -", "0", "late: a stopped | b sent 34"],
    );
}

/// What is stopped is kept for ever: a thousand jobs stopped after a
/// thousand others need no more memory.
#[test]
fn stopped_jobs_are_not_kept() {
    let Some(said) = driven(
        "memory",
        "const made = WebAssembly.instantiate; let wasm; WebAssembly.instantiate = async (...a) => { const r = await made(...a); wasm = r.instance ?? r; return r; };",
        r#"
const size = () => wasm.exports.memory.buffer.byteLength;
const some = async (n) => {
  for (let i = 0; i < n; i++) {
    click("both-a");
    await wait(0);
    click("cancel-a");
    await wait(0);
  }
};
if (typeof WebAssembly.promising === "function") {
  await some(500);
  const at = size();
  await some(1500);
  console.log(size() - at, failures.length);
} else {
  console.log("0 0");
}
"#,
    ) else {
        return;
    };
    assert_eq!(said.trim(), "0 0");
}

/// A browser without JSPI, where nothing waits: a job is over before
/// anything could stop it.
#[test]
fn a_browser_that_cannot_wait_has_nothing_to_stop() {
    let Some(said) = driven(
        "without",
        "delete WebAssembly.promising; delete WebAssembly.Suspending;",
        r#"
click("never-a");
await wait(5);
say("never");
click("send-b");
await wait(5);
click("cancel-b");
say("after");
console.log(asked.length, failures.length);
"#,
    ) else {
        return;
    };
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines[0], "never: a stopped | b -");
    assert_eq!(lines[1], "after: a stopped | b stopped");
    assert_eq!(lines[2], "0 0");
}

/// A page whose cancel button only a browser can test.
#[test]
fn a_cancel_button_is_tested_without_a_browser() {
    let tests = r#"
test "a sending is stopped" with Dom {
  let t = browser.trial(App { a: File.new("a"), b: File.new("b") }, view, fn(p, _) { p }, "/")
  let t = t.click("send-a").click("send-b")
  assert(t.value().a.sending != t.value().b.sending)
  let t = t.click("cancel a")
  assert_eq(t.value().a.said, "stopped")
  assert_eq(t.value().b.said, "sending")
  let none: Array[String] = []
  assert_eq(t.did(), none)
}

pub fn main"#;
    let (_, app) = written("trial", &APP.replace("\npub fn main", tests));
    let (ok, out, err) = ayu_cli(&["test", &app]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
}
