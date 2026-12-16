// Subscriptions of std/html (SPEC §10.4): what an app listens to while its
// state says so, a timer that repeats, a key pressed anywhere on the page or
// the window's size, started and stopped as the state changes.
mod common;
use common::*;

const APP: &str = r#"
import "std/html"

struct Watch derives Eq, Show {
  running: Bool
  ticks: Int
}

enum Msg derives Eq, Show {
  Start
  Stop
  Tick
}

fn update(w: Watch, msg: Msg) -> (Watch, Array[html.Cmd[Msg]]) = match msg {
  Start => (Watch { running: true, ticks: w.ticks }, [])
  Stop => (Watch { running: false, ticks: w.ticks }, [])
  Tick => (Watch { running: w.running, ticks: w.ticks + 1 }, [])
}

fn view(w: Watch) -> html.Html[Msg] =
  html.p([], [html.text(if w.running { "running" } else { "stopped" })])

// While it runs, a tick every 10 ms, and Escape stops it; stopped, Enter
// starts it. A second `every(10, ...)` is the same as the first.
fn subs(w: Watch) -> Array[html.Sub[Msg]] =
  if w.running { [html.every(10, Tick), html.page_key("Escape", Stop), html.every(10, Tick)] } else { [html.page_key("Enter", Start)] }

pub fn main() -> html.App[Watch, Msg] with Dom = html.program((Watch { running: false, ticks: 0 }, []), update, view).subs(subs)

test "what it listens to follows the state" {
  assert_eq(subs(Watch { running: false, ticks: 0 }), [html.page_key("Enter", Start)])
  assert_eq("${subs(Watch { running: true, ticks: 3 })}", "[Every(10, Tick), PageKey(\"Escape\", Stop), Every(10, Tick)]")
}
"#;

#[test]
fn subscriptions_are_values_and_screens_follows_them() {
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
    // Only std/html makes one: `Sub` is opaque.
    let forged = dir.join("forged.ayu");
    std::fs::write(
        &forged,
        "import \"std/html\"\nenum Msg { A }\npub fn f() -> html.Sub[Msg] = html.Every(0, A)\n",
    )
    .unwrap();
    let (ok, _, err) = ayu_cli(&["check", forged.to_str().unwrap()]);
    assert!(!ok && err.contains("opaque"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn subscriptions_start_and_stop_in_the_page() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-subs-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("watch.ayu");
    std::fs::write(&app, APP).unwrap();
    let out = dir.join("web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        // (Driven without a DOM: the page as `view` draws it, SPEC §10.4.)
        "--vdom",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    // A document that only takes listeners stands in for the browser's;
    // `ticks` is read through what the app was asked to listen to.
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
globalThis.document = new EventTarget();
const press = (key) => document.dispatchEvent(Object.assign(new Event("keydown"), { key }));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let ticks = 0;
const app = await start(readFileSync(new URL("./watch.wasm", import.meta.url)), null);
const dispatch = app.dispatch;
app.dispatch = (h, v) => {
  if (h === -3 && v === "every 10") ticks++;
  return dispatch(h, v);
};
const lines = [app.html()];
press("Escape");
lines.push(`${app.html()} after Escape`);
press("Enter");
lines.push(app.html());
await wait(120);
lines.push(`ticked: ${ticks >= 3}`);
press("Escape");
const stopped = ticks;
lines.push(app.html());
await wait(60);
lines.push(`still: ${ticks === stopped}`);
press("Enter");
lines.push(app.html());
press("Escape");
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
            "<p>stopped</p>",
            "<p>stopped</p> after Escape",
            "<p>running</p>",
            "ticked: true",
            "<p>stopped</p>",
            "still: true",
            "<p>running</p>",
        ],
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// An app that lays out for the window's width, and listens to its size only
// while it is not paused.
const WINDOW: &str = r#"
import "std/html"

struct Win derives Eq, Show {
  width: Int
  paused: Bool
}

enum Msg derives Eq, Show {
  Resized(Int, Int)
  Pause
}

fn update(w: Win, msg: Msg) -> (Win, Array[html.Cmd[Msg]]) = match msg {
  Resized(width, _) => (Win { width: width, paused: w.paused }, [])
  Pause => (Win { width: w.width, paused: true }, [])
}

fn view(w: Win) -> html.Html[Msg] =
  html.p([html.on_click(Pause)], [html.text(if w.width < 600 { "narrow ${w.width}" } else { "wide ${w.width}" })])

fn subs(w: Win) -> Array[html.Sub[Msg]] = if w.paused { [] } else { [html.window_size(Resized)] }

pub fn main() -> html.App[Win, Msg] with Dom = html.program((Win { width: 0, paused: false }, []), update, view).subs(subs)

test "a window's size is a value too" {
  assert_eq(subs(Win { width: 0, paused: false }), [html.window_size(Resized)])
  assert_eq(subs(Win { width: 0, paused: true }), [])
  assert_eq("${subs(Win { width: 0, paused: false })}", "[WindowSize(Resized(640, 480) at 640×480)]")
  // Compared by what each makes of a size.
  assert(html.window_size(Resized) != html.window_size(fn(w: Int, h: Int) -> Msg { Resized(h, w) }))
}
"#;

#[test]
fn the_windows_size_is_heard_at_the_start_and_on_each_change() {
    let dir = std::env::temp_dir().join(format!("ayu-subs-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("win.ayu");
    std::fs::write(&app, WINDOW).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    // `ayu screens` tries a wide window and a phone's.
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
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let out = dir.join("web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        // (Driven without a DOM: the page as `view` draws it, SPEC §10.4.)
        "--vdom",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    // A window that only takes listeners and has a size stands in for the
    // browser's.
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
globalThis.window = Object.assign(new EventTarget(), { innerWidth: 1024, innerHeight: 700 });
const resize = (w) => {
  window.innerWidth = w;
  window.dispatchEvent(new Event("resize"));
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const app = await start(readFileSync(new URL("./win.wasm", import.meta.url)), null);
const lines = [app.html()];
await wait(10);
lines.push(app.html());
resize(390);
lines.push(app.html());
app.dispatch(0); // Pause: it stops listening.
resize(1600);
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
            "<p onclick=\"0\">narrow 0</p>",
            "<p onclick=\"0\">wide 1024</p>",
            "<p onclick=\"0\">narrow 390</p>",
            "<p onclick=\"0\">narrow 390</p>",
        ],
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
