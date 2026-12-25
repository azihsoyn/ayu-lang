// `browser.fetch` (SPEC §10.4, "Parts with a value of their own"): an event
// of an app of parts asks its server, and the answer comes back to the part
// that asked, made from the part's value when it comes. Each test is named
// after a failure that other frameworks are known for.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"
import "std/http"
import "std/json"
import "std/url"

struct By derives Json {
  q: String
}

struct Customer derives Json {
  id: Int
  name: String
}

pub fn search() -> http.Endpoint[http.Query[By], String] = http.get("/search")

pub fn rename() -> http.Endpoint[http.Body[Customer], Customer] = http.post("/rename")

pub fn look() -> http.Endpoint[(), String] = http.get("/look")

enum Remote[T] {
  NotAsked
  Loading
  Failed(String)
  Loaded(T)
}

fn shown(r: Remote[String]) -> String = match r {
  NotAsked => "-"
  Loading => "..."
  Failed(e) => "failed: ${e}"
  Loaded(x) => x
}

struct Search derives With {
  text: String
  found: Remote[String]
}

impl Search {
  fn new() -> Search = Search { text: "", found: NotAsked }

  fn typed(self, s: String) -> Search with Dom {
    browser.fetch(search(), http.Query(By { q: s }), fn(now: Search, r: Result[String, http.Error]) -> Search {
      now.with(found: match r {
        Ok(x) => Loaded(x)
        Err(e) => Failed(e.message)
      })
    })
    self.with(text: s, found: Loading)
  }

  fn view(self) -> html.Html[Search] =
    <section>
      <input id="q" value=${self.text} oninput=${fn(s: String) -> Search { self.typed(s) }}/>
      <p>${shown(self.found)}</p>
    </section>
}

struct Detail derives With {
  id: Int
  name: String
  saving: Bool
  said: String
}

impl Detail {
  fn new(id: Int) -> Detail = Detail { id: id, name: "", saving: false, said: "" }

  fn save(self) -> Detail with Dom {
    browser.fetch(rename(), http.Body(Customer { id: self.id, name: self.name }), fn(now: Detail, r: Result[Customer, http.Error]) -> Detail {
      now.with(saving: false, said: match r {
        Ok(c) => "saved ${c.name}"
        Err(e) => e.message
      })
    })
    self.with(saving: true)
  }

  fn look(self) -> Detail with Dom {
    browser.fetch(look(), (), fn(now: Detail, r: Result[String, http.Error]) -> Detail { now.with(said: r.unwrap_or("failed")) })
    self
  }

  fn view(self) -> html.Html[Detail] =
    <section>
      <input id="name" value=${self.name} oninput=${fn(s: String) -> Detail { self.with(name: s) }}/>
      <button disabled=${self.saving} onclick=${self.save()}>save</button>
      <p>${self.said}</p>
      <p><i id="look"></i><button onclick=${self.look()}>look</button></p>
    </section>
}

enum Place {
  OnSearch
  OnDetail(Detail)
}

struct App derives With {
  place: Place
  search: Search
}

fn place(a: App) -> html.Html[App] = match a.place {
  OnSearch => <p>searching</p>
  OnDetail(d) => d.view()
}

fn view(a: App) -> html.Html[App] =
  <main>
    ${a.search.view()}
    ${place(a)}
  </main>

fn opened(a: App, u: url.Url) -> App with Dom = match u.path().split_once("/customers/") {
  Some((_, id)) => a.with(place: OnDetail(Detail.new(id.to_int().unwrap_or(0))))
  None => a.with(place: OnSearch)
}

pub fn main() -> browser.App[App] with Dom =
  browser.page_app(App { place: OnSearch, search: Search.new() }, view, opened)
"#;

