// `browser.trial`: an app used in a test, without a browser (SPEC §10.4,
// "Testing an app").
mod common;
use common::*;

const APP: &str = r#"import "std/browser"
import "std/html"
import "std/http"
import "std/json"
import "std/url"

fn search() -> http.Endpoint[http.Query[Asked], Array[String]] = http.get("/search")

struct Asked derives Json { q: String }

struct App derives With { q: String, found: Array[String], at: String, only: Bool, ticks: Int }

impl App {
  fn new() -> App = App { q: "", found: [], at: "", only: false, ticks: 0 }

  fn typed(self, q: String) -> App with Dom {
    browser.debounce(300, App.load)
    self.with(q: q)
  }

  fn load(self) -> App with Dom {
    browser.fetch(search(), http.Query(Asked { q: self.q }), App.came)
    self
  }

  fn came(self, r: Result[Array[String], http.Error]) -> App = match r {
    Ok(xs) => self.with(found: xs)
    Err(e) => self.with(found: [e.message])
  }

  fn open(self) -> App with Dom {
    browser.go("/found")
    browser.focus("title")
    self
  }

  fn opened(self, u: url.Url) -> App = self.with(at: u.path())

  fn tick(self) -> App = self.with(ticks: self.ticks + 1)

  fn view(self) -> html.Html[App] =
    <main>
      <label>Search <input value=${self.q} oninput=${fn(q) { self.typed(q) }}/></label>
      <label><input type="checkbox" ayu:oncheck=${fn(on) { self.with(only: on) }}/> Only mine</label>
      <button onclick=${self.open()}>Open</button>
      <p>${self.at} ${self.found.join(", ")} ${self.ticks}</p>
      $if self.only { ${browser.every(1000, App.tick)} }
    </main>
}

fn page() -> browser.Trial[App] with Dom = browser.trial(App.new(), App.view, App.opened, "/")

pub fn main() -> browser.App[App] with Dom = browser.page_app(App.new(), App.view, App.opened)
"#;

const TESTS: &str = r#"
test "a search asks once the typing stops" with Dom {
  let t = page().fill("Search", "mi").wait(200).fill("Search", "milk").wait(299)
  assert_eq(t.asked(), [])
  let t = t.wait(1)
  assert_eq(t.asked(), ["GET /search?q=milk"])
  assert_eq(t.answer(search(), Ok(["Milk"])).value().found, ["Milk"])
  assert_eq(t.answer(search(), Err(http.error(500, "down"))).value().found, ["down"])
}

test "what the browser is asked to do" with Dom {
  let t = page().click("Open")
  assert_eq(t.did(), ["go /found", "focus title"])
  assert_eq(t.value().at, "/found")
  assert_eq(page().visit("/other").value().at, "/other")
}

test "a clock runs while the page has it" with Dom {
  let t = page()
  assert_eq(t.wait(5000).value().ticks, 0)
  let on = t.check("Only mine", true).wait(3500)
  assert_eq(on.value().ticks, 3)
  assert_eq(on.check("Only mine", false).wait(5000).value().ticks, 3)
}

test "an operation no button is for" with Dom {
  let t = page().act(App.tick).act(fn(a) with Dom { a.open() })
  assert_eq(t.value().ticks, 1)
  assert_eq(t.did(), ["go /found", "focus title"])
}

test "FAILS no such button" with Dom { let _ = page().click("Close") }

test "FAILS nothing was asked" with Dom { let _ = page().answer(search(), Ok([])) }
"#;

/// A trial does what a person would, and what it cannot do fails the test and
/// says what the page has.
#[test]
fn an_app_is_used_without_a_browser() {
    let dir = std::env::temp_dir().join(format!("ayu-trial-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, format!("{APP}{TESTS}")).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    let out = format!("{out}{err}");
    assert!(!ok, "{out}");
    assert!(out.contains("4 passed, 2 failed"), "{out}");
    assert!(out.contains("Close") && out.contains("Open"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page of many rows, each with a button that gives the list without the
/// row: a list for each button, made as the page is drawn, would be 10,000
/// lists of 10,000.
#[test]
fn drawing_a_page_works_out_no_event() {
    let src = r#"import "std/browser"
import "std/html"

struct App derives With { rows: Array[Int] }

impl App {
  fn without(self, id: Int) -> App = self.with(rows: self.rows.filter(fn(x) { x != id }))

  fn view(self) -> html.Html[App] =
    <ul>
      $for x in self.rows key x {
        <li>${x}<button onclick=${self.without(x)}>x</button></li>
      }
    </ul>
}

pub fn main() -> browser.App[App] with Dom = browser.page_app(App { rows: [] }, App.view, fn(a, _) { a })

pub fn drawn(n: Int) -> Int = match (App { rows: Array.filled(n, 0).enumerate().map(fn(p) { p.0 }) }).view() {
  html.Element(_, _, rows) => rows.len()
  html.Text(_) => 0
}
"#;
    let wasm = wasm(src);
    let (rows, small) = run_and_measure(&wasm, "drawn", 500);
    assert_eq!(rows, 500);
    let (_, large) = run_and_measure(&wasm, "drawn", 5_000);
    assert!(large < small * 20, "{small} then {large}");
}
