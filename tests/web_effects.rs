// What a part has the page do besides changing (SPEC §10.4): `browser.go`,
// `focus`, `to_js` and the like, `after` and `debounce`. Each test is named
// after a failure that other frameworks are known for.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"
import "std/url"

struct Search derives With { text: String, asked: String, said: String }

impl Search {
  fn new() -> Search = Search { text: "", asked: "", said: "-" }

  fn typed(self, text: String) -> Search with Dom {
    browser.debounce(30, Search.load)
    self.with(text: text)
  }

  // Another operation of the same part waits on its own.
  fn draft(self) -> Search with Dom {
    browser.debounce(30, Search.keep)
    self
  }

  fn load(self) -> Search = self.with(asked: self.asked + "[${self.text}]")
  fn keep(self) -> Search = self.with(said: "kept ${self.text}")

  fn toast(self) -> Search with Dom {
    browser.after(20, Search.quiet)
    self.with(said: "saved")
  }

  fn quiet(self) -> Search = self.with(said: "-")

  fn view(self, id: String) -> html.Html[Search] =
    <section>
      <input id=${"text-${id}"} value=${self.text} oninput=${fn(s: String) -> Search { self.typed(s) }}/>
      <button id=${"draft-${id}"} onclick=${self.draft()}>draft</button>
      <button id=${"toast-${id}"} onclick=${self.toast()}>toast</button>
      <p>${id}: ${self.text} ${self.asked} ${self.said}</p>
    </section>
}

struct App derives With { a: Search, b: Option[Search], at: String }

impl App {
  fn leave(self) -> App with Dom {
    browser.go("/gone")
    self
  }

  fn tell(self) -> App with Dom {
    browser.to_js("first")
    browser.replace("/same")
    browser.to_js("second")
    self
  }
}

fn second(p: App) -> html.Html[App] = match p.b {
  Some(b) => b.view("b")
  None => <p>gone</p>
}

fn view(p: App) -> html.Html[App] =
  <main>
    ${p.a.view("a")}
    ${second(p)}
    <p>${p.at}</p>
    <button id="leave" onclick=${p.leave()}>leave</button>
    <button id="tell" onclick=${p.tell()}>tell</button>
  </main>

fn opened(p: App, u: url.Url) -> App =
  (if u.path() == "/gone" { p.with(b: None) } else { p }).with(at: u.path())

pub fn main() -> browser.App[App] with Dom =
  browser.page_app(App { a: Search.new(), b: Some(Search.new()), at: "" }, view, opened)
"#;