// A stand-in for the DOM and the window: listeners kept, so events can be
// fired, and the address changed as the back button does.
const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
class Node_ {
  constructor(tag, text) { this.tag = tag; this.data = text; this.childNodes = []; this.parentNode = null; this.listeners = {}; this.attrs = {}; }
  appendChild(c) { return this.insertBefore(c, null); }
  insertBefore(c, ref) {
    if (c.parentNode) c.parentNode.removeChild(c);
    const i = ref ? this.childNodes.indexOf(ref) : this.childNodes.length;
    this.childNodes.splice(i, 0, c);
    c.parentNode = this;
    return c;
  }
  removeChild(c) { this.childNodes.splice(this.childNodes.indexOf(c), 1); c.parentNode = null; return c; }
  replaceChild(c, old) { this.insertBefore(c, old); return this.removeChild(old); }
  replaceWith(c) { this.parentNode.replaceChild(c, this); }
  set textContent(t) { for (const c of [...this.childNodes]) this.removeChild(c); if (t) this.appendChild(new Node_(undefined, t)); }
  get localName() { return this.tag; }
  get tagName() { return this.tag?.toUpperCase(); }
  get firstChild() { return this.childNodes[0] ?? null; }
  get nextSibling() { const s = this.parentNode?.childNodes; return s ? s[s.indexOf(this) + 1] ?? null : null; }
  cloneNode(deep) {
    const c = new Node_(this.tag, this.data);
    c.attrs = { ...this.attrs };
    if (deep) for (const k of this.childNodes) c.appendChild(k.cloneNode(true));
    return c;
  }
  setAttribute(name, value) { this.attrs[name] = value; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(kind, f) { (this.listeners[kind] ??= []).push(f); }
  fire(kind) {
    const e = { type: kind, target: this, preventDefault() {} };
    for (let n = this; n; n = n.parentNode) for (const f of n.listeners[kind] ?? []) f(e);
  }
}
globalThis.document = {
  createElement: (tag) => new Node_(tag),
  createElementNS: (_, tag) => new Node_(tag),
  createTextNode: (text) => new Node_(undefined, text),
};
const winListeners = {};
globalThis.window = {
  location: { href: "http://localhost/", origin: "http://localhost" },
  history: { pushState() {}, replaceState() {} },
  addEventListener: (kind, f) => { (winListeners[kind] ??= []).push(f); },
  removeEventListener() {},
};
// The back button: the address changes, and the page hears it.
const back = (path) => {
  window.location.href = "http://localhost" + path;
  for (const f of winListeners.popstate ?? []) f({});
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
// The server: each request waits until the test answers it.
const asked = [];
const fetch = (url, init) => {
  const r = { what: `${init.method} ${url}`, body: init.body };
  init.signal?.addEventListener("abort", () => { r.stopped = true; });
  asked.push(r);
  return new Promise((resolve) => {
    r.answer = (status, text) => resolve({
      status,
      ok: status >= 200 && status < 300,
      headers: { get: (n) => (n.toLowerCase() === "content-type" ? "application/json" : null) },
      arrayBuffer: async () => new TextEncoder().encode(text).buffer,
      text: async () => text,
    });
  });
};
const text = (n) => n.tag === undefined ? n.data : n.childNodes.map(text).join(" ").replace(/\s+/g, " ").trim();
const byId = (n, id) => n.attrs?.id === id ? n : n.childNodes.map((c) => byId(c, id)).find((x) => x);
const find = (n, tag) => n.tag === tag ? n : n.childNodes.map((c) => find(c, tag)).find((x) => x);
// One event at a time, as a browser runs them: what it asks is sent once
// it is over.
const type = async (id, s) => { const i = byId(root, id); i.value = s; i.fire("input"); await wait(1); };
const click = async (id) => { find(byId(root, id).parentNode, "button").fire("click"); await wait(1); };
const root = new Node_("main");
await start(readFileSync(new URL("./app.wasm", import.meta.url)), root, { fetch });
const out = [];
const say = (what) => out.push(`${what}: ${text(root)}`);
await wait(5);
say("start");
// A search as one types: the older request's answer comes after the
// newer one's, and is not shown.
await type("q", "a");
await type("q", "ab");
say("typed");
asked[1].answer(200, '"AB"');
await wait(10);
asked[0].answer(200, '"A"');
await wait(10);
say("answered out of order");
// A save, while what is saved is still typed in: the answer is made from
// the part as it is when it comes.
back("/customers/7");
await wait(5);
await type("name", "Bo");
await click("name");
await type("name", "Bob");
say("saving");
asked[2].answer(200, '{"id": 7, "name": "Bo"}');
await wait(10);
say("saved");
// The page left before the answer comes: it goes nowhere.
await click("name");
back("/");
await wait(5);
asked[3].answer(200, '{"id": 7, "name": "Bob"}');
await wait(10);
say("left");
back("/customers/7");
await wait(5);
say("back");
// A GET still waited for goes on while its part is there, whatever else
// happens, and is stopped once the page is left. (The save above was not.)
await click("look");
await type("name", "B");
out.push(`stopped while there: ${asked.at(-1).stopped ?? false}`);
back("/");
await wait(5);
out.push(`stopped: ${asked.filter((r) => r.stopped).map((r) => r.what).join(", ")}`);
asked.at(-1).answer(200, '"late"');
await wait(10);
say("left again");
out.push(asked.map((r) => r.what).join(", "));
console.log(out.join("\n"));
"#;

fn built(name: &str, src: &str) -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!("ayu-fetch-{name}-{}", std::process::id()));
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
    assert!(
        err.contains("updates: the page is updated by its parts' own code"),
        "{err}"
    );
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return None;
    }
    std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
    Some(out)
}

