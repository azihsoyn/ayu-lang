// Tasks in a page's jobs (SPEC §10.4, "Calls at the same time"): `spawn`,
// `http.join`, `sleep`, `school(deadline:)` and channels in `browser.run`.
// Each test is named after a failure that other languages and frameworks are
// known for.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"
import "std/http"
import "std/json"

struct At derives Json { id: String }

fn thing() -> http.Endpoint[http.Path[At], String] = http.get("/things/:id")

fn get(id: String) -> Result[String, http.Error] with Net = browser.call(thing(), http.Path(At { id: id }))

fn both(a: String, b: String) -> Result[String, http.Error] with Net, Spawn {
  let x = spawn get(a)
  let y = spawn get(b)
  Ok("${http.join(x)?}+${http.join(y)?}")
}

fn quick(a: String, b: String) -> Result[String, http.Error] with Net, Spawn, Clock =
  school(deadline: Duration.ms(40)) { both(a, b) }

// Asks again after a while, each time a longer one.
fn again(id: String) -> Result[String, http.Error] with Net, Clock {
  for n in 0..3 {
    match get(id) {
      Ok(x) => return Ok(x)
      Err(_) => { let _ = sleep(Duration.ms(5 * (n + 1))) }
    }
  }
  Err(http.error(0, "gave up"))
}

fn worker(todo: Chan[String], done: Chan[String]) with Net, Spawn {
  for id in todo { let _ = done.send(get(id).unwrap_or("-")) }
}

// Two at a time, however many there are.
fn few(ids: Array[String]) -> Result[String, http.Error] with Net, Spawn {
  let todo: Chan[String] = chan(ids.len())
  let done: Chan[String] = chan(ids.len())
  for id in ids { let _ = todo.send(id) }
  todo.close()
  let workers = [1, 2].map(fn(_n: Int) { spawn worker(todo, done) })
  for w in workers { let _ = w.join() }
  done.close()
  var all: Array[String] = []
  for x in done { all = all.push(x) }
  Ok(all.join(" "))
}

fn checked(n: Int) -> Result[String, http.Error] with Net {
  let x = get("x")
  assert(n > 1)
  x
}

fn fails() -> Result[String, http.Error] with Net, Spawn {
  let a = spawn checked(1)
  http.join(a)
}

fn counts() -> Int with Spawn {
  var n = 0
  while !cancelled() { n = n + 1 }
  n
}

// Computes until its deadline.
fn busy() -> Result[String, http.Error] with Spawn, Clock {
  school(deadline: Duration.ms(30)) {
    let t = spawn counts()
    match t.join() {
      Ok(n) => Ok(if n > 0 { "counted" } else { "never" })
      Err(why) => Err(http.error(0, why))
    }
  }
}

struct Page derives With { note: String, a: String, b: String }

impl Page {
  fn got_a(self, r: Result[String, http.Error]) -> Page = self.with(a: told(r))
  fn got_b(self, r: Result[String, http.Error]) -> Page = self.with(b: told(r))

  fn go(self, job: fn() -> Result[String, http.Error] with Net, Spawn, Clock) -> Page with Dom {
    browser.run(job, Page.got_a)
    self.with(a: "waiting")
  }

  fn other(self) -> Page with Dom {
    browser.run(fn() { both("c", "d") }, Page.got_b)
    self.with(b: "waiting")
  }

  fn view(self) -> html.Html[Page] =
    <main>
      <input id="note" value=${self.note} oninput=${fn(s: String) -> Page { self.with(note: s) }}/>
      <button id="both" onclick=${self.go(fn() { both("a", "b") })}>both</button>
      <button id="quick" onclick=${self.go(fn() { quick("a", "b") })}>quick</button>
      <button id="again" onclick=${self.go(fn() { again("a") })}>again</button>
      <button id="few" onclick=${self.go(fn() { few(["1", "2", "3", "4", "5"]) })}>few</button>
      <button id="fails" onclick=${self.go(fails)}>fails</button>
      <button id="busy" onclick=${self.go(busy)}>busy</button>
      <button id="other" onclick=${self.other()}>other</button>
      <p>${self.note} ${self.a} ${self.b}</p>
    </main>
}

fn told(r: Result[String, http.Error]) -> String = match r {
  Ok(x) => x
  Err(e) => "failed: ${e.message}"
}

pub fn main() -> browser.App[Page] with Dom =
  browser.page_app(Page { note: "-", a: "-", b: "-" }, Page.view, fn(p, _) { p })
"#;

