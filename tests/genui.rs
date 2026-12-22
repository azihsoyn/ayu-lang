// examples/genui.ayu on ayu.js (SPEC §10.4): a page a model sends again,
// part by part as it streams, keeps the field the user typed in: the same
// element, with what was typed, wherever the part moved.
mod common;
use common::*;

#[test]
fn a_page_sent_again_keeps_the_field_typed_in() {
    let (ok, out, err) = ayu_cli(&["test", "examples/genui.ayu"]);
    assert!(ok && out.contains("2 passed"), "{out}{err}");
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-genui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (ok, _, err) = ayu_cli(&[
        "build",
        "examples/genui.ayu",
        "--target",
        "web",
        "-o",
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    // ayu.js on a stand-in for the DOM that counts the inputs it makes. The
    // first answer draws a field; the user types in it; the second answer,
    // sent one character at a time, puts a note before the field and
    // changes its label. At every step the field is the same element and
    // holds what was typed.
    std::fs::write(
        dir.join("drive.mjs"),
        r#"import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
let inputsMade = 0;
class Node_ {
  constructor(tag, text) { this.tag = tag; this.data = text; this.childNodes = []; this.parentNode = null; this.listeners = {}; this.attrs = {}; this.value = ""; }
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
  createElement: (tag) => { if (tag === "input") inputsMade++; return new Node_(tag); },
  createTextNode: (text) => new Node_(undefined, text),
};
const mount = new Node_("main");
const app = await start(readFileSync(new URL("./genui.wasm", import.meta.url)), mount);
const find = (n, tag) => n.tag === tag ? n : n.childNodes.map((c) => find(c, tag)).find(Boolean);
const stream = (answer, each) => {
  app.send({ chunk: null });
  for (const ch of answer) { app.send({ chunk: ch }); each?.(); }
};
const ask = (id, label) => ({ type: "Ask", value: { id, label } });
const note = (id, body) => ({ type: "Note", value: { id, body } });
stream(JSON.stringify([ask(7, "Name")]));
const field = find(mount, "input");
field.value = "Kim";
field.fire("input");
// The answer sent again: a note before the field, the field's label changed.
let kept = true;
stream(JSON.stringify([note(3, "Tell me more"), ask(7, "Your name")]), () => {
  const now = find(mount, "input");
  if (now !== field || now.value !== "Kim") kept = false;
});
// (What is in the page: one updated by its own code keeps no copy of it.)
const shown = (n) => n.tag ? `<${n.tag}>${n.childNodes.map(shown).join("")}</${n.tag}>` : n.data;
console.log(`${inputsMade} input, kept: ${kept}, value: ${field.value} | ${mount.childNodes.map(shown).join("")}`);
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(dir.join("drive.mjs"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&node.stdout).trim(),
        r#"1 input, kept: true, value: Kim | <div><section><p>Tell me more</p></section><section><label>Your name<input></input></label></section></div>"#,
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