fn drive(out: &std::path::Path) -> String {
    let run = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    assert!(
        run.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&run.stderr)
    );
    stdout
}

#[test]
fn answers_come_back_to_the_part_that_asked() {
    let Some(out) = built("app", APP) else {
        return;
    };
    let said = drive(&out);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(
        lines,
        [
            "start: - searching",
            "typed: ... searching",
            // React's `useEffect` that fetches as one types: unless the
            // effect ignores what comes after it is cleaned up, "A" lands
            // last. Here the newer GET from the same place cancels the older.
            "answered out of order: AB searching",
            "saving: AB save look",
            // A closure that saw the state when it was made (React's stale
            // closure) would put back "Bo": the answer is made from the
            // part as it is when it comes, so "Bob", typed meanwhile, stays.
            "saved: AB save saved Bo look",
            // React's "update on an unmounted component": the answer for a
            // page left goes nowhere.
            "left: AB searching",
            "back: AB save look",
            "stopped while there: false",
            // A request that goes on after its page was left (a `fetch` in
            // `useEffect` with no `AbortController`): the GETs are stopped,
            // the one a newer one stood in for and the one of the page left,
            // and the `POST`s are not.
            "stopped: GET /search?q=a, GET /look",
            "left again: AB searching",
            "GET /search?q=a, GET /search?q=ab, POST /rename, POST /rename, GET /look",
        ],
        "{said}"
    );
}