fn build(name: &str, src: &str) -> (bool, String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("ayu-spawn-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let out = dir.join("web");
    let args = [app.to_str().unwrap(), "--target", "web", "-o"];
    let (ok, _, err) = ayu_cli(&[&["build"], &args[..], &[out.to_str().unwrap()]].concat());
    (ok, err, out)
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
    let (ok, err, out) = build(name, APP);
    assert!(ok, "{err}");
    let file = out.join("drive.mjs");
    std::fs::write(
        &file,
        format!("{before}\n{}\n{script}", include_str!("common/page.mjs")),
    )
    .unwrap();
    let run = node(&[file.to_str().unwrap()]).ok()?;
    let said = String::from_utf8_lossy(&run.stdout).to_string();
    assert!(
        run.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&run.stderr)
    );
    Some(said)
}

/// A waterfall of `await`s that need not wait for each other: both calls are
/// made before either is answered, and what they gave is where each was
/// asked for, whichever came first. The page goes on meanwhile.
#[test]
fn calls_at_the_same_time_are_not_a_waterfall() {
    let Some(said) = driven(
        "both",
        "",
        r#"
click("both");
await wait(2);
console.log(asked.map((r) => r.what).join(", "));
asked[1].answer(200, '"B"');
await wait(5);
type("note", "typed");
say("one");
asked[0].answer(200, '"A"');
await wait(5);
say("two");
click("both");
await wait(2);
asked[2].answer(404, "no such thing");
await wait(5);
say("waits for the other");
asked[3].answer(200, '"B"');
await wait(5);
say("failed");
console.log(failures.length);
"#,
    ) else {
        return;
    };
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(
        lines[..4],
        [
            "GET /things/a, GET /things/b",
            "one: typed waiting -",
            "two: typed A+B -",
            "waits for the other: typed waiting -",
        ]
    );
    assert!(lines[4].starts_with("failed: typed failed: "), "{said}");
    assert_eq!(lines[5], "0");
}

/// A context that follows the thread and not the task (a thread local under
/// an async runtime): a deadline ends the calls of its own job, and not those
/// another job started while that one waited.
#[test]
fn a_deadline_is_not_another_jobs() {
    let Some(said) = driven(
        "deadline",
        "",
        r#"
click("quick");
await wait(5);
click("other");
await wait(5);
console.log(asked.map((r) => r.what).join(", "));
await wait(80);
console.log(asked.map((r) => r.init.signal.aborted).join(" "));
say("late");
asked[2].answer(200, '"C"');
asked[3].answer(200, '"D"');
await wait(5);
say("other");
click("quick");
await wait(2);
asked[4].answer(200, '"A"');
asked[5].answer(200, '"B"');
await wait(60);
say("in time");
console.log(failures.length);
"#,
    ) else {
        return;
    };
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        [
            "GET /things/a, GET /things/b, GET /things/c, GET /things/d",
            "true true false false",
            "late: - failed: cancelled waiting",
            "other: - failed: cancelled C+D",
            "in time: - A+B C+D",
            "0",
        ]
    );
}

/// `sleep` that blocks the thread (Python's `time.sleep` in a coroutine): the
/// page is used while a job waits to ask again.
#[test]
fn a_sleep_does_not_stop_the_page() {
    let Some(said) = driven(
        "sleep",
        "",
        r#"
click("again");
await wait(2);
asked[0].fail();
await wait(1);
type("note", "typed");
say("asleep");
await wait(20);
asked[1].answer(200, '"A"');
await wait(5);
say("awake");
console.log(asked.length, failures.length);
"#,
    ) else {
        return;
    };
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        ["asleep: typed waiting -", "awake: typed A -", "2 0"]
    );
}

/// A `Promise.all` over a list, which asks for all of it at once: with two
/// workers and channels, two calls are out at a time.
#[test]
fn a_long_list_is_not_asked_for_at_once() {
    let Some(said) = driven(
        "few",
        "",
        r#"
click("few");
let most = 0;
for (let i = 0; i < 5; i++) {
  await wait(3);
  most = Math.max(most, asked.length - i);
  asked[i].answer(200, JSON.stringify(`r${i + 1}`));
}
await wait(5);
say("all");
console.log(most, asked.length, failures.length);
"#,
    ) else {
        return;
    };
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        ["all: - r1 r2 r3 r4 r5 -", "2 5 0"]
    );
}

