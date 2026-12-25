// `browser.run` (SPEC §10.4, "Calls that follow one another"): a job that
// waits at each call while the page goes on, `browser.call` and
// `http.client()` in it. Each test is named after a failure that other
// languages and frameworks are known for.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"
import "std/http"
import "std/json"
import "std/url"

struct Name derives Json { name: String }
struct Slot derives Json { id: Int, url: String }

fn presign() -> http.Endpoint[http.Body[Name], Slot] = http.post("/slots")
fn finish() -> http.Endpoint[http.Body[Slot], String] = http.post("/done")

fn upload(name: String) -> Result[String, http.Error] with Net {
  let slot = browser.call(presign(), http.Body(Name { name: name }))?
  put(slot.url, name)?
  browser.call(finish(), http.Body(slot))
}

fn put(to: String, name: String) -> Result[(), http.Error] with Net {
  let sent = http.client().send(http.request("PUT", to).with_header("Content-Type", "image/png").with_bytes(name.to_bytes()))
  match sent {
    Ok(res) if res.status == 200 => Ok(())
    Ok(res) => Err(http.error(res.status, "not stored: ${res.status} ${res.text().unwrap_or("?")}"))
    Err(e) => Err(http.error(0, "${e}"))
  }
}

fn trusted() -> Result[String, http.Error] with Net {
  match http.client().public_only().send(http.request("GET", "https://a.example/")) {
    Ok(_) => Ok("sent")
    Err(e) => Err(http.error(0, "${e}"))
  }
}

struct Item derives With { name: String, note: String, said: String }

impl Item {
  fn new(name: String) -> Item = Item { name: name, note: "", said: "-" }

  fn save(self) -> Item with Dom {
    let name = self.name
    browser.run(fn() -> Result[String, http.Error] with Net { upload(name) }, Item.saved)
    self.with(said: "saving")
  }

  fn odd(self) -> Item with Dom {
    browser.run(trusted, Item.saved)
    self
  }

  fn saved(self, r: Result[String, http.Error]) -> Item = match r {
    Ok(x) => self.with(said: "saved ${x}")
    Err(e) => self.with(said: "failed ${e.message}")
  }

  // An answer that asks again.
  fn twice(self) -> Item with Dom {
    let name = self.name
    browser.run(fn() -> Result[String, http.Error] with Net { upload(name) }, fn(now: Item, r: Result[String, http.Error]) -> Item with Dom {
      now.saved(r).save()
    })
    self.with(said: "first")
  }

  // A file picked, whose name and bytes a job reads.
  fn picked(self, f: html.File) -> Item with Dom {
    browser.run(fn() -> Result[String, http.Error] with Net { upload("${f.name} ${f.mime} ${f.bytes.len()}") }, Item.saved)
    self.with(said: "sending ${f.name}")
  }

  fn view(self) -> html.Html[Item] =
    <section>
      <input id=${"file-${self.name}"} type="file" ayu:onfile=${fn(f: html.File) -> Item { self.picked(f) }}/>
      <input id=${"note-${self.name}"} value=${self.note} oninput=${fn(s: String) -> Item { self.with(note: s) }}/>
      <button id=${"save-${self.name}"} onclick=${self.save()}>save</button>
      <button id=${"twice-${self.name}"} onclick=${self.twice()}>twice</button>
      <button id=${"odd-${self.name}"} onclick=${self.odd()}>odd</button>
      <p>${self.name}: ${self.note} ${self.said}</p>
    </section>
}

struct App derives With { a: Item, b: Option[Item] }

fn second(p: App) -> html.Html[App] = match p.b {
  Some(b) => b.view()
  None => <p>gone</p>
}

fn view(p: App) -> html.Html[App] =
  <main>
    ${p.a.view()}
    ${second(p)}
  </main>

fn opened(p: App, u: url.Url) -> App =
  if u.path() == "/gone" { p.with(b: None) } else { p.with(b: Some(Item.new("b"))) }

pub fn main() -> browser.App[App] with Dom =
  browser.page_app(App { a: Item.new("a"), b: Some(Item.new("b")) }, view, opened)