fn driven(name: &str, src: &str, vdom: bool, script: &str) -> Option<String> {
    let dir = std::env::temp_dir().join(format!("ayu-effects-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let out = dir.join("web");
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
    let file = out.join("drive.mjs");
    let page = include_str!("common/page.mjs");
    std::fs::write(&file, format!("{page}\n{script}")).unwrap();
    let Ok(run) = std::process::Command::new("node").arg(&file).output() else {
        eprintln!("node is not installed: not running the web app");
        return None;
    };
    let said = String::from_utf8_lossy(&run.stdout).to_string();
    assert!(
        run.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&run.stderr)
    );
    Some(said)
}

/// `script`'s lines, the same from the page its parts' own code changes and
/// from the one drawn by `view`.
fn says(name: &str, script: &str, lines: &[&str]) {
    says_of(name, APP, script, lines);
}

fn says_of(name: &str, src: &str, script: &str, lines: &[&str]) {
    for vdom in [false, true] {
        let Some(said) = driven(&format!("{name}-{vdom}"), src, vdom, script) else {
            return;
        };
        assert_eq!(said.lines().collect::<Vec<_>>(), lines, "vdom: {vdom}");
    }
}

/// A stale closure (React's `setTimeout` in a handler): the operation is
/// given the value there is when it runs. And two parts, or two operations of
/// one, do not stop each other's wait (one timer shared by them all, as with
/// one `debounce` made for a component).
#[test]
fn a_debounced_operation_runs_once_with_the_latest_value() {
    says(
        "debounce",
        r#"
type("text-a", "x");
await wait(5);
type("text-b", "y");
click("draft-a");
type("text-a", "xz");
say("typed");
await wait(80);
say("later");
"#,
        &[
            "typed: a: xz - | b: y - | /",
            "later: a: xz [xz] kept xz | b: y [y] - | /",
        ],
    );
}

/// An update on an unmounted component: a timer of a part that has gone
/// changes nothing, and what else waits goes on.
#[test]
fn a_timer_of_a_part_that_has_gone_does_nothing() {
    says(
        "gone",
        r#"
click("toast-a");
click("toast-b");
say("toasts");
back("/gone");
await wait(60);
say("later");
console.log(failures.length);
"#,
        &[
            "toasts: a: saved | b: saved | /",
            "later: a: - | gone | /gone",
            "0",
        ],
    );
}

/// What an event has the page do is done after the event, in the order it was
/// called, not in the middle of it.
#[test]
fn effects_are_carried_out_after_the_event_in_order() {
    says(
        "order",
        r#"
click("tell");
click("leave");
await wait(5);
console.log(did.join(", "));
say("left");
"#,
        &[
            "\"first\", replace /same, \"second\", push /gone",
            "left: a: - | gone | /gone",
        ],
    );
}

const LISTENS: &str = r#"
import "std/browser"
import "std/html"
import "std/http"

fn news() -> http.Events[(), Int] = http.events("/news")

struct Clock derives With { on: Bool, fast: Bool, ticks: Int, keys: String, size: String, news: String }

impl Clock {
  fn new() -> Clock = Clock { on: true, fast: false, ticks: 0, keys: "", size: "", news: "" }
  fn tick(self) -> Clock = self.with(ticks: self.ticks + 1)
  fn up(self) -> Clock = self.with(keys: self.keys + "u")
  fn stop(self) -> Clock = self.with(on: false)
  fn sized(self, w: Int, h: Int) -> Clock = self.with(size: "${w}x${h}")
  fn told(self, n: Int) -> Clock = self.with(news: self.news + "${n}")

  fn view(self, id: String) -> html.Html[Clock] =
    <section>
      <p>${id}: ${if self.ticks > 1 { "ticks" } else { "-" }} ${self.keys} ${self.size} ${self.news}</p>
      ${if self.on { Some(browser.every(if self.fast { 5 } else { 100000 }, Clock.tick)) } else { None }}
      ${browser.page_key("ArrowUp", Clock.up)}
      ${if self.on { Some(browser.page_key("Escape", Clock.stop)) } else { None }}
      ${browser.window_size(Clock.sized)}
      ${browser.events(news(), (), Clock.told)}
      <button id=${"fast-${id}"} onclick=${self.with(fast: true)}>fast</button>
    </section>
}

struct App derives With { a: Clock, b: Clock, both: Bool }

fn second(p: App) -> html.Html[App] = if p.both { p.b.view("b") } else { <p>gone</p> }

fn view(p: App) -> html.Html[App] =
  <main>
    ${p.a.view("a")}
    ${second(p)}
    <button id="close" onclick=${p.with(both: false)}>close</button>
  </main>

pub fn main() -> browser.App[App] with Dom =
  browser.page_app(App { a: Clock.new(), b: Clock.new(), both: true }, view, fn(p, _) { p })
"#;

/// A listener left behind by a component that has gone, or by a state that no
/// longer asks for it (`addEventListener` and `setInterval` without their
/// clean-up in an effect), and one that keeps the first value it saw.
#[test]
fn what_a_page_listens_to_stops_with_it() {
    says_of(
        "listens",
        LISTENS,
        r#"
say("start");
const input = byId(root, "fast-a");
press("ArrowUp");
press("x");
resize(400, 300);
sources[1].onmessage({ data: "7" });
sources[1].onmessage({ data: "not a number" });
press("ArrowUp");
say("heard");
click("fast-a");
await wait(60);
say("faster");
// What is beside a listener stays the same element (its focus with it).
console.log(input === byId(root, "fast-a"));
click("close");
console.log(sources.map((s) => `${s.url} ${s.open}`).join(", "), heard.keydown.length, heard.resize.length);
press("Escape");
await wait(20);
const now = text(root);
await wait(60);
console.log(now === text(root), heard.keydown.length);
press("ArrowUp");
say("stopped");
console.log(failures.length);
"#,
        &[
            "start: a: - 800x600  | b: - 800x600 ",
            "heard: a: - uu 400x300  | b: - uu 400x300 7",
            "faster: a: ticks uu 400x300  | b: - uu 400x300 7",
            "true",
            "/news true, /news false 2 1",
            "true 1",
            "stopped: a: ticks uuu 400x300  | gone",
            "0",
        ],
    );
}

/// An operation of a part placed where another type is given has no value to
/// be given: it does not compile, and says where it goes.
#[test]
fn a_listener_is_placed_in_its_own_parts_page() {
    let src = LISTENS.replace(
        "<button id=\"close\"",
        "${browser.every(5, Clock.tick)}\n    <button id=\"close\"",
    );
    let dir = std::env::temp_dir().join(format!("ayu-effects-wrong-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
    assert!(
        !ok && err.contains("place it in the page of a Clock"),
        "{err}"
    );
}