/// An unhandled rejection that nobody hears of: a task that fails says so,
/// once, where the app's failures go.
#[test]
fn a_task_that_fails_is_heard_of() {
    let Some(said) = driven(
        "fails",
        "",
        r#"
click("fails");
await wait(2);
asked[0].answer(200, '"x"');
await wait(5);
// (A page's module has no texts of its sites: they are fetched.)
console.log(failures.length, failures[0]);
"#,
    ) else {
        return;
    };
    assert!(
        said.starts_with("1 ") && said.contains("failed at site"),
        "{said}"
    );
}

/// A loop that never lets go of the page's one thread: one that asks whether
/// it is cancelled gives the page its turn, and ends at the deadline.
#[test]
fn a_loop_that_can_be_cancelled_lets_the_page_go_on() {
    let Some(said) = driven(
        "busy",
        "",
        r#"
click("busy");
await wait(10);
type("note", "typed");
say("busy");
await wait(80);
say("done");
console.log(failures.length);
"#,
    ) else {
        return;
    };
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        ["busy: typed waiting -", "done: typed counted -", "0"]
    );
}

/// A browser without JSPI: the calls of tasks are errors the page can show,
/// and the page itself works.
#[test]
fn a_browser_that_cannot_wait_still_shows_the_page() {
    let Some(said) = driven(
        "without",
        "delete WebAssembly.promising; delete WebAssembly.Suspending;",
        r#"
for (const id of ["both", "quick", "again", "few"]) {
  click(id);
  await wait(5);
  say(id);
}
type("note", "works");
say("then");
console.log(asked.length, failures.length);
"#,
    ) else {
        return;
    };
    let lines: Vec<&str> = said.lines().collect();
    assert!(lines[0].contains("cannot wait"), "{said}");
    assert!(lines[1].contains("cannot wait"), "{said}");
    assert_eq!(lines[2], "again: - failed: gave up -");
    assert_eq!(lines[3], "few: - - - - - - -");
    assert_eq!(lines[4], "then: works - - - - - -");
    assert_eq!(lines[5], "0 0");
}

/// Work started in an event and forgotten (a goroutine, a promise nobody
/// awaits): only a job starts a task, sleeps or waits for one.
#[test]
fn an_event_starts_no_task() {
    let event = APP.replace(
        "onclick=${self.other()}",
        "onclick=${self.got_b(both(\"c\", \"d\"))}",
    );
    let (ok, err, _) = build("event", &event);
    assert!(!ok && err.contains("Net"), "{err}");
    let main = APP.replace(
        "with Dom =\n  browser.page_app(Page { note: \"-\"",
        "with Dom, Spawn =\n  browser.page_app(Page { note: \"${counts()}\"",
    );
    let (ok, err, _) = build("main", &main);
    assert!(!ok && err.contains("browser.run"), "{err}");
}

/// Code of a page that only a browser can test: a job's functions are
/// ordinary ones, tested without a page, and so is `http.join`.
#[test]
fn a_jobs_functions_are_tested_without_a_browser() {
    let src = APP
        .replace("pub fn main", TESTS)
        .replace("MAIN", "pub fn main");
    let dir = std::env::temp_dir().join(format!("ayu-spawn-tests-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("4 passed"), "{out}{err}");
}

const TESTS: &str = r#"
fn given(r: Result[String, http.Error]) -> Result[String, http.Error] = r

fn joins(t: Task[Result[String, http.Error]]) -> Result[String, http.Error] with Clock {
  let _ = sleep(Duration.ms(5))
  http.join(t)
}

fn waits() -> Result[String, http.Error] with Clock {
  let _ = sleep(Duration.min(1))
  Ok("late")
}

test "join gives what the task gave" with Spawn {
  let a = spawn given(Ok("a"))
  let b = spawn given(Err(http.error(404, "none")))
  assert_eq(http.join(a), Ok("a"))
  assert_eq(http.join(b), Err(http.error(404, "none")))
}

test "join of a task that is cancelled as it waits is an error of status 0" with Spawn, Clock {
  let t = spawn waits()
  let j = spawn joins(t)
  j.cancel()
  assert_eq(j.join(), Ok(Err(http.error(0, "cancelled"))))
  t.cancel()
}

test "a loop ends at its deadline" with Spawn, Clock {
  assert_eq(busy(), Ok("counted"))
}

test "a page whose jobs have tasks is used without a browser" with Dom {
  let page = browser.trial(Page { note: "-", a: "-", b: "-" }, Page.view, fn(p, _) { p }, "/").click("both")
  assert_eq(page.value().a, "waiting")
}

MAIN"#;
