// What a page listens to (SPEC §10.4, "Listening"): a timer that repeats, a key
// pressed anywhere on the page or the window's size, placed in the page, so
// started and stopped with it. What starts and stops in a browser is in
// `tests/web_effects.rs`; here, a test and `ayu screens` follow it.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"

struct Watch derives Eq, Show, With {
  running: Bool
  ticks: Int
}

impl Watch {
  fn start(self) -> Watch = self.with(running: true)

  fn stop(self) -> Watch = self.with(running: false)

  fn tick(self) -> Watch = self.with(ticks: self.ticks + 1)
}

// While it runs, a tick every 10 ms, and Escape stops it; stopped, Enter
// starts it.
fn view(w: Watch) -> html.Html[Watch] =
  <div>
    <p>${if w.running { "running" } else { "stopped" }}</p>
    $if w.running {
      ${browser.every(10, Watch.tick)}
      ${browser.page_key("Escape", Watch.stop)}
    } else {
      ${browser.page_key("Enter", Watch.start)}
    }
  </div>

pub fn main() -> browser.App[Watch] with Dom = browser.page_app(Watch { running: false, ticks: 0 }, view, fn(w, _) { w })

test "what it listens to follows the page" with Dom {
  let page = browser.trial(Watch { running: false, ticks: 0 }, view, fn(w, _) { w }, "/").wait(100)
  assert_eq(page.value().ticks, 0)
  let on = page.press("Enter").wait(35)
  assert_eq(on.value().ticks, 3)
  let off = on.press("Escape").wait(100)
  assert_eq(off.value(), Watch { running: false, ticks: 3 })
  // A clock started again starts over: it does not go on from before.
  assert_eq(off.press("Enter").wait(9).value().ticks, 3)
}
"#;

#[test]
fn a_test_and_screens_follow_what_a_page_listens_to() {
    let dir = std::env::temp_dir().join(format!("ayu-subs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("watch.ayu");
    std::fs::write(&app, APP).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    // `ayu screens` reaches a state through what the one before listens to.
    let shots = dir.join("shots");
    let (ok, out, err) = ayu_cli(&[
        "screens",
        app.to_str().unwrap(),
        "-o",
        shots.to_str().unwrap(),
    ]);
    assert!(ok && out.starts_with("2 screens"), "{out}{err}");
    let found = std::fs::read_dir(&shots)
        .unwrap()
        .filter_map(|e| std::fs::read_to_string(e.unwrap().path()).ok())
        .collect::<String>();
    assert!(found.contains("press Enter on the page"), "{found}");
    let _ = std::fs::remove_dir_all(&dir);
}

// An app that lays out for the window's width, and listens to its size only
// while it is not paused.
const WINDOW: &str = r#"
import "std/browser"
import "std/html"

struct Win derives Eq, Show, With {
  width: Int
  paused: Bool
}

impl Win {
  fn sized(self, width: Int, _: Int) -> Win = self.with(width: width)

  fn pause(self) -> Win = self.with(paused: true)
}

fn view(w: Win) -> html.Html[Win] =
  <div>
    <button onclick=${w.pause()}>${if w.width < 600 { "narrow" } else { "wide" }} ${w.width}</button>
    $if !w.paused { ${browser.window_size(Win.sized)} }
  </div>

pub fn main() -> browser.App[Win] with Dom = browser.page_app(Win { width: 0, paused: false }, view, fn(w, _) { w })
"#;

#[test]
fn screens_tries_a_wide_window_and_a_phones() {
    let dir = std::env::temp_dir().join(format!("ayu-subs-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("win.ayu");
    std::fs::write(&app, WINDOW).unwrap();
    let shots = dir.join("shots");
    let (ok, out, err) = ayu_cli(&[
        "screens",
        app.to_str().unwrap(),
        "-o",
        shots.to_str().unwrap(),
    ]);
    assert!(ok, "{out}{err}");
    let found = std::fs::read_to_string(shots.join("screens.txt")).unwrap();
    assert!(
        found.contains("make the window 1280×800") && found.contains("narrow 390"),
        "{found}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
