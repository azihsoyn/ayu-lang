// What an operation asks for besides the next value (SPEC §10.4), carried out
// once the page is drawn: timers, calls to the page's own server (SPEC §10.6),
// and what the browser does. `tests/web_effects.rs` and `tests/web_fetch.rs`
// have the parts of one page side by side.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"
import "std/url"

struct Model derives Eq, Show, With {
  toast: String
  ticks: Int
}

impl Model {
  fn save(self) -> Model with Dom {
    browser.after(20, Model.hide)
    self.with(toast: "saved")
  }

  fn hide(self) -> Model = self.with(toast: "")

  fn tick(self) -> Model with Dom {
    if self.ticks < 2 {
      browser.after(5, Model.tick)
    }
    self.with(ticks: self.ticks + 1)
  }
}

fn opened(m: Model, _: url.Url) -> Model with Dom {
  browser.after(5, Model.tick)
  m
}

fn view(m: Model) -> html.Html[Model] =
  <div><button onclick=${m.save()}>Save</button><span>${m.toast} ${m.ticks}</span></div>

pub fn main() -> browser.App[Model] with Dom = browser.page_app(Model { toast: "", ticks: 0 }, view, opened)

test "a save shows a toast, and hides it later" with Dom {
  let page = browser.trial(Model { toast: "", ticks: 0 }, view, opened, "/").wait(100)
  assert_eq(page.value().ticks, 3)
  let saved = page.click("Save")
  assert_eq(saved.wait(19).value().toast, "saved")
  assert_eq(saved.wait(20).value().toast, "")
}
"#;

