// Events with data (SPEC §10.4): a checkbox's change sends whether it is
// checked, and a key sends the message of its name.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"

struct Model derives Eq, Show {
  done: Bool
  said: String
}

enum Msg derives Eq, Show {
  Toggled(Bool)
  Submit
  Cancel
}

fn update(m: Model, msg: Msg) -> Model = match msg {
  Toggled(on) => Model { done: on, said: m.said }
  Submit => Model { done: m.done, said: "submitted" }
  Cancel => Model { done: m.done, said: "cancelled" }
}

fn view(m: Model) -> html.Html[Msg] =
  html.div([], [
    html.input([html.attr("type", "checkbox"), html.attr("aria-label", "done"), html.on_check(Toggled)]),
    html.input([html.attr("aria-label", "answer"), html.on_key("Enter", Submit), html.on_key("Escape", Cancel)]),
    html.span([], [html.text("${m.done} ${m.said}")]),
  ])

pub fn main() -> browser.App[Model, Msg] with Dom = browser.app(Model { done: false, said: "" }, update, view)

test "a checkbox and keys send their messages" {
  assert_eq(update(Model { done: false, said: "" }, Toggled(true)).done, true)
}
"#;

#[test]
fn a_checkbox_and_keys_send_their_messages() {
    let dir = std::env::temp_dir().join(format!("ayu-events-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("events.ayu");
    std::fs::write(&app, APP).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    // `ayu screens` checks and unchecks a checkbox and presses each key.
    let shots = dir.join("shots");
    let (ok, out, err) = ayu_cli(&[
        "screens",
        app.to_str().unwrap(),
        "-o",
        shots.to_str().unwrap(),
    ]);
    assert!(
        ok && out.starts_with("6 screens within 3 steps"),
        "{out}{err}"
    );
    let text = std::fs::read_to_string(shots.join("screens.txt")).unwrap();
    for step in [
        "screen 2: check input \"done\"",
        "screen 3: press Enter in input \"answer\"",
        "screen 4: press Escape in input \"answer\"",
    ] {
        assert!(text.contains(step), "{text}");
    }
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
        // (The listeners of a page drawn by `view`, on elements of the test's
        // own, whose events do not bubble: a page whose updates are compiled
        // listens on the page instead.)
        "--vdom",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    // ayu.js on a stand-in for the DOM whose events are fired by hand: one
    // `keydown` listener for both keys, and a key without a handler does
    // nothing.
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
// A stand-in for the DOM that keeps listeners, so events can be fired.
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
  get tagName() { return this.tag?.toUpperCase(); }
  get type() { return this.attrs.type ?? ""; }
  setAttribute(name, value) { this.attrs[name] = value; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(kind, f) { (this.listeners[kind] ??= []).push(f); }
  fire(kind, extra = {}) { for (const f of this.listeners[kind] ?? []) f({ type: kind, target: this, preventDefault() {}, ...extra }); }
}
globalThis.document = {
  createElement: (tag) => new Node_(tag),
  createTextNode: (text) => new Node_(undefined, text),
};
const mount = new Node_("main");
const app = await start(readFileSync(new URL("./events.wasm", import.meta.url)), mount);
const [box, answer] = mount.childNodes[0].childNodes;
const span = () => app.html().match(/<span>(.*)<\/span>/)[1];
const lines = [];
box.checked = true;
box.fire("change");
lines.push(span());
// A key without a handler does nothing; each named key sends its own.
answer.fire("keydown", { key: "a" });
lines.push(span());
answer.fire("keydown", { key: "Escape" });
lines.push(span());
answer.fire("keydown", { key: "Enter" });
box.checked = false;
box.fire("change");
lines.push(span());
console.log(`${Object.keys(answer.listeners).join(",")} | ${lines.join(" | ")}`);
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&node.stdout).trim(),
        "keydown | true  | true  | true cancelled | false submitted",
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Enter that accepts a conversion of an input method (Japanese, Chinese,
/// Korean) is not the Enter that sends: a chat or a search that takes it
/// sends half a sentence. A browser says so by `isComposing`; Safari, which
/// ends the composition first, by `keyCode` 229.
#[test]
fn a_key_of_an_input_method_is_not_the_pages() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-web-ime-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("ime.ayu");
    std::fs::write(
        &app,
        r#"import "std/browser"
import "std/html"

enum Msg derives Eq, Show { Send, Saved, Typed(String) }

struct Model derives Eq, Show { sent: Int, saved: Int, draft: String }

fn update(m: Model, msg: Msg) -> (Model, Array[browser.Cmd[Msg]]) = match msg {
  Send => (Model { sent: m.sent + 1, saved: m.saved, draft: m.draft }, [])
  Saved => (Model { sent: m.sent, saved: m.saved + 1, draft: m.draft }, [])
  Typed(s) => (Model { sent: m.sent, saved: m.saved, draft: s }, [])
}

fn view(m: Model) -> html.Html[Msg] =
  <div>
    <input oninput=${Typed} onkeydown=${html.key("Enter", Send)} />
    <p>${m.sent} ${m.saved} ${m.draft}</p>
  </div>

fn subs(_m: Model) -> Array[browser.Sub[Msg]] = [browser.page_key("Enter", Saved)]

pub fn main() -> browser.App[Model, Msg] with Dom =
  browser.program((Model { sent: 0, saved: 0, draft: "" }, []), update, view).subs(subs)
"#,
    )
    .unwrap();
    for (name, flags) in [("vdom", &["--vdom"][..]), ("compiled", &[][..])] {
        let out = dir.join(name);
        let mut args = vec!["build", app.to_str().unwrap(), "--target", "web"];
        args.extend_from_slice(flags);
        args.extend(["-o", out.to_str().unwrap()]);
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok && !err.contains("not derived"), "{name}: {err}");
        std::fs::write(
            out.join("drive.mjs"),
            r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
// A stand-in for the DOM whose events go up from their target to the document.
class Node_ {
  constructor(tag, text) { this.tag = tag; this.data = text; this.childNodes = []; this.parentNode = null; this.listeners = {}; this.attrs = {}; }
  appendChild(c) { return this.insertBefore(c, null); }
  insertBefore(c, ref) {
    const i = ref ? this.childNodes.indexOf(ref) : this.childNodes.length;
    this.childNodes.splice(i, 0, c);
    c.parentNode = this;
    return c;
  }
  get tagName() { return this.tag?.toUpperCase(); }
  setAttribute(name, value) { this.attrs[name] = value; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(kind, f) { (this.listeners[kind] ??= []).push(f); }
  fire(kind, extra) {
    const e = { type: kind, target: this, preventDefault() {}, ...extra };
    for (let n = this; n; n = n.parentNode) for (const f of n.listeners[kind] ?? []) f(e);
  }
}
const doc = new Node_("html");
doc.createElement = (tag) => new Node_(tag);
doc.createTextNode = (text) => new Node_(undefined, text);
globalThis.document = doc;
const mount = doc.appendChild(new Node_("main"));
await start(readFileSync(new URL("./ime.wasm", import.meta.url)), mount);
const [input, p] = mount.childNodes[0].childNodes;
const lines = [];
const says = () => lines.push(p.childNodes.map((c) => c.data).join(""));
input.value = "ka";
input.fire("input", { isComposing: true });
input.fire("keydown", { key: "Enter", isComposing: true, keyCode: 229 });
input.fire("keydown", { key: "Enter", isComposing: true, keyCode: 13 });
says();
input.fire("keydown", { key: "Enter", isComposing: false, keyCode: 229 });
says();
input.fire("keydown", { key: "Enter", isComposing: false, keyCode: 13 });
says();
console.log(lines.join(" | "));
"#,
        )
        .unwrap();
        let node = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        // The text is heard as it is composed; the keys only after.
        assert_eq!(
            String::from_utf8_lossy(&node.stdout).trim(),
            "0 0 ka | 0 0 ka | 1 1 ka",
            "{name}: {}",
            String::from_utf8_lossy(&node.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
