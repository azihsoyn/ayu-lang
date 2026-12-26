//! A part in a list's row (SPEC §10.4, "Parts with a value of their own"):
//! `$for r in self.shown() key r.id { ${r.view()} }`. What its events give,
//! and the answers to what it asked, are put back in the row with the same
//! key, in the list that holds it. Each test is named after a failure that
//! lists of other frameworks are known for.
mod common;
use common::*;

const APP: &str = r#"import "std/browser"
import "std/html"
import "std/http"
import "std/json"

struct Named derives Json { id: Int, name: String }
struct At derives Json { id: Int }

pub fn save_name() -> http.Endpoint[http.Body[Named], String] = http.post("/name")
pub fn look() -> http.Endpoint[http.Query[At], String] = http.get("/look")

struct Row derives With, Eq { id: Int, name: String, saving: Bool, said: String }

impl Row {
  fn new(id: Int, name: String) -> Row = Row { id: id, name: name, saving: false, said: "" }
  fn save(self) -> Row with Dom {
    browser.fetch(save_name(), http.Body(Named { id: self.id, name: self.name }), Row.saved)
    self.with(saving: true)
  }
  fn saved(self, r: Result[String, http.Error]) -> Row = self.with(saving: false, said: match r {
    Ok(s) => s
    Err(e) => e.message
  })
  fn look(self) -> Row with Dom {
    browser.fetch(look(), http.Query(At { id: self.id }), Row.saved)
    self
  }
  fn soon(self) -> Row with Dom {
    browser.debounce(300, Row.rung)
    self
  }
  fn rung(self) -> Row = self.with(said: "rung")
  fn view(self) -> html.Html[Row] =
    <li>
      <input aria-label="name ${self.id}" value=${self.name} oninput=${fn(s: String) -> Row { self.with(name: s) }}/>
      <button disabled=${self.saving} onclick=${self.save()}>save ${self.id}</button>
      <button onclick=${self.look()}>look ${self.id}</button>
      <button onclick=${self.soon()}>soon ${self.id}</button>
      <i>${self.said}</i>
    </li>
}

struct Table derives With { title: String, only: String, most: Int, rows: Array[Row] }

impl Table {
  fn new() -> Table = Table { title: "t", only: "", most: 9, rows: [Row.new(1, "c"), Row.new(2, "b"), Row.new(3, "a")] }
  fn remove(self, id: Int) -> Table = self.with(rows: self.rows.filter(fn(r: Row) -> Bool { r.id != id }))
  fn turned(self) -> Table = self.with(rows: self.rows.reverse())
  fn renewed(self) -> Table = self.with(rows: [Row.new(3, "new"), Row.new(1, "new")])
  fn said(self) -> String = self.rows.map(fn(r: Row) -> String { "${r.id}${r.name}${if r.saving { "*" } else { "" }}:${r.said}" }).join(" ")
  fn view(self) -> html.Html[Table] {
    let hits = self.rows.filter(fn(r: Row) -> Bool { r.name.contains(self.only) })
    let shown = hits.sort_by(fn(a: Row, b: Row) -> Int { a.name.compare(b.name) }).take(self.most)
    <main>
      <h1>${self.title} ${hits.len()}</h1>
      <input aria-label="only" value=${self.only} oninput=${fn(s: String) -> Table { self.with(only: s) }}/>
      <button onclick=${self.turned()}>turn</button>
      <button onclick=${self.renewed()}>renew</button>
      <ul>$for r in shown key r.id { ${r.view()} }</ul>
      <ol>$for r in self.rows key r.id { <li><button onclick=${self.remove(r.id)}>remove ${r.id}</button></li> }</ol>
    </main>
  }
}

pub fn main() -> browser.App[Table] with Dom = browser.page_app(Table.new(), Table.view, fn(t: Table, _u) { t })
"#;

const TESTS: &str = r#"
fn page() -> browser.Trial[Table] with Dom = browser.trial(Table.new(), Table.view, fn(t: Table, _u) { t }, "/")

test "an event changes its row alone, though the list is shown in another order" with Dom {
  assert_eq(page().fill("name 3", "z").value().said(), "1c: 2b: 3z:")
}

test "an answer comes to its row, though the rows moved meanwhile" with Dom {
  let t = page().click("save 2").click("turn")
  assert_eq(t.value().said(), "3a: 2b*: 1c:")
  let t = t.fill("name 2", "typed").answer(save_name(), Ok("kept"))
  assert_eq(t.value().said(), "3a: 2typed:kept 1c:")
}

test "an answer for a row that is gone goes nowhere" with Dom {
  let t = page().click("save 2").click("remove 2").answer(save_name(), Ok("kept"))
  assert_eq(t.value().said(), "1c: 3a:")
}

test "an answer comes to the row that took its place under the same key" with Dom {
  let t = page().click("save 3").click("renew").answer(save_name(), Ok("kept"))
  assert_eq(t.value().said(), "3new:kept 1new:")
}