"#;

fn built(name: &str, src: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-run-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let out = dir.join("web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    out
}

/// What `script` prints, run against the app; `None` when there is no Node
/// that can wait inside a module (JSPI), unless the script does without.
fn driven(name: &str, before: &str, script: &str) -> Option<String> {
    let out = built(name, APP);
    let node = |args: &[&str]| std::process::Command::new("node").args(args).output();
    let can = node(&[
        "-e",
        "process.exit(typeof WebAssembly.promising === 'function' ? 0 : 1)",
    ]);
    if !can.is_ok_and(|o| o.status.success()) && before.is_empty() {
        eprintln!("no node with JSPI: not running the web app");
        return None;
    }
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

/// JavaScript's stale closure, and React's update on an unmounted component:
/// what is typed while a job waits stays, and an answer for a part that has
/// gone goes nowhere, though the job goes on to its end.
#[test]
fn a_job_waits_while_the_page_goes_on() {
    let Some(said) = driven(
        "on",
        "",
        r#"
click("save-a");
await wait(2);
type("note-a", "typed");
say("asked");
asked[0].answer(200, slot(1));
await wait(5);
say("slot");
asked[1].answer(200, "");
await wait(5);
asked[2].answer(200, '"A"');
await wait(5);
say("done");
click("save-b");
await wait(2);
back("/gone");
asked[3].answer(200, slot(2));
await wait(5);
asked[4].answer(200, "");
await wait(5);
asked[5].answer(200, '"B"');
await wait(5);
say("gone");
for (const r of asked) console.log(r.what);
console.log(failures.length);
"#,
    ) else {
        return;
    };
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        [
            "asked: a: typed saving | b: -",
            "slot: a: typed saving | b: -",
            "done: a: typed saved A | b: -",
            "gone: a: typed saved A | gone",
            r#"POST /slots {"name":"a"}"#,
            "PUT https://store.example/1?sig=x a",
            r#"POST /done {"id":1,"url":"https://store.example/1?sig=x"}"#,
            r#"POST /slots {"name":"b"}"#,
            "PUT https://store.example/2?sig=x b",
            r#"POST /done {"id":2,"url":"https://store.example/2?sig=x"}"#,
            "0",
        ]
    );
}

/// Two jobs at once, whose answers come in the same turn: each gets its own
/// (a shared buffer that the second overwrites, as with `errno` or a static
/// result in C).
#[test]
fn two_jobs_answers_are_not_mixed() {
    let Some(said) = driven(
        "two",
        "",
        r#"
click("save-a");
click("save-b");
await wait(2);
asked[1].answer(200, slot(22));
asked[0].answer(200, slot(11));
await wait(5);
for (const r of asked.slice(2).sort((x, y) => (x.what < y.what ? -1 : 1))) { console.log(r.what); r.answer(200, ""); }
await wait(5);
for (const r of asked.slice(4)) r.answer(200, r.what.includes("11") ? '"eleven"' : '"twenty-two"');
await wait(5);
say("both");
"#,
    ) else {
        return;
    };
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        [
            "PUT https://store.example/11?sig=x a",
            "PUT https://store.example/22?sig=x b",
            "both: a: saved eleven | b: saved twenty-two",
        ]
    );
}

/// An unhandled rejection: a call that fails is an `Err` where it is made,
/// `?` leaves the job, and the calls after it are not made. `fetch`'s own
/// trap too: a status such as 403 is not a success.
#[test]
fn a_call_that_fails_ends_the_job_there() {
    let Some(said) = driven(
        "fails",
        "",
        r#"
click("save-a");
await wait(2);
asked[0].fail();
await wait(5);
say("no network");
click("save-a");
await wait(2);
asked[1].answer(200, slot(1));
await wait(5);
asked[2].answer(403, "expired", { "content-type": "text/plain", "content-encoding": "gzip" });
await wait(5);
say("refused");
click("odd-a");
await wait(5);
say("a setting a page cannot keep to");
type("note-a", "still here");
say("goes on");
console.log(asked.length, failures.length);
"#,
    ) else {
        return;
    };
    let lines: Vec<&str> = said.lines().collect();
    assert!(
        lines[0].contains("failed") && lines[0].contains("the network failed"),
        "{said}"
    );
    // The browser has read the gzip already: it is not read again.
    assert!(lines[1].contains("not stored: 403 expired"), "{said}");
    assert!(lines[2].contains("a page cannot choose"), "{said}");
    assert!(lines[3].contains("a: still here"), "{said}");
    assert_eq!(lines[4], "3 0", "{said}");
}