/// The same in a trial: what is still asked is what the browser waits for.
#[test]
fn a_page_left_asks_for_nothing_in_a_trial() {
    let dir = std::env::temp_dir().join(format!("ayu-fetch-left-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    let test = r#"
test "a page left asks for nothing" with Dom {
  let t = browser.trial(App { place: OnSearch, search: Search.new() }, view, opened, "/customers/7").click("look").click("save")
  assert_eq(t.asked().map(fn(a: String) -> String { a.split(" {").get(0).unwrap_or("") }), ["GET /look", "POST /rename"])
  assert_eq(t.visit("/").asked().map(fn(a: String) -> String { a.split(" {").get(0).unwrap_or("") }), ["POST /rename"])
}
"#;
    std::fs::write(&app, format!("{APP}{test}")).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page that asks its server while it is drawn (React's `useEffect` with
/// the wrong dependencies, fetching on every render) does not compile: `view`
/// is pure, and asking needs `Dom`.
#[test]
fn a_page_does_not_ask_its_server_while_it_is_drawn() {
    let src = APP.replace(
        "    ${a.search.view()}\n",
        "    ${a.search.view()}\n    <p>${a.search.typed(\"x\").text}</p>\n",
    );
    let dir = std::env::temp_dir().join(format!("ayu-fetch-draw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, &src).unwrap();
    let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
    assert!(!ok, "{err}");
    assert!(err.contains("'typed' needs the capability Dom"), "{err}");
}

/// The same where the operation of another part asks: `after`, `debounce`,
/// `run` and `fetch` give what they were given to the part the event is in.
#[test]
fn what_is_asked_for_another_part_does_not_compile() {
    let src = |ask: &str| {
        format!(
            r#"import "std/browser"
import "std/html"

struct Part derives With {{ n: Int }}

impl Part {{
  fn got(self) -> Part = self.with(n: 1)
  fn view(self) -> html.Html[Part] = <p>${{self.n}}</p>
}}

fn later[S](op: fn(S) -> S with Dom) with Dom {{ browser.after(3, op) }}

HIDDEN
struct Page derives With {{ part: Part, on: Bool }}

impl Page {{
  fn on_now(self) -> Page = self.with(on: true)
  fn go(self) -> Page with Dom {{
    {ask}
    self.with(on: true)
  }}
  fn view(self) -> html.Html[Page] = <main><button onclick=${{self.go()}}>go</button>${{self.part.view()}}</main>
}}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ part: Part {{ n: 0 }}, on: false }}, Page.view, fn(a: Page, _u) {{ a }})
"#
        )
    };
    const HIDDEN: &str = "struct Held[S] { op: fn(S) -> S with Dom }

fn hidden[S](h: Held[S]) with Dom { browser.after(3, h.op) }

";
    let dir = std::env::temp_dir().join(format!("ayu-asked-other-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    for (name, op, ok) in [
        ("after", "Part.got", false),
        ("debounce", "Part.got", false),
        ("after", "Page.on_now", true),
        ("debounce", "Page.on_now", true),
        ("later", "Part.got", false),
        ("later", "Page.on_now", true),
        // The operation is not seen where this is called.
        ("hidden", "Part.got", false),
    ] {
        let ask = match name {
            "later" => format!("later({op})"),
            "hidden" => "hidden(Held { op: Part.got })".to_string(),
            _ => format!("browser.{name}(3, {op})"),
        };
        let hidden = if name == "hidden" { HIDDEN } else { "" };
        std::fs::write(&app, src(&ask).replace("HIDDEN\n", hidden)).unwrap();
        let (passes, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        assert_eq!(passes, ok, "{name}: {err}");
        assert!(
            ok || err.contains("comes back later to the Part it gives: here, where a Page is given, it has no way back")
                || name == "hidden" && err.contains("comes back later to the S it gives"),
            "{name}: {err}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a part asks comes back to the part, through the field it is put in:
/// a call whose answer has no way back does not compile.
#[test]
fn an_answer_with_no_way_back_does_not_compile() {
    let src = APP.replace(
        "  None => a.with(place: OnSearch)\n",
        "  None => {\n    let _s = a.search.typed(\"x\")\n    a.with(place: OnSearch)\n  }\n",
    );
    let dir = std::env::temp_dir().join(format!("ayu-fetch-way-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, &src).unwrap();
    let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
    assert!(!ok, "{err}");
    assert!(
        err.contains("'typed' comes back later to the Search it gives: here, where a App is given, it has no way back"),
        "{err}"
    );
    // Put in its field, it comes back there.
    let src = APP.replace(
        "  None => a.with(place: OnSearch)\n",
        "  None => a.with(place: OnSearch, search: a.search.typed(\"x\"))\n",
    );
    std::fs::write(&app, &src).unwrap();
    let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
    assert!(ok, "{err}");
}

/// An operation of a row, called for the rows by what holds them, asks for the
/// row, and there is no way back to one of many. It compiled once, and the
/// answer was given to the page's whole value as if that were the row: it
/// read and wrote memory of another type.
#[test]
fn what_a_function_asks_for_each_row_does_not_compile() {
    let src = |rows: &str, more: &str| {
        format!(
            r#"import "std/browser"
import "std/html"

struct Row derives With {{ id: Int, name: String }}

impl Row {{
  fn save(self) -> Row with Dom {{
    browser.after(3, Row.saved)
    self
  }}
  fn saved(self) -> Row = self.with(name: "saved")
  // For one value, over and over, it does come back.
  fn thrice(self) -> Row with Dom = [1, 2, 3].fold(self, fn(r: Row, _n: Int) -> Row with Dom {{ r.save() }})
}}

{more}
struct Table derives With {{ count: Int, title: String, rows: Array[Row] }}

impl Table {{
  fn save(self) -> Table with Dom = {rows}
  fn named(self) -> Table with Dom {{
    browser.focus("title")
    self.with(rows: self.rows.map(fn(r: Row) -> Row {{ r.with(name: "x") }}))
  }}
  fn view(self) -> html.Html[Table] = <main><button onclick=${{self.save()}}>save</button><button onclick=${{self.named()}}>name</button></main>
}}

pub fn main() -> browser.App[Table] with Dom = browser.page_app(Table {{ count: 5, title: "", rows: [] }}, Table.view, fn(t: Table, _u) {{ t }})
"#
        )
    };
    let each =
        "fn each[T](xs: Array[T], f: fn(T) -> T with Dom) -> Array[T] with Dom = xs.map(f)\n";
    let made = "fn made[T](n: Int, f: fn(Int) -> T with Dom) -> Array[T] with Dom = [n].map(f)\n";
    let dir = std::env::temp_dir().join(format!("ayu-asked-rows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    for (rows, more, refused) in [
        ("self", "", None),
        (
            "self.with(rows: self.rows.map(fn(r: Row) -> Row with Dom { r.save() }))",
            "",
            Some("map"),
        ),
        ("self.with(rows: self.rows.map(Row.save))", "", Some("map")),
        (
            "self.with(rows: [0].map(fn(i: Int) -> Row with Dom { self.rows.at(i).save() }))",
            "",
            Some("map"),
        ),
        (
            "self.with(rows: each(self.rows, Row.save))",
            each,
            Some("each"),
        ),
        (
            "self.with(rows: made(0, fn(i: Int) -> Row with Dom { self.rows.at(i).save() }))",
            made,
            Some("made"),
        ),
    ] {
        std::fs::write(&app, src(rows, more)).unwrap();
        let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        match refused {
            None => assert!(ok, "{err}"),
            Some(name) => assert!(
                !ok && err.contains(&if name == "each" {
                    "'each' comes back later to the Row it gives".to_string()
                } else {
                    format!("'{name}' is given a function that gives a Row")
                }) && err.contains("it has no way back"),
                "{rows}: {err}"
            ),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What is not a struct asks too: an operation of an `enum` or an `Int`, and
/// one that gives a part and what it was given. Its answer was given to the
/// page's whole value as if that were the `enum` or the pair, and the page
/// stopped at `out of bounds memory access`, or read another type's fields.
#[test]
fn an_answer_for_a_value_of_another_type_does_not_compile() {
    let src = |go: &str| {
        format!(
            r#"import "std/browser"
import "std/html"

enum Step {{ First(Int), Second }}

fn next(s: Step) -> Step with Dom {{
  browser.after(3, fn(_: Step) -> Step {{ Second }})
  s
}}

fn count(n: Int) -> Int with Dom {{
  browser.after(3, fn(n: Int) -> Int {{ n + 1 }})
  n
}}

fn heard(t: browser.Trial[Page]) -> browser.Trial[Page] with Dom = t.click("go")

fn wide() -> Int with Dom {{
  browser.focus("title")
  3
}}

struct Part derives With {{ n: Int }}
struct Given derives With {{ k: Int }}

fn both(p: Part, g: Given) -> (Part, Given) with Dom {{
  browser.after(3, fn(now: (Part, Given)) -> (Part, Given) {{ (now.0, now.1.with(k: 9)) }})
  (p, g)
}}

struct Page derives With {{ title: String, n: Int, step: Step, part: Part, given: Given }}

impl Page {{
  fn go(self) -> Page with Dom {{
    {go}
  }}
  fn view(self) -> html.Html[Page] = <main><button onclick=${{self.go()}}>go</button></main>
}}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ title: "", n: 0, step: First(1), part: Part {{ n: 0 }}, given: Given {{ k: 0 }} }}, Page.view, fn(p: Page, _u) {{ p }})
"#
        )
    };
    let dir = std::env::temp_dir().join(format!("ayu-asked-values-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    for (go, refused) in [
        // Put in its field, it comes back there; what asks nothing may be
        // called anywhere.
        ("self.with(step: next(self.step), n: count(self.n))", ""),
        ("let w = wide()\n    self.with(n: w)", ""),
        (
            "let _t = heard(browser.trial(self, Page.view, fn(p: Page, _u) { p }, \"/\"))\n    self",
            "",
        ),
        (
            "let s = next(self.step)\n    self.with(step: s)",
            "'next' comes back later to the Step it gives: here, where a Page is given, it has no way back",
        ),
        (
            "let n = count(self.n)\n    self.with(n: n)",
            "'count' comes back later to the Int it gives: here, where a Page is given, it has no way back",
        ),
        (
            "let (p, g) = both(self.part, self.given)\n    self.with(part: p, given: g)",
            "'both' comes back later to the (Part, Given) it gives: here, where a Page is given, it has no way back",
        ),
        (
            "browser.after(3, fn(n: Int) -> Int { n })\n    self",
            "'browser.after' comes back later to the Int it gives: here, where a Page is given, it has no way back",
        ),
    ] {
        std::fs::write(&app, src(go)).unwrap();
        let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        assert_eq!(ok, refused.is_empty(), "{go}: {err}");
        assert!(err.contains(refused), "{go}: {err}");
    }
    // Its type would not tell who calls it that it asks.
    std::fs::write(
        &app,
        src("self").replace(
            "fn wide() -> Int with Dom {",
            "fn wide() -> Int with Dom {\n  browser.after(3, fn(n: Int) -> Int { n })",
        ),
    )
    .unwrap();
    let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
    assert!(
        !ok && err.contains("this function is given no Int to come back to"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