test "rows do not cancel each other's requests, and a row does its own" with Dom {
  let t = page().click("look 1").click("look 2").click("look 1")
  assert_eq(t.asked(), ["GET /look?id=2", "GET /look?id=1"])
}

test "a debounce waits for its own row" with Dom {
  let t = page().click("soon 1").wait(200).click("soon 2").wait(100)
  assert_eq(t.value().said(), "1c:rung 2b: 3a:")
  assert_eq(t.wait(200).value().said(), "1c:rung 2b:rung 3a:")
}

test "a row that is not shown still gets its answer" with Dom {
  let t = page().click("save 1").fill("only", "a").answer(save_name(), Ok("kept"))
  assert_eq(t.value().said(), "1c:kept 2b: 3a:")
}
"#;

fn dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-rows-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_row_keeps_what_is_its_own() {
    let dir = dir("trial");
    let app = dir.join("app.ayu");
    std::fs::write(&app, format!("{APP}{TESTS}")).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("7 passed"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page's own code finds the row an element is in, changes it and shows
/// it: as `ayu build --target web` writes it, and drawn by `view` (`--vdom`).
#[test]
fn the_page_does_what_the_trial_does() {
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
console.error = (m) => out.push(m);
const out = [];
const asked = [];
const fetch = (url, init) => new Promise((resolve) => asked.push({
  what: `${init.method} ${url} ${init.body ?? ""}`.trim(),
  answer: (text) => resolve({
    status: 200, ok: true,
    headers: { get: (n) => (n.toLowerCase() === "content-type" ? "application/json" : null) },
    arrayBuffer: async () => new TextEncoder().encode(text).buffer,
    text: async () => text,
  }),
}));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const app = await start(readFileSync(new URL("./app.wasm", import.meta.url)), null, { fetch });
// The rows, as they read.
const rows = () => [...app.html().split("<ol>")[0].matchAll(/<li[^>]*>.*?<\/li>/gs)].map((m) =>
  m[0].match(/value="([^"]*)"/)[1] + (/disabled/.test(m[0]) ? "*" : "") + ":" + m[0].match(/<i>(.*?)<\/i>/)[1]).join(" ");
// The events of the page in order: only, turn, renew, then name, save, look
// and soon of each row, then what removes each.
const NAME = 0, SAVE = 1, row = (i, what) => 3 + 4 * i + what;
const say = (what) => out.push(`${what}: ${rows()}`);
say("start");
app.dispatch(row(1, SAVE)); await wait(1);
app.dispatch(row(0, NAME), "x");
say("typed, so moved");
app.dispatch(1);
asked[0].answer('"kept"'); await wait(10);
say("answered");
app.dispatch(row(0, SAVE)); await wait(1);
app.dispatch(2);
asked[1].answer('"late"'); await wait(10);
say("renewed");
// Of rows made since the page was started, all in one step.
app.dispatch(row(1, SAVE)); await wait(1);
app.dispatch(row(0, NAME), "old");
say("typed in a new row");
asked[2].answer('"kept"'); await wait(10);
say("answered in a new row");
out.push(asked.map((a) => a.what).join(", "));
console.log(out.join("\n"));
"#;
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = dir("page");
    let app = dir.join("app.ayu");
    // The loop beside something else, so drawn from its value, of a list that
    // a `let` names.
    let beside = APP.replace(
        "<ul>$for r in shown key r.id { ${r.view()} }</ul>",
        "<div><h2>rows</h2> $for r in shown key r.id { ${r.view()} }</div>",
    );
    assert_ne!(beside, APP);
    for (what, src, flags) in [
        ("own code", APP.to_string(), &[][..]),
        ("by view", APP.to_string(), &["--vdom"][..]),
        ("beside", beside.clone(), &[][..]),
        (
            "beside, by the compiler in Ayu",
            beside,
            &["--selfhost"][..],
        ),
        // The part inside an element of the loop's own.
        (
            "wrapped",
            APP.replace("{ ${r.view()} }", "{ <div>${r.view()}</div> }"),
            &[][..],
        ),
    ] {
        std::fs::write(&app, &src).unwrap();
        let out = dir.join("web");
        let mut args = vec!["build", app.to_str().unwrap(), "--target", "web", "-o"];
        args.push(out.to_str().unwrap());
        args.extend(flags);
        // (`--selfhost` keeps the compiler it builds there.)
        let made = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(&args)
            .env("AYU_HOME", std::env::temp_dir().join("ayu-selfhost-home"))
            .env("AYU_NO_CACHE", "1")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&made.stderr);
        assert!(made.status.success(), "{what}: {err}");
        if flags.is_empty() {
            assert!(
                err.contains("updates: the page is updated by its parts' own code"),
                "{what}: {err}"
            );
        }
        std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
        let run = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout).to_string();
        assert!(
            run.status.success(),
            "{what}: {said}{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            said.lines().collect::<Vec<_>>(),
            [
                "start: a: b: c:",
                "typed, so moved: b*: c: x:",
                "answered: b:kept c: x:",
                "renewed: new: new:",
                "typed in a new row: new*: old:",
                "answered in a new row: new:kept old:",
                r#"POST /name {"id":2,"name":"b"}, POST /name {"id":2,"name":"b"}, POST /name {"id":1,"name":"new"}"#,
            ],
            "{what}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Rows made in one step, as copies of one element, are found again by what
/// changes them, though what is in them is the page of a part, or of a part
/// in a part (an address of more than one step in the row).
#[test]
fn rows_made_in_one_step_are_found_again() {
    const PAGE: &str = r#"import "std/browser"
import "std/html"

struct Mark derives With, Eq { on: Bool }
impl Mark {
  fn view(self, name: String) -> html.Html[Mark] = <button class=${if self.on { "on" } else { "off" }} onclick=${self.with(on: !self.on)}>mark ${name}</button>
}

struct Row derives With, Eq { id: Int, n: Int, mark: Mark }
impl Row {
  fn view(self) -> html.Html[Row] = <li><i>n ${self.n}</i><button onclick=${self.with(n: self.n + 1)}>more</button>${self.mark.view("${self.id}")}</li>
}

struct Table derives With { rows: Array[Row] }
impl Table {
  fn fill(self) -> Table = self.with(rows: [1, 2, 3].map(fn(i: Int) -> Row { Row { id: i, n: 0, mark: Mark { on: false } } }))
  fn all(self) -> Table = self.with(rows: self.rows.map(fn(r: Row) -> Row { r.with(n: r.n + 10) }))
  fn view(self) -> html.Html[Table] =
    <main>
      <button onclick=${self.fill()}>fill</button>
      <button onclick=${self.all()}>all</button>
      <ul>$for r in self.rows key r.id { ${r.view()} }</ul>
    </main>
}

pub fn main() -> browser.App[Table] with Dom = browser.page_app(Table { rows: [] }, Table.view, fn(t: Table, _u) { t })
"#;
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const app = await start(readFileSync(new URL("./app.wasm", import.meta.url)), null, {});
const say = () => console.log([...app.html().matchAll(/<i>n (\d+)<\/i>.*?class="(\w+)"/gs)].map((m) => m[1] + m[2]).join(" "));
app.dispatch(0); say();
app.dispatch(2 + 2 * 1); say();
app.dispatch(2 + 2 * 2 + 1); say();
app.dispatch(1); say();
app.dispatch(2 + 1); say();
"#;
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = dir("step");
    let app = dir.join("app.ayu");
    let row = "{ ${r.view()} }";
    for src in [
        PAGE.to_string(),
        PAGE.replace(row, "{ <li><u>${r.view()}</u></li> }")
            .replace("= <li><i>", "= <p><i>")
            .replace("\")}</li>", "\")}</p>"),
    ] {
        std::fs::write(&app, &src).unwrap();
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
        std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
        let run = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout).to_string();
        assert_eq!(
            said.lines().collect::<Vec<_>>(),
            [
                "0off 0off 0off",
                "0off 1off 0off",
                "0off 1off 0on",
                "10off 11off 10on",
                "10on 11off 10on",
            ],
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where the list or the key does not say which row it is, it does not
/// compile (React warns of a missing key when the page runs).
#[test]
fn a_row_with_no_way_back_does_not_compile() {
    let dir = dir("refused");
    let app = dir.join("app.ayu");
    let list = "$for r in shown key r.id { ${r.view()} }";
    for (with, says) in [
        (
            "$for r in shown { ${r.view()} }",
            "write one, as in `$for r in ... key r.id`",
        ),
        (
            "$for r in shown.map(fn(x: Row) -> Row { x }) key r.id { ${r.view()} }",
            "the list of this `$for` does not say where that is put back",
        ),
        (
            "$for r in [Row.new(1, \"a\")] key r.id { ${r.view()} }",
            "the list of this `$for` does not say where that is put back",
        ),
    ] {
        assert!(APP.contains(list));
        std::fs::write(&app, APP.replace(list, with)).unwrap();
        let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        assert!(!ok && err.contains(says), "{with}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two rows of one key (React shows one of them twice or not at all): neither
/// is changed in the other's place.
#[test]
fn of_two_rows_with_one_key_neither_is_changed() {
    let dir = dir("twice");
    let app = dir.join("app.ayu");
    std::fs::write(
        &app,
        format!(
            "{}{}",
            APP,
            r#"
test "neither" with Dom {
  let t = browser.trial(Table.new().with(rows: [Row.new(1, "a"), Row.new(1, "b")]), Table.view, fn(t: Table, _u) { t }, "/")
  assert_eq(t.fill("name 1", "z").value().said(), "1a: 1b:")
}
"#
        ),
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