/// A file input's event asks as any other does, in a page its parts' own code
/// changes, and gets the file's bytes, not the browser's made-up path
/// (`C:\\fakepath\\`).
#[test]
fn a_file_picked_starts_a_job() {
    let Some(said) = driven(
        "file",
        "",
        r#"
const input = byId(root, "file-b");
input.value = "C:\\fakepath\\cat.png";
input.files = [new File([new Uint8Array(3000)], "cat.png", { type: "image/png" })];
input.fire("change");
await wait(10);
say("picked");
console.log(asked[0].what);
"#,
    ) else {
        return;
    };
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        [
            "picked: a: - | b: sending cat.png",
            r#"POST /slots {"name":"cat.png image/png 3000"}"#,
        ]
    );
}

/// What `done` asks for is asked, and its answer comes back.
#[test]
fn an_answer_can_ask_again() {
    let Some(said) = driven(
        "again",
        "",
        r#"
const round = async (from, name) => {
  asked[from].answer(200, slot(from));
  await wait(5);
  asked[from + 1].answer(200, "");
  await wait(5);
  asked[from + 2].answer(200, JSON.stringify(name));
  await wait(5);
};
click("twice-b");
await wait(2);
await round(0, "one");
say("asks again");
await round(3, "two");
say("answered");
"#,
    ) else {
        return;
    };
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        [
            "asks again: a: - | b: saving",
            "answered: a: - | b: saved two"
        ]
    );
}

/// State that leaks between tasks where one waits (Python's thread-locals
/// under asyncio, before `contextvars`): the level logs are written from is
/// one for the module, so a job may not set it. No event does either.
#[test]
fn a_job_does_not_set_the_log_level() {
    let err = refused(
        "log",
        &APP.replacen(
            "http.Error] with Net {",
            "http.Error] with Net, Log[Error] {",
            1,
        ),
    );
    assert!(err.contains("needs the capability Log"), "{err}");
}

/// A browser without JSPI: the job's calls are errors, which the page can
/// show, and the page itself works.
#[test]
fn a_browser_that_cannot_wait_says_so() {
    let Some(said) = driven(
        "without",
        "delete WebAssembly.promising; delete WebAssembly.Suspending;",
        r#"
click("save-a");
await wait(5);
type("note-a", "works");
say("without");
console.log(asked.length, failures.length);
"#,
    ) else {
        return;
    };
    let lines: Vec<&str> = said.lines().collect();
    assert!(
        lines[0].contains("a: works failed") && lines[0].contains("cannot wait"),
        "{said}"
    );
    assert_eq!(lines[1], "0 0");
}

fn refused(name: &str, src: &str) -> String {
    let dir = std::env::temp_dir().join(format!("ayu-run-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        dir.join("web").to_str().unwrap(),
    ]);
    assert!(!ok, "it compiled");
    err
}

/// A page frozen by a synchronous request (`XMLHttpRequest` with `async`
/// false): a call that waits cannot be made in an event, nor in `main`.
#[test]
fn an_event_cannot_wait() {
    let err = refused(
        "event",
        &APP.replace(
            "onclick=${self.save()}",
            "onclick=${self.saved(upload(self.name))}",
        ),
    );
    assert!(err.contains("Net"), "{err}");
    let err = refused(
        "main",
        &APP.replace(
            "with Dom =\n  browser.page_app(App { a: Item.new(\"a\")",
            "with Dom, Net =\n  browser.page_app(App { a: Item.new(\"a\").saved(upload(\"a\"))",
        ),
    );
    assert!(err.contains("browser.run"), "{err}");
}
