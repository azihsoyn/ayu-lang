// What a key's and a pointer's event says, and `ayu:prevent` (SPEC §10.4):
// `onkeydown=${fn(e) { ... }}`, in an input, a row, a part, and an operation
// that asks the server.
mod common;
use common::*;

const APP: &str = include_str!("data/events.ayu");

fn dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-values-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_trial_presses_and_drags() {
    let dir = dir("trial");
    let app = dir.join("events.ayu");
    std::fs::write(&app, APP).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("2 passed"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Fires the events a browser would, on elements that bubble them, and says
/// what the page shows and whether the browser's own action was stopped.
const DRIVE: &str = r##"
import { start } from "./ayu.js";
import { document, mount } from "./dom.js";
import { readFileSync } from "node:fs";
const root = mount();
const N = root.constructor;
N.prototype.addEventListener = function (kind, f) { ((this.heard ??= {})[kind] ??= []).push(f); };
N.prototype.getBoundingClientRect = () => ({ left: 100, top: 10 });
N.prototype.contains = function (n) { for (; n; n = n.parentNode) if (n === this) return true; return false; };
N.prototype.closest = function (names) { for (let n = this; n; n = n.parentNode) if (names.split(",").includes(n.tag)) return n; return null; };
let held = 0;
N.prototype.setPointerCapture = function () { held++; };
globalThis.document = document;
const asked = [];
globalThis.fetch = async (at, init) => { asked.push(`${init?.method} ${at} ${init?.body}`); return new Response("7", { headers: { "content-type": "application/json" } }); };
await start(readFileSync(new URL("./app.wasm", import.meta.url)), root);
const all = (n = root) => [n, ...n.childNodes.flatMap((c) => all(c))];
const at = (id) => all().find((n) => n.tag && n.getAttribute("id") === id);
const text = (n) => n.data ?? n.childNodes.map(text).join("");
const settled = () => new Promise((done) => setTimeout(done, 20));
const fire = (target, type, extra = {}) => {
  let stopped = false;
  const e = { type, target, preventDefault() { stopped = true; }, ...extra };
  for (let n = target; n; n = n.parentNode) for (const f of n.heard?.[type] ?? []) f(e);
  return stopped;
};
const key = (target, key, extra) => fire(target, "keydown", { key, ...extra });
const type = (id, value) => { const n = at(id); n.value = value; fire(n, "input"); };
const said = () => text(at("said"));
type("text", "hi");
key(at("text"), "Enter");
console.log(said());
// The Enter that accepts a conversion of an input method, and a key held down.
key(at("text"), "Enter", { ctrlKey: true, isComposing: true });
key(at("text"), "Enter", { ctrlKey: true, repeat: true });
console.log(said());
key(at("text"), "Enter", { ctrlKey: true });
console.log(said());
// Only the keys that are named are stopped, with just what is held with them.
const stops = [["ArrowDown"], ["ArrowDown", { shiftKey: true }], ["ArrowDown", { altKey: true }], ["ArrowUp"], ["k"], ["k", { ctrlKey: true }], ["K", { ctrlKey: true, shiftKey: true }], ["k", { metaKey: true }], ["+", { ctrlKey: true }], ["?", { shiftKey: true }], ["Tab"]];
console.log(stops.map(([k, x]) => Number(key(at("text"), k, x))).join(""));
console.log([key(at("menu"), " "), (key(at("menu"), "Escape"), key(at("menu"), " "))].join(" "));
// An operation that asks the server, and `keyup`.
type("text", "yo");
key(at("ask"), "Enter");
key(at("ask"), "Enter", { shiftKey: true });
fire(at("ask"), "keyup", { key: "z" });
await settled();
console.log(said(), asked.join());
// In a row of a list.
const rows = () => all().filter((n) => n.tag === "button" && text(n).startsWith("row"));
console.log(key(rows()[1], "ArrowUp"), key(rows()[1], "x", { altKey: true, metaKey: true }), rows().map(text).join());
// A pointer, from the element's top left, wherever in it it is pressed; one
// that is dragged is heard until it is let go, but for a button in it.
const bar = () => at("bar");
const ptr = (target, type, x, y, buttons) => fire(target, type, { clientX: x, clientY: y, buttons, pointerId: 1 });
const width = () => text(bar().childNodes.find((n) => n.tag === "b"));
ptr(bar(), "pointermove", 104.4, 12, 0);
const steps = [width()];
ptr(at("reset"), "pointerdown", 110, 12, 1);
steps.push(held);
ptr(bar().childNodes[0], "pointerdown", 150, 12, 1);
steps.push(held, width());
ptr(bar(), "pointermove", 400, 12, 1);
ptr(bar(), "pointerup", 400, 13, 0);
steps.push(width());
console.log(steps.join(" | "));
"##;

#[test]
fn a_page_hears_what_the_browser_says() {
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
    std::fs::write(&app, APP).unwrap();
    for flags in [&[][..], &["--vdom"][..], &["--selfhost"][..]] {
        let out = dir.join("web");
        let _ = std::fs::remove_dir_all(&out);
        let mut args = vec!["build", app.to_str().unwrap(), "--target", "web", "-o"];
        args.push(out.to_str().unwrap());
        args.extend(flags);
        // (The compiler in Ayu is built once, where `tests/selfhost_build.rs`
        // keeps it.)
        let made = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(&args)
            .env("AYU_HOME", std::env::temp_dir().join("ayu-selfhost-home"))
            .env("AYU_NO_CACHE", "1")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&made.stderr);
        assert!(made.status.success(), "{flags:?}: {err}");
        assert_eq!(
            out.join("updates.json").exists(),
            flags != ["--vdom"],
            "{flags:?}: {err}"
        );
        std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
        let run = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&run.stdout)
                .lines()
                .collect::<Vec<_>>(),
            [
                "text hi sent  open false asked 0 up ",
                "text hi sent  open false asked 0 up ",
                "text  sent hi open false asked 0 up ",
                "10000110110",
                "false true",
                "text yo sent hi open true asked 7 up z POST /send \"yo\"",
                "true false row 1 ,row 2 x true true",
                "bar 0 4002 | 0 | 1 | bar 50 4002 | bar 303 4002",
            ],
            "{flags:?}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_an_event_does_not_say_does_not_compile() {
    let dir = dir("refused");
    let app = dir.join("app.ayu");
    let check = |markup: &str| {
        let src = format!(
            "import \"std/html\"\nstruct Page derives With {{ said: String }}\nimpl Page {{\n  fn view(self) -> html.Html[Page] = <main>{markup}</main>\n}}\n"
        );
        std::fs::write(&app, src).unwrap();
        let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        (ok, err)
    };
    for fine in [
        "<input onkeydown=${fn(e) { with(said: e.key) }} />",
        "<input onkeydown=${fn(e: html.KeyEvent) { with(said: e.key) }} ayu:prevent=\"Tab Ctrl+Shift+F5 k + Ctrl++\" />",
        "<input onkeydown=${html.key(\"Enter\", with(said: \"\"))} ayu:prevent=\"Enter\" />",
        "<input onkeydown=${fn(e) { with(said: e.key) }} ayu:prevent=${said} />",
        "<div onpointermove=${fn(e) { with(said: \"${e.x}\") }}></div>",
        "<div onpointerdown=${with(said: \"down\")}></div>",
    ] {
        let (ok, err) = check(fine);
        assert!(ok, "{fine}: {err}");
    }
    for (markup, says) in [
        (
            "<input onkeydown=${fn(e) { with(said: e.target) }} />",
            "'std/html.KeyEvent' has no field 'target'",
        ),
        (
            "<div onpointermove=${fn(e) { with(said: e.key) }}></div>",
            "'std/html.PointerEvent' has no field 'key'",
        ),
        (
            "<input onkeydown=${with(said: \"\")} />",
            "or a function of the key: onkeydown=${fn(e) { ... }}",
        ),
        (
            "<p onkeydown=${fn(e) { with(said: e.key) }}>x</p>",
            "onkeydown on <p> needs a mouse",
        ),
        (
            "<p onkeyup=${fn(e) { with(said: e.key) }}>x</p>",
            "onkeyup on <p> needs a mouse",
        ),
        // One written wrong would stop nothing, and say nothing.
        (
            "<input onkeydown=${fn(e) { with(said: e.key) }} ayu:prevent=\"ArowUp\" />",
            "ayu:prevent has no key 'ArowUp'",
        ),
        (
            "<input onkeydown=${fn(e) { with(said: e.key) }} ayu:prevent=\"Control+K\" />",
            "ayu:prevent has no key 'Control+K'",
        ),
        (
            "<input onkeyup=${fn(e) { with(said: e.key) }} ayu:prevent=\"Enter\" />",
            "this element has no onkeydown",
        ),
        (
            "<input onkeydown=${fn(e) { with(said: e.key) }} prevent=\"Enter\" />",
            "written `ayu:prevent=${...}`",
        ),
    ] {
        let (ok, err) = check(markup);
        assert!(!ok && err.contains(says), "{markup}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
