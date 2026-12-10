// Derived updates (an experiment, the experimental feature `updates`): an app
// whose page is updated from what each message changes shows, after every
// event, the page its `view` draws. The same source is built with and without
// the feature, the same random clicks go to both, and the pages are compared
// after each: patch(view(s), msg) == view(update(s, msg)).
mod common;
use common::*;

const APP: &str = r#"
import "std/html"

struct Item derives Eq, Show {
  id: Int
  label: String
  done: Bool
}

struct Model derives Eq, Show {
  items: Array[Item]
  selected: Int
  next: Int
  loud: Bool
  clicks: Int
}

enum Msg derives Eq, Show {
  Add
  AddFront
  Toggle(Int)
  Select(Int)
  Rename(Int)
  Remove(Int)
  Reverse
  Clear
  Loud
  Nothing
}

fn item(id: Int) -> Item = Item { id: id, label: "item ${id}", done: false }

fn update(m: Model, msg: Msg) -> (Model, Array[html.Cmd[Msg]]) = match msg {
  Add => (Model { items: m.items.push(item(m.next)), selected: m.selected, next: m.next + 1, loud: m.loud, clicks: m.clicks + 1 }, [])
  AddFront => {
    var items = [item(m.next)]
    for it in m.items {
      items = items.push(it)
    }
    (Model { items: items, selected: m.selected, next: m.next + 1, loud: m.loud, clicks: m.clicks + 1 }, [])
  }
  Toggle(id) => (Model { items: m.items.map(fn(it: Item) -> Item { if it.id == id { Item { id: it.id, label: it.label, done: !it.done } } else { it } }), selected: m.selected, next: m.next, loud: m.loud, clicks: m.clicks + 1 }, [])
  Select(id) => (Model { items: m.items, selected: id, next: m.next, loud: m.loud, clicks: m.clicks + 1 }, [])
  Rename(id) => (Model { items: m.items.map(fn(it: Item) -> Item { if it.id == id { Item { id: it.id, label: it.label + "!", done: it.done } } else { it } }), selected: m.selected, next: m.next, loud: m.loud, clicks: m.clicks + 1 }, [])
  Remove(id) => (Model { items: m.items.filter(fn(it: Item) -> Bool { it.id != id }), selected: m.selected, next: m.next, loud: m.loud, clicks: m.clicks + 1 }, [])
  Reverse => (Model { items: m.items.reverse(), selected: m.selected, next: m.next, loud: m.loud, clicks: m.clicks + 1 }, [])
  Clear => (Model { items: [], selected: 0, next: m.next, loud: m.loud, clicks: m.clicks + 1 }, [])
  Loud => (Model { items: m.items, selected: m.selected, next: m.next, loud: !m.loud, clicks: m.clicks + 1 }, [])
  Nothing => (m, [])
}

fn view(m: Model) -> html.Html[Msg] =
  <div>
    <p class=${if m.loud { Some("loud") } else { None }}>${m.clicks} clicks, ${m.items.len()} items, selected ${m.selected}</p>
    <button onclick=${Add}>add</button>
    <button onclick=${AddFront}>add first</button>
    <button onclick=${Reverse}>reverse</button>
    <button onclick=${Clear}>clear</button>
    <button onclick=${Loud}>loud</button>
    <button onclick=${Nothing}>nothing</button>
    <ul>
      $for it in m.items key it.id {
        <li class=${if it.id == m.selected { Some("on") } else { None }}>
          <button onclick=${Select(it.id)}>${it.label}</button>
          <button onclick=${Toggle(it.id)}>${if it.done { "done" } else { "to do" }}</button>
          <button onclick=${Rename(it.id)}>rename ${it.id}</button>
          <button onclick=${Remove(it.id)}>remove ${it.id}</button>
        </li>
      }
    </ul>
  </div>

pub fn main() -> html.App[Model, Msg] with Dom = html.program((Model { items: [item(1), item(2), item(3)], selected: 0, next: 4, loud: false, clicks: 0 }, []), update, view)
"#;

const DRIVE: &str = r#"
import { start } from "./plain/ayu.js";
import { readFileSync } from "node:fs";
// A stand-in for the DOM that keeps listeners, so clicks can be fired.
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
  get tagName() { return this.tag?.toUpperCase(); }
  setAttribute(name, value) { this.attrs[name] = value; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(kind, f) { (this.listeners[kind] ??= []).push(f); }
  // An event goes up from its target, as a browser's does.
  fire(kind) {
    const e = { type: kind, target: this, preventDefault() {} };
    for (let n = this; n; n = n.parentNode) for (const f of n.listeners[kind] ?? []) f(e);
  }
}
globalThis.document = {
  createElement: (tag) => new Node_(tag),
  createTextNode: (text) => new Node_(undefined, text),
};
const html = (n) => n.tag === undefined
  ? n.data
  : `<${n.tag}${Object.keys(n.attrs).sort().map((k) => ` ${k}="${n.attrs[k]}"`).join("")}>${n.childNodes.map(html).join("")}</${n.tag}>`;
const clickable = (n, out = []) => {
  // (The page itself listens for a derived page's events.)
  if ((n.listeners.click && n.tag !== "main") || n.__ayuOn?.click) out.push(n);
  for (const c of n.childNodes) if (c.tag !== undefined) clickable(c, out);
  return out;
};
const plain = new Node_("main");
const derived = new Node_("main");
await start(readFileSync(new URL("./plain/app.wasm", import.meta.url)), plain);
await start(readFileSync(new URL("./derived/app.wasm", import.meta.url)), derived);
// The derived page's events are heard on the page, by address: it is derived.
const isDerived = clickable(derived).every((n) => n.__ayuOn?.click !== undefined);
let seed = 11;
const rand = (n) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % n; };
let steps = 0;
let same = html(plain) === html(derived);
while (same && steps < 400) {
  const a = clickable(plain);
  const b = clickable(derived);
  if (a.length !== b.length) { same = false; break; }
  const i = rand(a.length);
  a[i].fire("click");
  b[i].fire("click");
  steps++;
  same = html(plain) === html(derived);
}
if (!same) {
  console.log(`after ${steps} clicks:\n${html(plain)}\n${html(derived)}`);
} else {
  console.log(`${isDerived} ${steps} ${plain.childNodes[0].childNodes[0].childNodes[0].data}`);
}
"#;

#[test]
fn a_derived_page_is_the_page_view_draws_after_every_event() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-derived-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, features) in [
        ("plain", r#"["markup"]"#),
        ("derived", r#"["markup", "updates"]"#),
    ] {
        let src = dir.join("src").join(name);
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("ayu.toml"),
            format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n\n[experimental]\nfeatures = {features}\n"
            ),
        )
        .unwrap();
        let app = src.join("app.ayu");
        std::fs::write(&app, APP).unwrap();
        let out = dir.join(name);
        let (ok, _, err) = ayu_cli(&[
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(ok, "{err}");
    }
    std::fs::write(dir.join("drive.mjs"), DRIVE).unwrap();
    let node = std::process::Command::new("node")
        .arg(dir.join("drive.mjs"))
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&node.stdout);
    assert!(
        out.trim().starts_with("true 400 "),
        "{out}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