#[test]
fn a_timer_runs_out_in_a_test_without_waiting() {
    let dir = std::env::temp_dir().join(format!("ayu-commands-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("timers.ayu");
    std::fs::write(&app, APP).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    // `ayu screens` goes on by what the timers bring, too.
    let shots = dir.join("shots");
    let (ok, out, err) = ayu_cli(&[
        "screens",
        app.to_str().unwrap(),
        "-o",
        shots.to_str().unwrap(),
    ]);
    assert!(
        ok && out.starts_with("7 screens within 3 steps"),
        "{out}{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn timers_run_out_in_the_page() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-timers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("timers.ayu");
    std::fs::write(&app, APP).unwrap();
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
    // `opened` sets a timer that sets another, three times; a save shows a
    // toast that a timer hides.
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const app = await start(readFileSync(new URL("./timers.wasm", import.meta.url)), null);
const lines = [app.html()];
await wait(100);
lines.push(app.html());
app.dispatch(0);
lines.push(app.html());
await wait(100);
lines.push(app.html());
console.log(lines.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            r#"<div><button onclick="0">Save</button><span> 0</span></div>"#,
            r#"<div><button onclick="0">Save</button><span> 3</span></div>"#,
            r#"<div><button onclick="0">Save</button><span>saved 3</span></div>"#,
            r#"<div><button onclick="0">Save</button><span> 3</span></div>"#,
        ],
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

const CALLS: &str = r#"
import "std/browser"
import "std/html"
import "std/http"
import "std/json"

struct Todo derives Eq, Show, Json {
  id: Int
  text: String
}

struct NewTodo derives Json {
  text: String
}

struct At derives Json {
  id: Int
}

fn add_todo() -> http.Endpoint[http.Body[NewTodo], Todo] = http.post("/todos").status(201)

fn remove_todo() -> http.Endpoint[http.Path[At], ()] = http.delete("/todos/:id").no_content()

// An endpoint that answers bytes: they are sent and come as they are.
fn report() -> http.Endpoint[(), Bytes] = http.get("/report")

struct Model derives Eq, Show, With {
  items: Array[Todo]
  said: String
}

impl Model {
  fn add(self) -> Model with Dom {
    browser.fetch(add_todo(), http.Body(NewTodo { text: "milk\nand eggs" }), Model.added)
    self
  }

  fn added(self, r: Result[Todo, http.Error]) -> Model = match r {
    Ok(t) => self.with(items: self.items.push(t), said: "added ${t.id}")
    Err(e) => self.failed(e)
  }

  fn remove(self) -> Model with Dom {
    browser.fetch(remove_todo(), http.Path(At { id: 1 }), Model.removed)
    self
  }

  fn removed(self, r: Result[(), http.Error]) -> Model = match r {
    Ok(_) => Model { items: [], said: "removed" }
    Err(e) => self.failed(e)
  }

  fn load(self) -> Model with Dom {
    browser.fetch(report(), (), Model.loaded)
    self
  }

  fn loaded(self, r: Result[Bytes, http.Error]) -> Model = match r {
    Ok(b) => self.with(said: "${b.len()} bytes, the last ${b.get(b.len() - 1).unwrap_or(-1)}")
    Err(e) => self.failed(e)
  }

  fn failed(self, e: http.Error) -> Model = self.with(said: "${e.status}: ${e.message}")
}

fn view(m: Model) -> html.Html[Model] =
  <div>
    <button onclick=${m.add()}>add</button>
    <button onclick=${m.remove()}>remove</button>
    <button onclick=${m}>away</button>
    <button onclick=${m.load()}>fetch</button>
    <span>${m.items.len()} ${m.said}</span>
  </div>

pub fn main() -> browser.App[Model] with Dom = browser.page_app(Model { items: [], said: "" }, view, fn(m, _) { m })

test "what is asked is seen, and answered as the server would" with Dom {
  let page = browser.trial(Model { items: [], said: "" }, view, fn(m, _) { m }, "/")
  let asked = page.click("add")
  assert_eq(asked.asked(), ["POST /todos {\"text\":\"milk\\nand eggs\"}"])
  let added = asked.answer(add_todo(), Ok(Todo { id: 1, text: "milk" }))
  assert_eq(added.value().said, "added 1")
  assert(added.asked().is_empty())
  let gone = added.click("remove")
  assert_eq(gone.asked(), ["DELETE /todos/1"])
  assert_eq(gone.answer(remove_todo(), Err(http.error(404, "there is no todo 1"))).value().said, "404: there is no todo 1")
}

test "an endpoint that answers bytes sends them as they are" {
  let res = http.router(http.request("GET", "/report")).handle(report(), fn(_: ()) -> Result[Bytes, http.Error] { Ok(Bytes.filled(3, 7)) }).response()
  assert_eq(res.header("Content-Type"), Some("application/octet-stream"))
  assert_eq(res.body, Bytes.filled(3, 7))
}
"#;

#[test]
fn calls_reach_the_server_and_answers_come_back() {
    let dir = std::env::temp_dir().join(format!("ayu-calls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("calls.ayu");
    std::fs::write(&app, CALLS).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("2 passed"), "{out}{err}");
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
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
    // `fetch` is a stand-in that answers as a server would: a body of
    // several lines, no content, a problem, the network failing. (A path that
    // is not this server's does not compile: see below.)
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const asked = [];
let next = null;
const fetch = async (url, init) => {
  asked.push(`${init.method} ${url} ${init.headers["Content-Type"] ?? "-"} ${init.body ?? "-"}`);
  return next();
};
const answer = (status, text) => () => ({ status, text: async () => text });
// As a browser answers JSON: a success's body is taken as its bytes.
const json = (status, text) => () => ({
  status,
  ok: status >= 200 && status < 300,
  headers: { get: (n) => (n.toLowerCase() === "content-type" ? "application/json" : null) },
  arrayBuffer: async () => new TextEncoder().encode(text).buffer,
  text: async () => text,
});
const app = await start(readFileSync(new URL("./calls.wasm", import.meta.url)), null, { fetch });
const span = () => app.html().match(/<span>(.*)<\/span>/s)[1];
const lines = [];
// A body of several lines, and one with newlines inside its strings.
next = answer(201, '{\n  "id": 1,\n  "text": "milk\\nand eggs"\n}');
app.dispatch(0);
await wait(20);
lines.push(span());
// No content: `()`.
next = answer(204, "");
app.dispatch(1);
await wait(20);
lines.push(span());
// A problem, as the server writes it.
next = answer(422, '{"title":"Unprocessable Content","status":422,"detail":"text: expected a String"}');
app.dispatch(0);
await wait(20);
lines.push(span());
// The network fails.
next = () => { throw new TypeError("network down"); };
app.dispatch(0);
await wait(20);
lines.push(span());
// Bytes, as they are: none of them is text, and none is lost.
const bytes = new Uint8Array(70000).map((_, i) => (i * 7) % 256);
next = () => ({
  status: 200,
  ok: true,
  headers: { get: (n) => (n.toLowerCase() === "content-type" ? "application/octet-stream" : null) },
  arrayBuffer: async () => bytes.buffer,
});
app.dispatch(3);
await wait(20);
lines.push(span());
// Bytes another server sent as JSON, in base64.
next = answer(200, '"AP8H"');
app.dispatch(3);
await wait(20);
lines.push(span());
// The same, as JSON sent as bytes: a body, no content, a problem, and
// bytes in base64.
next = json(201, '{\n  "id": 1,\n  "text": "milk\\nand eggs"\n}');
app.dispatch(0);
await wait(20);
lines.push(span());
next = json(204, "");
app.dispatch(1);
await wait(20);
lines.push(span());
next = json(422, '{"title":"Unprocessable Content","status":422,"detail":"text: expected a String"}');
app.dispatch(0);
await wait(20);
lines.push(span());
next = json(200, '"AP8H"');
app.dispatch(3);
await wait(20);
lines.push(span());
console.log(asked.join("\n"));
console.log(lines.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            r#"POST /todos application/json {"text":"milk\nand eggs"}"#,
            "DELETE /todos/1 - -",
            r#"POST /todos application/json {"text":"milk\nand eggs"}"#,
            r#"POST /todos application/json {"text":"milk\nand eggs"}"#,
            "GET /report - -",
            "GET /report - -",
            r#"POST /todos application/json {"text":"milk\nand eggs"}"#,
            "DELETE /todos/1 - -",
            r#"POST /todos application/json {"text":"milk\nand eggs"}"#,
            "GET /report - -",
            "1 added 1",
            "0 removed",
            "0 422: text: expected a String",
            "0 0: network down",
            "0 70000 bytes, the last 9",
            "0 3 bytes, the last 7",
            "1 added 1",
            "0 removed",
            "0 422: text: expected a String",
            "0 3 bytes, the last 7",
        ],
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_endpoints_path_is_written_out_and_is_this_servers() {
    // So `ayu caps` lists what a page calls without running it, and a page
    // cannot be made to call another host (SPEC §10.6).
    let dir = std::env::temp_dir().join(format!("ayu-call-paths-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, path, want) in [
        (
            "built",
            "\"/todos/\" + \"x\"",
            "an endpoint's path is written out, as `http.get(\"/todos\")`",
        ),
        (
            "elsewhere",
            "\"//elsewhere.example/x\"",
            "an endpoint's path is on the program's own server",
        ),
        ("relative", "\"todos\"", "it starts with `/`"),
    ] {
        let file = dir.join(format!("{name}.ayu"));
        std::fs::write(
            &file,
            format!("import \"std/http\"\n\nfn e() -> http.Endpoint[(), ()] = http.get({path})\n\npub fn main() {{}}\n"),
        )
        .unwrap();
        let (ok, out, err) = ayu_cli(&["check", file.to_str().unwrap()]);
        assert!(!ok && err.contains(want), "{name}: {out}{err}");
    }
    // `ayu caps` lists the endpoints `main` reaches: the page's calls, not an
    // endpoint nothing uses, nor one only a test does.
    let app = dir.join("calls.ayu");
    std::fs::write(
        &app,
        CALLS.replace(
            "pub fn main()",
            "pub fn unused() -> http.Endpoint[(), ()] = http.get(\"/never\")\n\nfn tested() -> http.Endpoint[(), ()] = http.get(\"/tested\")\n\ntest \"only a test\" {\n  assert_eq(\"${tested().call(())}\", \"GET /tested\")\n}\n\npub fn main()",
        ),
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["caps", app.to_str().unwrap()]);
    assert!(ok, "{err}");
    let listed = out.split("\nendpoints").nth(1).unwrap_or_default();
    assert_eq!(
        listed.lines().skip(1).collect::<Vec<_>>(),
        ["  DELETE /todos/:id", "  GET /report", "  POST /todos"],
        "{out}"
    );
    let (ok, json, err) = ayu_cli(&["caps", "--json", app.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(
        json.contains(r#""endpoints":[{"method":"DELETE","path":"/todos/:id"},{"method":"GET","path":"/report"},{"method":"POST","path":"/todos"}]"#),
        "{json}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// An app started by a program that is not a page would draw nothing and say
/// nothing: it is refused where `main` starts it, whether or not `main` says
/// `Dom`, with what a page's `main` looks like.
#[test]
fn an_app_is_not_started_outside_a_page() {
    let program = |clause: &str| {
        format!(
            "import \"std/browser\"\nimport \"std/html\"\n\n\
             fn view(n: Int) -> html.Html[Int] = html.text(\"${{n}}\")\n\
             pub fn main() with {clause} {{\n  let _ = browser.page_app(0, view, fn(n, _) {{ n }})\n  print(\"on\")\n}}\n"
        )
    };
    for clause in ["Stdio", "Stdio, Dom"] {
        let e = ayu::check(&program(clause)).err().expect(clause);
        assert_eq!(e.span.line, 6, "{clause}: {}", e.message);
        assert!(
            e.message
                .contains("'std/browser.page_app' runs only in a browser")
                && e.message
                    .contains("`pub fn main() -> browser.App[State] with Dom`"),
            "{clause}: {}",
            e.message
        );
    }
}

const SEARCH: &str = r#"
import "std/browser"
import "std/html"
import "std/http"
import "std/json"

struct By derives Json {
  text: String
}

fn search() -> http.Endpoint[http.Query[By], String] = http.get("/search")

fn other() -> http.Endpoint[http.Query[By], String] = http.get("/other")

struct Model derives Eq, Show, With {
  text: String
  found: String
}

impl Model {
  fn typed(self, text: String) -> Model with Dom {
    browser.debounce(20, Model.search)
    self.with(text: text)
  }

  fn search(self) -> Model with Dom {
    browser.fetch(search(), http.Query(By { text: self.text }), Model.heard)
    self
  }

  fn look(self) -> Model with Dom {
    browser.fetch(other(), http.Query(By { text: "other" }), Model.heard)
    self
  }

  fn heard(self, r: Result[String, http.Error]) -> Model = self.with(found: self.found + match r {
    Ok(t) => "[${t}]"
    Err(e) => "[${e.status}]"
  })
}

fn view(m: Model) -> html.Html[Model] =
  <div>
    <input oninput=${fn(s: String) { m.typed(s) }}/>
    <button onclick=${m.search()}>search</button>
    <button onclick=${m.look()}>other</button>
    <span>${m.found}</span>
  </div>

pub fn main() -> browser.App[Model] with Dom = browser.page_app(Model { text: "", found: "" }, view, fn(m, _) { m })
"#;

/// The race of a search as one types: the answer to what was typed first
/// comes last, and is shown for what was typed last.
#[test]
fn a_call_is_given_up_for_the_next_of_its_request() {
    let dir = std::env::temp_dir().join(format!("ayu-cancel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("search.ayu");
    std::fs::write(&app, SEARCH).unwrap();
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    for vdom in [false, true] {
        let out = dir.join(if vdom { "vdom" } else { "web" });
        let mut args = vec![
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ];
        if vdom {
            args.push("--vdom");
        }
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{err}");
        // `fetch` answers when it is told to. It does not heed the signal
        // where `deaf`, as an answer that was on its way already does not.
        std::fs::write(
            out.join("drive.mjs"),
            r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let asked = [];
let deaf = false;
const fetch = (url, { signal }) => new Promise((yes, no) => {
  const call = { url, signal, yes: (text) => yes({ status: 200, text: async () => JSON.stringify(text) }), raw: yes };
  asked.push(call);
  if (!deaf) signal.addEventListener("abort", () => no(signal.reason));
});
const lines = [];
const open = async () => {
  asked = [];
  return start(readFileSync(new URL("./search.wasm", import.meta.url)), null, { fetch });
};
const say = (what, app) => lines.push(`${what}: ${app.html().match(/<span>(.*)<\/span>/s)[1]} (${asked.map((c) => `${c.url.split("=")[1]}${c.signal.aborted ? " given up" : ""}`).join(", ")})`);
const [TYPE, SEARCH, OTHER] = [0, 1, 2];

let app = await open();
for (const text of ["a", "ay", "ayu"]) app.dispatch(TYPE, text);
await wait(60);
asked[0].yes("ayu");
await wait(5);
say("typed at once", app);

for (deaf of [false, true]) {
  app = await open();
  app.dispatch(TYPE, "a");
  await wait(60);
  app.dispatch(TYPE, "ay");
  await wait(60);
  asked[1].yes("ay");
  await wait(5);
  asked[0].yes("a");
  await wait(5);
  say(deaf ? "the first answer last, sent already" : "the first answer last", app);
}
deaf = false;

app = await open();
app.dispatch(SEARCH);
await wait(5);
app.dispatch(OTHER);
await wait(5);
app.dispatch(SEARCH);
await wait(5);
asked[1].yes("other");
await wait(5);
say("asked again, and another request is not given up", app);

// Given up with the answer half read.
app = await open();
app.dispatch(SEARCH);
await wait(5);
let fail;
asked[0].raw({ status: 200, text: () => new Promise((_, no) => { fail = no; }) });
await wait(5);
app.dispatch(SEARCH);
fail(asked[0].signal.reason);
await wait(5);
say("given up half read", app);

// The network fails with the answer half read: the app hears of it.
app = await open();
app.dispatch(SEARCH);
await wait(5);
asked[0].raw({ status: 200, text: () => Promise.reject(new TypeError("terminated")) });
await wait(5);
say("failed half read", app);
console.log(lines.join("\n"));
"#,
        )
        .unwrap();
        let node = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&node.stdout);
        assert_eq!(
            stdout.lines().collect::<Vec<_>>(),
            [
                "typed at once: [ayu] (ayu)",
                "the first answer last: [ay] (a given up, ay)",
                "the first answer last, sent already: [ay] (a given up, ay)",
                "asked again, and another request is not given up: [other] ( given up, other, )",
                "given up half read:  ( given up, )",
                "failed half read: [0] ()",
            ],
            "vdom {vdom}: {}",
            String::from_utf8_lossy(&node.stderr)
        );
        assert!(node.status.success(), "{:?}", node);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const PLACES: &str = r#"
import "std/browser"
import "std/html"
import "std/url"

struct Model derives Eq, Show, With {
  editing: Bool
  lines: Array[Int]
}

impl Model {
  fn edit(self) -> Model with Dom {
    browser.focus("title")
    self.with(editing: true)
  }

  fn add(self) -> Model with Dom {
    let n = self.lines.len() + 1
    browser.scroll_to("line \"${n}\"")
    self.with(lines: self.lines.push(n))
  }

  fn lost(self) -> Model with Dom {
    browser.focus("outside")
    browser.scroll_to("outside")
    browser.focus("")
    self
  }

  fn title(self) -> Model with Dom {
    browser.focus("heading")
    self
  }
}

fn opened(m: Model, _: url.Url) -> Model with Dom = m.title()

fn view(m: Model) -> html.Html[Model] =
  <div>
    <h1 id="heading">Lines</h1>
    <button onclick=${m.edit()}>edit</button>
    <button onclick=${m.add()}>add</button>
    <button onclick=${m.lost()}>lost</button>
    <button onclick=${m.title()}>title</button>
    $if m.editing { <input id="title" value="a"/> }
    <ul>$for n in m.lines key n {<li id=${"line \"${n}\""}>${n}</li>}</ul>
  </div>

pub fn main() -> browser.App[Model] with Dom = browser.page_app(Model { editing: false, lines: [] }, view, opened)

test "where to go is noted" with Dom {
  let page = browser.trial(Model { editing: false, lines: [] }, view, opened, "/").click("edit").click("add")
  assert_eq(page.did(), ["focus heading", "focus title", "scroll_to line \"1\""])
}
"#;

/// Elsewhere, focusing what a change brings fails because it runs before the
/// page is drawn, an `id` with a quote or a space breaks the selector, and a
/// wrong `id` says nothing.
#[test]
fn focus_and_scroll_reach_what_the_same_message_brings() {
    let dir = std::env::temp_dir().join(format!("ayu-places-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("places.ayu");
    std::fs::write(&app, PLACES).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    let (page, _) = PLACES.split_once("\ntest \"").unwrap();
    std::fs::write(&app, page).unwrap();
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    for vdom in [false, true] {
        let out = dir.join(if vdom { "vdom" } else { "web" });
        let mut args = vec![
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ];
        if vdom {
            args.push("--vdom");
        }
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{err}");
        assert!(!err.contains("drawn by `view`"), "{err}");
        // The page is drawn into the stand-in for the DOM, given what the
        // two commands ask of an element.
        std::fs::write(
            out.join("drive.mjs"),
            r##"
import { start } from "./ayu.js";
import { document, mount as element } from "./dom.js";
import { readFileSync } from "node:fs";
const lines = [];
let active = null;
console.warn = (text) => lines.push(`warned: ${text}`);
globalThis.document = document;
globalThis.CSS = { escape: (s) => s.replace(/["\\]/g, "\\$&") };
const body = element();
const outside = document.createElement("input");
outside.setAttribute("id", "outside");
body.appendChild(outside);
const mount = element();
body.appendChild(mount);
const all = (n) => [n, ...n.childNodes.flatMap(all)];
const named = (n) => `${n.tag}#${n.id ?? n.getAttribute("id")}`;
Object.assign(Object.getPrototypeOf(mount), {
  querySelector(selector) {
    const id = JSON.parse(selector.match(/^\[id=(".*")\]$/)[1]);
    return all(this).slice(1).find((n) => n.tag && (n.id ?? n.getAttribute("id")) === id) ?? null;
  },
  getRootNode: () => ({ activeElement: active }),
  matches: () => false,
  focus() {
    if (this.tag !== "input") return;
    active = this;
    lines.push(`focus ${named(this)}`);
  },
  addEventListener(kind, f) { ((this.heard ??= {})[kind] ??= []).push(f); },
  scrollIntoView() { lines.push(`scroll ${named(this)}`); },
});
const buttons = () => all(mount).filter((n) => n.tag === "button");
const app = await start(readFileSync(new URL("./places.wasm", import.meta.url)), mount);
for (const n of [0, 1, 1, 2, 3]) {
  lines.push(`click ${n}`);
  const target = buttons()[n];
  for (let at = target; at; at = at.parentNode) {
    for (const f of at.heard?.click ?? []) f({ target, currentTarget: at, preventDefault() {} });
  }
}
console.log(lines.join("\n"));
"##,
        )
        .unwrap();
        let node = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&node.stdout);
        let missing = |f: &str, id: &str| {
            format!("warned: browser.{f}: the app shows no element with the id {id}")
        };
        let refused = "warned: browser.focus: the element with the id \"heading\" does not take the focus (is it disabled or hidden, or does it need a tabindex?)";
        assert_eq!(
            stdout.lines().collect::<Vec<_>>(),
            [
                refused,
                "click 0",
                "focus input#title",
                "click 1",
                "scroll li#line \"1\"",
                "click 1",
                "scroll li#line \"2\"",
                "click 2",
                &missing("focus", "\"outside\""),
                &missing("scroll_to", "\"outside\""),
                &missing("focus", "\"\""),
                "click 3",
                refused,
            ],
            "vdom {vdom}: {}",
            String::from_utf8_lossy(&node.stderr)
        );
        assert!(node.status.success(), "{:?}", node);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const RESET: &str = r#"
import "std/browser"
import "std/html"

struct Model derives Eq, Show, With {
  city: String
  news: Bool
}

impl Model {
  fn move(self) -> Model = Model { city: "Osaka", news: !self.news }

  fn save(self) -> Model with Dom {
    browser.reset("new \"user\"")
    self
  }

  fn lose(self) -> Model with Dom {
    browser.reset("outside")
    browser.reset("title")
    self
  }
}

fn view(m: Model) -> html.Html[Model] =
  <div>
    <h1 id="title">Users</h1>
    <button onclick=${m.move()}>move</button>
    <button onclick=${m.save()}>save</button>
    <button onclick=${m.lose()}>lost</button>
    <form id=${"new \"user\""}>
      <input name="reset" aria-label="Name"/>
      <input name="country" aria-label="Country" value="Japan"/>
      <input name="elements" aria-label="City" value=${m.city}/>
      <input name="terms" type="checkbox" aria-label="Terms" checked="true"/>
      <input name="news" type="checkbox" aria-label="News" checked=${m.news}/>
    </form>
  </div>

pub fn main() -> browser.App[Model] with Dom = browser.page_app(Model { city: "Tokyo", news: true }, view, fn(m, _) { m })

test "putting a form back is noted" with Dom {
  let page = browser.trial(Model { city: "", news: false }, view, fn(m, _) { m }, "/").click("save")
  assert_eq(page.did(), ["reset new \"user\""])
}
"#;

/// Elsewhere, a form put back forgets the values the page set as properties,
/// and an input named "reset" or "elements" hides the form's own.
#[test]
fn a_form_put_back_is_as_the_page_draws_it() {
    let dir = std::env::temp_dir().join(format!("ayu-reset-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("reset.ayu");
    std::fs::write(&app, RESET).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    let (page, _) = RESET.split_once("\ntest \"").unwrap();
    std::fs::write(&app, page).unwrap();
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    for vdom in [false, true] {
        let out = dir.join(if vdom { "vdom" } else { "web" });
        let mut args = vec![
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ];
        if vdom {
            args.push("--vdom");
        }
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{err}");
        assert!(!err.contains("drawn by `view`"), "{err}");
        // The page is drawn into the stand-in for the DOM, given a form whose
        // `reset` knows attributes alone and whose inputs hide its own names,
        // as a browser's does.
        std::fs::write(
            out.join("drive.mjs"),
            r##"
import { start } from "./ayu.js";
import { document, mount as element } from "./dom.js";
import { readFileSync } from "node:fs";
const lines = [];
console.warn = (text) => lines.push(`warned: ${text}`);
globalThis.document = document;
globalThis.CSS = { escape: (s) => s.replace(/["\\]/g, "\\$&") };
const all = (n) => [n, ...n.childNodes.flatMap(all)];
const id = (n) => n.id ?? n.getAttribute("id");
globalThis.window = {
  HTMLFormElement: class {
    static [Symbol.hasInstance](n) { return n.tag === "form"; }
    get elements() { return all(this).filter((n) => n.tag === "input"); }
    reset() {
      for (const n of all(this).filter((n) => n.tag === "input")) {
        n.value = n.getAttribute("value") ?? "";
        n.checked = n.getAttribute("checked") != null;
      }
    }
  },
};
const body = element();
const outside = document.createElement("form");
outside.setAttribute("id", "outside");
body.appendChild(outside);
const mount = element();
body.appendChild(mount);
Object.assign(Object.getPrototypeOf(mount), {
  querySelector(selector) {
    const wanted = JSON.parse(selector.match(/^\[id=(".*")\]$/)[1]);
    return all(this).slice(1).find((n) => n.tag && id(n) === wanted) ?? null;
  },
  addEventListener(kind, f) { ((this.heard ??= {})[kind] ??= []).push(f); },
});
await start(readFileSync(new URL("./reset.wasm", import.meta.url)), mount);
const form = all(mount).find((n) => n.tag === "form");
const inputs = all(form).filter((n) => n.tag === "input");
form.reset = inputs[0];
form.elements = inputs[2];
const click = (n) => {
  const target = all(mount).filter((n) => n.tag === "button")[n];
  for (let at = target; at; at = at.parentNode) {
    for (const f of at.heard?.click ?? []) f({ target, currentTarget: at, preventDefault() {} });
  }
};
const say = (what) => lines.push(`${what}: ${inputs.map((n, i) => (i < 3 ? n.value ?? "" : Boolean(n.checked))).join(" | ")}`);
const fill = () => {
  for (const n of inputs.slice(0, 3)) n.value = "typed";
  inputs[3].checked = false;
  inputs[4].checked = !inputs[4].checked;
};
fill();
click(1);
say("saved");
click(0);
fill();
click(1);
say("moved, and saved");
click(2);
console.log(lines.join("\n"));
"##,
        )
        .unwrap();
        let node = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&node.stdout);
        assert_eq!(
            stdout.lines().collect::<Vec<_>>(),
            [
                "saved:  | Japan | Tokyo | true | true",
                "moved, and saved:  | Japan | Osaka | true | false",
                "warned: browser.reset: the app shows no element with the id \"outside\"",
                "warned: browser.reset: the element with the id \"title\" is not a form",
            ],
            "vdom {vdom}: {}",
            String::from_utf8_lossy(&node.stderr)
        );
        assert!(node.status.success(), "{:?}", node);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
