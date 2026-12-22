// Derived updates (SPEC §10.4, "Compiled updates"): an app
// whose page is updated from what each message changes shows, after every
// event, the page its `view` draws. The same source is built with and without
// the feature, the same random clicks go to both, and the pages are compared
// after each: patch(view(s), msg) == view(update(s, msg)).
mod common;
mod tree;
use common::*;

const APP: &str = r#"
import "std/browser"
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

fn update(m: Model, msg: Msg) -> (Model, Array[browser.Cmd[Msg]]) = match msg {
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
          $if it.done {
            <s>finished</s>
          }
        </li>
      }
    </ul>
  </div>

pub fn main() -> browser.App[Model, Msg] with Dom = browser.program((Model { items: [item(1), item(2), item(3)], selected: 0, next: 4, loud: false, clicks: 0 }, []), update, view)
"#;

// The shapes the first does not have: `let`s in `view`, typing, checkboxes,
// keys, a loop without keys over `enumerate`, `$if`.
const FORM: &str = r#"
import "std/browser"
import "std/html"

struct Row derives Eq {
  text: String
  done: Bool
}

struct Form {
  rows: Array[Row]
  draft: String
  show_done: Bool
  pressed: Int
}

enum Msg {
  Typed(String)
  Add
  Check(Int, Bool)
  ShowDone(Bool)
  Drop(Int)
  Escape
}

fn update(f: Form, msg: Msg) -> Form = match msg {
  Typed(t) => Form { rows: f.rows, draft: t, show_done: f.show_done, pressed: f.pressed }
  Add => if f.draft == "" { f } else { Form { rows: f.rows.push(Row { text: f.draft, done: false }), draft: "", show_done: f.show_done, pressed: f.pressed + 1 } }
  Check(i, on) => Form { rows: match f.rows.get(i) { Some(r) => f.rows.set(i, Row { text: r.text, done: on }), None => f.rows }, draft: f.draft, show_done: f.show_done, pressed: f.pressed }
  ShowDone(on) => Form { rows: f.rows, draft: f.draft, show_done: on, pressed: f.pressed }
  Drop(i) => Form { rows: f.rows.enumerate().filter(fn(p: (Int, Row)) -> Bool { p.0 != i }).map(fn(p: (Int, Row)) -> Row { p.1 }), draft: f.draft, show_done: f.show_done, pressed: f.pressed }
  Escape => Form { rows: f.rows, draft: "", show_done: f.show_done, pressed: f.pressed + 1 }
}

fn view(f: Form) -> html.Html[Msg] {
  let open = f.rows.filter(fn(r: Row) -> Bool { !r.done }).len()
  let title = "${open} open of ${f.rows.len()}"
  <section>
    <h2>${title}</h2>
    <input value=${f.draft} oninput=${Typed} onkeydown=${html.key("Enter", Add)} onkeydown=${html.key("Escape", Escape)} />
    <label><input type="checkbox" ayu:oncheck=${ShowDone} />show done</label>
    <p>
      $if f.show_done {
        <span>showing done, ${f.pressed} keys</span>
      } else {
        <b>hiding done</b>
      }
    </p>
    <ol>
      $for (i, r) in f.rows.enumerate() {
        <li class=${if r.done { "done" } else { "" }}>
          <input type="checkbox" ayu:oncheck=${fn(on: Bool) -> Msg { Check(i, on) }} />
          <button onclick=${Drop(i)}>${r.text} ${if f.show_done || !r.done { "shown" } else { "hidden" }}</button>
        </li>
      }
    </ol>
  </section>
}

pub fn main() -> browser.App[Form, Msg] with Dom = browser.app(Form { rows: [], draft: "", show_done: false, pressed: 0 }, update, view)
"#;

const DRIVE: &str = r#"
import { start, shapeEvents } from "./plain/ayu.js";
// The derived page runs on the runtime its build wrote (without what a
// lean app never asks for, when it is one).
import { start as startDerived } from "./derived/ayu.js";
import { readFileSync } from "node:fs";
// A stand-in for the DOM that keeps listeners, so clicks can be fired.
class Node_ {
  constructor(tag, text, ns) { this.tag = tag; this.namespaceURI = ns; this.data = text; this.childNodes = []; this.parentNode = null; this.listeners = {}; this.attrs = {}; }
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
    const c = new Node_(this.tag, this.data, this.namespaceURI);
    c.attrs = { ...this.attrs };
    if (deep) for (const k of this.childNodes) c.appendChild(k.cloneNode(true));
    return c;
  }
  setAttribute(name, value) { this.attrs[name] = value; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(kind, f) { (this.listeners[kind] ??= []).push(f); }
  // An event goes up from its target, as a browser's does.
  fire(kind, key) {
    const e = { type: kind, target: this, key, preventDefault() {} };
    for (let n = this; n; n = n.parentNode) for (const f of n.listeners[kind] ?? []) f(e);
  }
}
globalThis.document = {
  createElement: (tag) => new Node_(tag),
  createElementNS: (ns, tag) => new Node_(tag, undefined, ns),
  createTextNode: (text) => new Node_(undefined, text),
};
const html = (n) => n.tag === undefined
  ? n.data
  : `<${n.namespaceURI ? "svg:" : ""}${n.tag}${Object.keys(n.attrs).sort().map((k) => ` ${k}="${n.attrs[k]}"`).join("")}${n.value === undefined ? "" : ` .value="${n.value}"`}>${n.childNodes.map(html).join("")}</${n.tag}>`;
// Each element's events, and the element: the page itself listens for a
// derived page's.
const events = (n, out = []) => {
  // (An element of a list drawn from a shape has its events in the shape.)
  const shaped = n.__ayuOn || n.__ayuAt !== undefined ? undefined : shapeEvents?.(n)?.events;
  const kinds = n.__ayuOn ? Object.keys(n.__ayuOn) : shaped ? Object.keys(shaped) : n.tag === "main" ? [] : Object.keys(n.listeners);
  for (const k of kinds.sort()) out.push([n, k]);
  for (const c of n.childNodes) if (c.tag !== undefined) events(c, out);
  return out;
};
const clickable = (n) => events(n).filter(([_, k]) => k === "click").map(([n]) => n);
const plain = new Node_("main");
const derived = new Node_("main");
await start(readFileSync(new URL("./plain/app.wasm", import.meta.url)), plain);
await startDerived(readFileSync(new URL("./derived/app.wasm", import.meta.url)), derived);
// The derived page's events are heard on the page, by address: it is derived.
const isDerived = events(derived).length > 0 && events(derived).every(([n]) => n.__ayuOn !== undefined || shapeEvents(n)?.events !== undefined);
let seed = 11;
// (The high bits: the low ones of this generator repeat in short cycles.)
const rand = (n) => { seed = (seed * 1103515245 + 12345) % 2147483648; return Math.floor(seed / 65536) % n; };
let steps = 0;
let same = html(plain) === html(derived);
// The most elements with an address on the page at once.
const addressed = (n) => (n.__ayuAt !== undefined ? 1 : 0) + n.childNodes.reduce((s, c) => s + addressed(c), 0);
let peak = addressed(derived);
while (same && steps < 400) {
  const a = events(plain);
  const b = events(derived);
  if (a.length !== b.length || a.some(([_, k], i) => b[i][1] !== k)) { same = false; break; }
  const i = rand(a.length);
  const kind = a[i][1];
  // What the event says: a word typed, a box checked or not, a key.
  const word = ["", "milk", "eggs", "tea"][rand(4)];
  const checked = rand(2) === 1;
  const key = ["Enter", "Escape", "a"][rand(3)];
  for (const [n] of [a[i], b[i]]) {
    if (kind === "input") n.value = word;
    if (kind === "change") { n.type = "checkbox"; n.checked = checked; }
    n.fire(kind, key);
  }
  steps++;
  same = html(plain) === html(derived);
  peak = Math.max(peak, addressed(derived));
}
// What ayu.js keeps by address does not grow with the events: the
// addresses of elements gone are dropped.
const within = (n) => { for (; n; n = n.parentNode) if (n === derived) return true; return false; };
const left = [...(derived.__ayuAddresses ?? new Map()).values()].filter((n) => !within(n)).length;
const leaked = left > 2 * Math.max(16, peak);
if (leaked) {
  console.log(`${left} addresses of elements gone are kept (at most ${peak} on the page at once)`);
} else if (!same) {
  console.log(`after ${steps} clicks:\n${html(plain)}\n${html(derived)}`);
} else {
  console.log(`${isDerived} ${steps} ${html(plain).length}`);
}
"#;

#[test]
fn a_derived_page_is_the_page_view_draws_after_every_event() {
    commutes("rows", APP);
}

#[test]
fn a_derived_form_is_the_page_view_draws_after_every_event() {
    commutes("form", FORM);
}

/// The form with its draft as personal data: the text, the input's `value`
/// and what is typed, with no `expose()` in `view`.
/// [`FORM`], whose draft is personal data.
fn form_pii() -> String {
    let mut src = FORM.to_string();
    for (from, to) in [
        ("draft: String", "draft: PII[String]"),
        ("Typed(String)", "Typed(PII[String])"),
        ("draft: \"\"", "draft: PII.new(\"\")"),
        ("f.draft == \"\"", "f.draft.expose() == \"\""),
        ("text: f.draft,", "text: f.draft.expose(),"),
        (
            "<h2>${title}</h2>",
            "<h2>${title}</h2>\n    <p>${f.draft}</p>",
        ),
    ] {
        assert!(src.contains(from), "{from}");
        src = src.replace(from, to);
    }
    src
}

/// A form read as a type when it is sent (`ayu:onform`).
const SENT: &str = r#"import "std/browser"
import "std/html"
import "std/json"

struct Contact derives Eq, Show, Json { email: String, age: Option[Int] }

struct Person derives Eq, Show, Json { name: String, contacts: Array[Contact], contact: Contact }

enum Msg { Sent(Result[Person, html.FormError]) }

struct Model derives Eq, Show { said: String, sent: Int }

fn update(m: Model, msg: Msg) -> Model = match msg {
  Sent(Ok(p)) => Model { said: p.name, sent: m.sent + 1 }
  Sent(Err(e)) => Model { said: e.first(), sent: m.sent }
}

fn view(m: Model) -> html.Html[Msg] =
  <main>
    <form ayu:onform=${Sent}>
      <input name="name" aria-label="Name"/>
      <input name="contact.email" aria-label="Email"/>
      <button>Send</button>
    </form>
    <p>${m.said} ${m.sent}</p>
  </main>

pub fn main() -> browser.App[Model, Msg] with Dom = browser.app(Model { said: "", sent: 0 }, update, view)
"#;

/// [`SENT`], whose type holds personal data further in.
fn sent_pii() -> String {
    let src = SENT.replace("email: String", "email: PII[String]");
    assert_ne!(src, SENT);
    src
}

#[test]
fn a_derived_form_of_personal_data_is_the_page_view_draws() {
    commutes("form-pii", &form_pii());
}

/// Links whose address turns from one that goes somewhere to one that runs
/// (`javascript:`) and back, alone and in a list: compiled updates leave it
/// out, and put it back, as `view` does.
fn links() -> String {
    APP.replace(
        r#"<button onclick=${Loud}>loud</button>"#,
        r#"<button onclick=${Loud}>loud</button>
    <a href=${if m.loud { "javascript:x" } else { "/a" }}>one</a>
    <a href="${if m.loud { "javascript" } else { "https" }}://x.example">two</a>"#,
    )
    .replace(
        r#"<li class=${if it.id == m.selected { Some("on") } else { None }}>"#,
        r#"<li class=${if it.id == m.selected { Some("on") } else { None }}>
          <a href="${if it.done { "javascript:" } else { "/" }}${it.id}">go</a>"#,
    )
}

/// The same in a page written with functions, whose `attr` says on the
/// element that it refused an address.
const LINK_FNS: &str = r#"import "std/browser"
import "std/html"

enum Msg derives Eq, Show { Turn, Same }

struct Model derives Eq, Show { on: Bool, n: Int }

fn update(m: Model, msg: Msg) -> Model = match msg {
  Turn => Model { on: !m.on, n: m.n + 1 }
  Same => m
}

fn view(m: Model) -> html.Html[Msg] = html.div([], [
  html.button([html.on_click(Turn)], [html.text("turn")]),
  html.button([html.on_click(Same)], [html.text("same")]),
  html.el("a", [html.attr("href", if m.on { "javascript:x" } else { "/${m.n}" })], [html.text("one")]),
  html.el("a", [html.attr("HREF", if m.on { "javascript:${m.n}" } else { "/a" })], [html.text("two")]),
  html.el("a", [html.attr("href", "javascript:x")], [html.text("three")]),
  html.el("b", [html.attr("onclick", "x")], [html.text("four")]),
  html.el("b", [html.attr("OnClick", "${m.n}")], [html.text("five")]),
])

pub fn main() -> browser.App[Model, Msg] with Dom = browser.app(Model { on: false, n: 0 }, update, view)
"#;

#[test]
fn links_whose_address_may_run_are_the_page_view_draws() {
    let src = links();
    assert_eq!(src.matches("href=").count(), 3);
    commutes("links", &src);
    commutes("link-fns", LINK_FNS);
    assert!(!report("link-fns-report", LINK_FNS).contains("not derived"));
}

/// An `<svg>`'s elements are SVG's however they come to the page: with it, in
/// a list, drawn again by an `$if`, or from a function; those in a
/// `<foreignObject>` are HTML's. A browser draws nothing of an HTML `<rect>`.
fn charts() -> String {
    APP.replace(
        "fn view(m: Model) -> html.Html[Msg] =",
        r##"fn dot(x: Int) -> html.Html[Msg] = <circle cx=${x} r="2"/>

fn view(m: Model) -> html.Html[Msg] ="##,
    )
    .replace(
        "    <ul>\n",
        r##"    <svg viewBox="0 0 100 20" class=${if m.loud { "loud" } else { "quiet" }}>
      <defs><linearGradient id="g"><stop offset="0"/></linearGradient></defs>
      <g>
        $for it in m.items key it.id {
          <rect x=${it.id} height=${if it.done { 9 } else { 4 }} fill="url(#g)"><title>${it.label}</title></rect>
        }
      </g>
      <g>$if m.loud { <path d="M0 0"/> } else { <text>${m.clicks}</text> }</g>
      <g>${dot(m.next)}</g>
      <foreignObject><p>${m.clicks}</p></foreignObject>
    </svg>
    <ul>
"##,
    )
}

#[test]
fn an_svg_is_made_of_svgs_elements() {
    let src = charts();
    assert!(src.contains("<foreignObject>") && src.contains("dot(m.next)"));
    commutes("charts", &src);
    // And that they are SVG's at all, on the page without a browser.
    let dir = std::env::temp_dir().join(format!("ayu-svg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.ayu"), &src).unwrap();
    for (name, flags) in [("compiled", &[][..]), ("vdom", &["--vdom"][..])] {
        let out = dir.join(name);
        let app = dir.join("app.ayu");
        let mut args = vec!["build", app.to_str().unwrap(), "--target", "web"];
        args.extend_from_slice(flags);
        args.extend(["-o", out.to_str().unwrap()]);
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{name}: {err}");
        std::fs::write(
            out.join("drive.mjs"),
            r##"
import { start } from "./ayu.js";
import { document, mount } from "./dom.js";
import { readFileSync } from "node:fs";
globalThis.document = document;
const made = { html: new Set(), svg: new Set() };
const root = mount();
const app = await start(readFileSync(new URL("./app.wasm", import.meta.url)), root);
const look = (n) => {
  if (n.tag !== undefined) made[n.namespaceURI === "http://www.w3.org/2000/svg" ? "svg" : "html"].add(n.tag);
  n.childNodes.forEach(look);
};
look(root);
console.log(`${[...made.svg].sort()} | ${[...made.html].sort()}`);
"##,
        )
        .unwrap();
        let node = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output();
        let Ok(node) = node else {
            eprintln!("node is not installed: not running the web app");
            return;
        };
        assert_eq!(
            String::from_utf8_lossy(&node.stdout).trim(),
            "circle,defs,foreignObject,g,linearGradient,rect,stop,svg,text,title | button,div,li,p,ul",
            "{name}: {}",
            String::from_utf8_lossy(&node.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part made by a function whose message type only the page decides.
fn parts() -> String {
    APP.replace(
        "fn view(m: Model) -> html.Html[Msg] =",
        r#"fn badge[M](n: Int) -> html.Html[M] = html.span([html.class("n${n}")], [html.text("${n}")])

fn view(m: Model) -> html.Html[Msg] ="#,
    )
    .replace(
        "    <ul>\n",
        r#"    ${badge(m.clicks)}
    <p>${html.el("b", [], [html.text("${m.next}")])} and ${badge(7)}</p>
    <ul>
"#,
    )
    .replace(
        "${it.label}</button>",
        "${it.label}</button>\n          ${badge(it.id)}",
    )
}

#[test]
fn a_part_takes_its_message_type_from_the_page() {
    let src = parts();
    assert_eq!(src.matches("${badge(").count(), 3);
    commutes("parts", &src);
}

/// A page with a button that a hole gives: through a function, one that
/// calls another, a method, a let, or a function given to `map`.
fn given_buttons() -> Vec<(&'static str, String)> {
    let page = |hole: &str| {
        APP.replace(
            "fn view(m: Model) -> html.Html[Msg] =",
            r#"fn more(m: Model) -> html.Html[Msg] = <button onclick=${Add}>more than ${m.items.len()}</button>

fn through(m: Model) -> html.Html[Msg] = more(m)

impl Model { fn own(self) -> html.Html[Msg] = <button onclick=${Add}>add to ${self.items.len()}</button> }

fn view(m: Model) -> html.Html[Msg] ="#,
        )
        .replace("    <ul>\n", &format!("    ${{{hole}}}\n    <ul>\n"))
    };
    vec![
        ("given-function", page("more(m)")),
        ("given-through", page("through(m)")),
        ("given-method", page("m.own()")),
        ("given-map", page("[m].map(more)")),
        ("given-let", given_let()),
    ]
}

/// The same through a let of `view`.
fn given_let() -> String {
    r#"import "std/browser"
import "std/html"

struct Model { n: Int }

enum Msg { Up }

fn update(m: Model, msg: Msg) -> Model = match msg {
  Up => Model { n: m.n + 1 }
}

fn view(m: Model) -> html.Html[Msg] {
  let b: html.Html[Msg] = <button onclick=${Up}>${m.n}</button>
  <div><p>${m.n}</p>${b}</div>
}

pub fn main() -> browser.App[Model, Msg] with Dom = browser.app(Model { n: 0 }, update, view)
"#
    .to_string()
}

/// A button that a function gives was drawn on a page with compiled updates
/// and did nothing when it was pressed: the page could not find its message.
/// Such a page is drawn by `view`, and says so.
#[test]
fn a_button_that_a_hole_gives_does_what_it_says() {
    for (label, src) in given_buttons() {
        assert!(src.contains("onclick"), "{label}");
        let said = report(label, &src);
        assert!(
            said.contains("not derived")
                && said.contains("events in what a function or a value gives"),
            "{label}: {said}"
        );
    }
}

/// The same, from a package of the program's: its functions name each other
/// without its path. One without a button keeps the updates compiled, and
/// takes its message type from the page as a function of the page's own does.
#[test]
fn a_button_that_another_package_gives_does_what_it_says() {
    let part = r#"import "std/html"

pub struct Foot { n: Int }

impl Foot { pub fn show[M](self, m: M) -> html.Html[M] = button(m, self.n) }

pub fn foot[M](m: M, n: Int) -> html.Html[M] = button(m, n)

fn button[M](m: M, n: Int) -> html.Html[M] = <button onclick=${m}>${n}</button>

pub fn plain[M](n: Int) -> html.Html[M] = <b>${n}</b>
"#;
    for (hole, derived) in [
        ("part.foot(Add, m.clicks)", false),
        ("part.Foot { n: m.clicks }.show(Add)", false),
        ("part.plain(m.clicks)", true),
    ] {
        let src = format!("import \"part\"\n{APP}")
            .replace("    <ul>\n", &format!("    ${{{hole}}}\n    <ul>\n"));
        let said = report_with("given-package", &src, &[("part/part.ayu", part)]);
        assert_eq!(!said.contains("not derived"), derived, "{hole}: {said}");
    }
}

/// The compiler's `data-pii` is in a page with compiled updates and in one
/// drawn by `view` (`commutes` holds them to the same elements), and not in
/// a page that shows no personal data.
#[test]
fn a_page_that_shows_personal_data_is_marked() {
    let dir = std::env::temp_dir().join(format!("ayu-derived-mark-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, src, flags, marked) in [
        ("derived", form_pii(), &[][..], true),
        ("plain", form_pii(), &["--vdom"][..], true),
        ("none", FORM.to_string(), &[][..], false),
    ] {
        let app = dir.join(format!("{name}.ayu"));
        std::fs::write(&app, src).unwrap();
        let out = dir.join(name);
        let mut args = vec!["build", app.to_str().unwrap(), "--target", "web"];
        args.extend_from_slice(flags);
        args.extend(["-o", out.to_str().unwrap()]);
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{name}: {err}");
        assert!(!err.contains("not derived"), "{name}: {err}");
        let wasm = std::fs::read_dir(&out)
            .unwrap()
            .map(|f| f.unwrap().path())
            .find(|p| p.extension().is_some_and(|x| x == "wasm"))
            .unwrap();
        let wasm = std::fs::read(wasm).unwrap();
        let has = wasm.windows(8).any(|w| w == b"data-pii");
        assert_eq!(has, marked, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page whose `view` filters, groups and sorts in `let`s (the dashboard
/// of bench/frontend, smaller).
const DASH: &str = r##"// A heavier page: 100,000 rows, filtered as one types, with totals per
// category and the 100 largest of what matches. Written as one would,
// with no regard for the cost: `view` filters, groups and sorts.
import "std/browser"
import "std/html"

struct Row derives Eq, Show {
  id: Int
  name: String
  cat: Int
  value: Int
}

struct Model derives Eq, Show {
  rows: Array[Row]
  query: String
}

struct Total derives Eq, Show {
  cat: Int
  count: Int
  sum: Int
}

enum Msg derives Eq, Show {
  Load
  Query(String)
}

fn words() -> Array[String] = ["milk", "eggs", "tea", "big", "small"]

fn load(n: Int) -> Array[Row] {
  let w = words()
  var rows: Array[Row] = []
  var seed = 42
  for id in 0..n {
    seed = (seed * 1103515245 + 12345) % 2147483648
    let a = w.get(seed % w.len()).unwrap_or("")
    seed = (seed * 1103515245 + 12345) % 2147483648
    let b = w.get(seed % w.len()).unwrap_or("")
    seed = (seed * 1103515245 + 12345) % 2147483648
    rows = rows.push(Row { id: id, name: "${a} ${b} ${id}", cat: seed % 10, value: (seed / 16) % 10000 })
  }
  rows
}

fn update(m: Model, msg: Msg) -> (Model, Array[browser.Cmd[Msg]]) = match msg {
  Load => (Model { rows: load(60), query: m.query }, [])
  Query(q) => (Model { rows: m.rows, query: q }, [])
}

// Each category's number of rows and sum of values.
fn totals(rows: Array[Row]) -> Array[Total] {
  var count: Array[Int] = Array.filled(10, 0)
  var sum: Array[Int] = Array.filled(10, 0)
  for r in rows {
    count = count.set(r.cat, count.at(r.cat) + 1)
    sum = sum.set(r.cat, sum.at(r.cat) + r.value)
  }
  var out: Array[Total] = []
  for c in 0..10 {
    out = out.push(Total { cat: c, count: count.at(c), sum: sum.at(c) })
  }
  out
}

// The 100 of the largest value (the smaller id first among equals).
fn top(rows: Array[Row]) -> Array[Row] {
  let sorted = rows.sort_by(fn(a: Row, b: Row) -> Int { if a.value != b.value { b.value - a.value } else { a.id - b.id } })
  var out: Array[Row] = []
  for r in sorted {
    if out.len() < 7 {
      out = out.push(r)
    }
  }
  out
}

fn view(m: Model) -> html.Html[Msg] {
  let hits: Array[Row] = m.rows.filter(fn(r: Row) -> Bool { r.name.contains(m.query) })
  let sums: Array[Total] = totals(hits)
  let best: Array[Row] = top(hits)
  <div>
    <button id="load" onclick=${Load}>Load 100,000 rows</button>
    <input id="q" oninput=${Query} />
    <p id="count">${hits.len()} match</p>
    <table id="totals"><tbody>
      $for t in sums key "${t.cat}" {
        <tr><td>${t.cat}</td><td>${t.count}</td><td>${t.sum}</td></tr>
      }
    </tbody></table>
    <table id="top"><tbody>
      $for r in best key "${r.id}" {
        <tr><td>${r.id}</td><td>${r.name}</td><td>${r.value}</td></tr>
      }
    </tbody></table>
  </div>
}

pub fn main() -> browser.App[Model, Msg] with Dom = browser.program((Model { rows: [], query: "" }, []), update, view)
"##;

/// The dashboard written with the operators of arrays, whose lets follow
/// the rows by their changes (`ayu_env_step`).
const DASH_OPS: &str = r##"// The page of ../dash, with `view` written with the operators of arrays
// (filter, sum_by, sort_by, take) where ../dash has loops of its own.
import "std/browser"
import "std/html"

struct Row derives Eq, Show {
  id: Int
  name: String
  cat: Int
  value: Int
}

struct Model derives Eq, Show {
  rows: Array[Row]
  query: String
  edits: Int
}

struct Total derives Eq, Show {
  cat: Int
  count: Int
  sum: Int
}

enum Msg derives Eq, Show {
  Load
  Query(String)
  Edit
  Add
}

fn words() -> Array[String] = ["milk", "eggs", "tea", "big", "small"]

fn load(n: Int) -> Array[Row] {
  let w = words()
  var rows: Array[Row] = []
  var seed = 42
  for id in 0..n {
    seed = (seed * 1103515245 + 12345) % 2147483648
    let a = w.get(seed % w.len()).unwrap_or("")
    seed = (seed * 1103515245 + 12345) % 2147483648
    let b = w.get(seed % w.len()).unwrap_or("")
    seed = (seed * 1103515245 + 12345) % 2147483648
    rows = rows.push(Row { id: id, name: "${a} ${b} ${id}", cat: seed % 10, value: (seed / 16) % 10000 })
  }
  rows
}

fn update(m: Model, msg: Msg) -> (Model, Array[browser.Cmd[Msg]]) = match msg {
  Load => (Model { rows: load(60), query: m.query, edits: 0 }, [])
  Query(q) => (Model { rows: m.rows, query: q, edits: m.edits }, [])
  // A row's value changes: the next row of a fixed stride.
  Edit => if m.rows.len() == 0 {
    (m, [])
  } else {
    let i = (m.edits * 17) % m.rows.len()
    let r = m.rows.at(i)
    (Model { rows: m.rows.set(i, Row { id: r.id, name: r.name, cat: r.cat, value: (r.value + 5003) % 10000 }), query: m.query, edits: m.edits + 1 }, [])
  }
  Add => {
    let n = m.rows.len()
    (Model { rows: m.rows.push(Row { id: n, name: "added row ${n}", cat: n % 10, value: (n * 37) % 10000 }), query: m.query, edits: m.edits }, [])
  }
}

// The rows by value, the largest first (the smaller id first among equals).
fn by_value(a: Row, b: Row) -> Int = if a.value != b.value { b.value - a.value } else { a.id - b.id }

fn totals_of(counts: Array[Int], sums: Array[Int]) -> Array[Total] {
  var out: Array[Total] = []
  for c in 0..counts.len() {
    out = out.push(Total { cat: c, count: counts.at(c), sum: sums.at(c) })
  }
  out
}

fn view(m: Model) -> html.Html[Msg] {
  let hits: Array[Row] = m.rows.filter(fn(r: Row) -> Bool { r.name.contains(m.query) })
  let counts: Array[Int] = hits.sum_by(10, fn(r: Row) -> Int { r.cat }, fn(r: Row) -> Int { 1 })
  let amounts: Array[Int] = hits.sum_by(10, fn(r: Row) -> Int { r.cat }, fn(r: Row) -> Int { r.value })
  let sums: Array[Total] = totals_of(counts, amounts)
  let best: Array[Row] = hits.sort_by(by_value).take(7)
  <div>
    <button id="load" onclick=${Load}>Load 100,000 rows</button>
    <input id="q" oninput=${Query} />
    <button id="edit" onclick=${Edit}>Edit a row</button>
    <button id="add" onclick=${Add}>Add a row</button>
    <p id="count">${hits.len()} match</p>
    <table id="totals"><tbody>
      $for t in sums key "${t.cat}" {
        <tr><td>${t.cat}</td><td>${t.count}</td><td>${t.sum}</td></tr>
      }
    </tbody></table>
    <table id="top"><tbody>
      $for r in best key "${r.id}" {
        <tr><td>${r.id}</td><td>${r.name}</td><td>${r.value}</td></tr>
      }
    </tbody></table>
  </div>
}

pub fn main() -> browser.App[Model, Msg] with Dom = browser.program((Model { rows: [], query: "", edits: 0 }, []), update, view)
"##;

#[test]
fn a_derived_page_whose_lets_follow_changes_is_the_page_view_draws() {
    commutes("dashops", DASH_OPS);
}

/// The page of DASH_OPS with lets of more shapes: a filter of a filter
/// (a let's, and two in a row with no name), `filter(p).len()`, `any` and
/// `all`, `sum_by` and `sort_by(c).take(k)` of the state's list itself and
/// of a filter with no name; `map(f)`, named and not, and what is made of
/// it; and a message that takes a row out.
fn dash_shapes() -> String {
    let lets = r#"  let hits = m.rows.filter(fn(r: Row) -> Bool { r.name.contains(m.query) })
  let big = hits.filter(fn(r: Row) -> Bool { r.value > 5000 }).filter(fn(r: Row) -> Bool { r.cat < 7 })
  let small = m.rows.filter(fn(r: Row) -> Bool { r.value < 1000 }).len()
  let some_nine = hits.any(fn(r: Row) -> Bool { r.value > 9500 })
  let all_low = m.rows.all(fn(r: Row) -> Bool { r.value >= 300 })
  let counts: Array[Int] = m.rows.sum_by(10, fn(r: Row) -> Int { r.cat }, fn(r: Row) -> Int { 1 })
  let amounts: Array[Int] = hits.sum_by(10, fn(r: Row) -> Int { r.cat }, fn(r: Row) -> Int { r.value })
  let sums: Array[Total] = totals_of(counts, amounts)
  let best: Array[Row] = m.rows.filter(fn(r: Row) -> Bool { r.cat != 3 }).sort_by(by_value).take(7)
  let values = m.rows.map(fn(r: Row) -> Int { r.value })
  let high = values.filter(fn(v: Int) -> Bool { v > 8000 }).len()
  let tops: Array[Int] = hits.map(fn(r: Row) -> Int { r.value / 100 }).sort_by(fn(a: Int, b: Int) -> Int { b - a }).take(3)
"#;
    let ops = DASH_OPS;
    let start = ops.find("  let hits").unwrap();
    let end = ops.find("  <div>").unwrap();
    let out = format!("{}{lets}{}", &ops[..start], &ops[end..]);
    out.replace(
        r#"<p id="count">${hits.len()} match</p>"#,
        r#"<p id="count">${hits.len()} match, ${big.len()} big, ${small} small, ${if some_nine { "a nine" } else { "no nine" }}, ${if all_low { "all low" } else { "not all low" }}</p>
    <button id="drop" onclick=${Drop}>Drop a row</button>
    <p id="high">${high} high, ${values.len()} values</p>
    <p id="tops">
      $for v in tops {
        <i>${v}</i>
      }
    </p>"#,
    )
    .replace("  Add\n}", "  Add\n  Drop\n}")
    .replace(
        "  Add => {",
        "  Drop => {\n    let n = m.rows.len()\n    let gone = (m.edits * 13 + 5) % (n + 1)\n    (Model { rows: m.rows.filter(fn(r: Row) -> Bool { r.id != gone }), query: m.query, edits: m.edits + 1 }, [])\n  }\n  Add => {",
    )
}

#[test]
fn lets_of_more_shapes_follow_changes_and_are_the_page_view_draws() {
    let src = dash_shapes();
    let r = report("shapes", &src);
    for line in [
        "`big` (filter, kept as its count)",
        "`small` (filter, kept as its count)",
        "`some_nine` (any, kept as a count)",
        "`all_low` (all, kept as a count)",
        "`counts` (sum_by)",
        "`best` (sort_by, take)",
        "`values` (map, kept as its count)",
        "`high` (filter, kept as its count)",
        "`tops` (sort_by, take)",
        "Edit: `rows` followed by set(i) (O(change))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    commutes("shapes", &src);
}

/// `dash_shapes` with windows of sorted lists, as pages have them: one of
/// the state's list and one of a filter, whose start a message changes
/// alone (`Shift`) or with a row (`Edit`), and which may start below 0 or
/// past the end.
fn dash_windows() -> String {
    dash_shapes()
        .replace(
            "  let high = values.filter(fn(v: Int) -> Bool { v > 8000 }).len()\n",
            "  let high = values.filter(fn(v: Int) -> Bool { v > 8000 }).len()\n  let paged: Array[Row] = m.rows.sort_by(by_value).window(m.edits % 13 * 5, 5)\n  let found: Array[Row] = hits.sort_by(by_value).window(m.edits % 7 - 2, 4)\n  let near: Array[Row] = hits.window(m.edits % 9 - 1, 4)\n  let head: Array[Row] = m.rows.window(m.edits % 5, 2)\n",
        )
        .replace(
            r#"<p id="high">${high} high, ${values.len()} values</p>"#,
            r#"<p id="high">${high} high, ${values.len()} values</p>
    <button id="shift" onclick=${Shift}>Shift</button>
    <p id="paged">
      $for r in paged key "${r.id}" {
        <i>${r.id} ${r.value}</i>
      }
    </p>
    <p id="found">
      $for r in found {
        <i>${r.id}</i>
      }
    </p>
    <p id="near">
      $for r in near key "${r.id}" {
        <i>${r.id} ${r.value}</i>
      }
    </p>
    <p id="head">
      $for r in head {
        <i>${r.id}</i>
      }
    </p>"#,
        )
        .replace("  Drop\n}", "  Drop\n  Shift\n}")
        .replace(
            "  Drop => {",
            "  Shift => (Model { rows: m.rows, query: m.query, edits: m.edits + 1 }, [])\n  Drop => {",
        )
}

#[test]
fn a_window_of_a_sorted_list_follows_its_changes_and_its_start() {
    let src = dash_windows();
    let r = report("windows", &src);
    for line in [
        "`paged` (sort_by, window)",
        "`found` (sort_by, window)",
        "`near` (window of `hits`, taken from it kept with its places)",
        "`hits` (filter, kept with its places in runs of 64, which only windows read)",
        "`best` (sort_by, take)",
        "Shift: changes `edits`, which a window reads: it is taken again from the list kept, not worked out (O(rows shown + runs))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    let json = reported_json();
    for part in [
        r#"{"name": "paged", "worked_out": "by its changes", "as": "sort_by, window"}"#,
        r#"{"name": "found", "worked_out": "by its changes", "as": "sort_by, window"}"#,
        r#"{"name": "near", "worked_out": "by its changes", "as": "filter, window"}"#,
    ] {
        assert!(json.contains(part), "{part}\nnot in\n{json}");
    }
    // A window of the state's list reads only what it gives.
    assert!(!r.contains("`head` is worked out whole"), "{r}");
    commutes("windows", &src);
}

/// `dash_windows` with the sorted list a let of its own, which a window, a
/// `take` and the page's `len()` read.
fn dash_split() -> String {
    dash_windows()
        .replace(
            "  let paged: Array[Row] = m.rows.sort_by(by_value).window(m.edits % 13 * 5, 5)\n",
            "  let by_val: Array[Row] = m.rows.sort_by(by_value)\n  let paged: Array[Row] = by_val.window(m.edits % 13 * 5, 5)\n  let three: Array[Row] = by_val.take(3)\n",
        )
        .replace(
            r#"<button id="shift" onclick=${Shift}>Shift</button>"#,
            r#"<button id="shift" onclick=${Shift}>Shift</button>
    <p id="sorted">${by_val.len()} sorted, ${three.len()} first</p>
    <p id="three">
      $for r in three {
        <i>${r.id}</i>
      }
    </p>"#,
        )
}

#[test]
fn a_sorted_let_read_only_by_its_parts_is_not_made_whole() {
    let src = dash_split();
    let r = report("split", &src);
    for line in [
        "`paged` (sort_by, window)",
        "`three` (sort_by, take)",
        "Edit: `rows` followed by set(i) (O(change))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    assert!(!r.contains("`by_val` is worked out whole"), "{r}");
    commutes("split", &src);
    // A closure that names another value `by_val` keeps it as it is: worked
    // out whole, and right.
    let src = src.replace(
        "  let three: Array[Row]",
        "  let lens: Int = [[7, 8]].map(fn(by_val: Array[Int]) -> Int { by_val.len() }).len()\n  let three: Array[Row]",
    );
    let r = report("shadowed", &src);
    assert!(r.contains("`by_val` is worked out whole"), "{r}");
    commutes("shadowed", &src);
}

/// `dash_shapes` with a let that folds a followed list, and a part of the
/// page that goes over one: those are worked out whole, and the others
/// still follow.
fn dash_whole() -> String {
    dash_shapes()
        .replace(
            "  let high = values.filter(fn(v: Int) -> Bool { v > 8000 }).len()\n",
            "  let high = values.filter(fn(v: Int) -> Bool { v > 8000 }).len()\n  let spread: Int = big.fold(0, fn(a: Int, r: Row) -> Int { a + r.value % 7 })\n  let widest: Int = big.fold(0, fn(a: Int, r: Row) -> Int { if r.value > a { r.value } else { a } })\n  let least: Int = hits.fold(100000, fn(lo: Int, r: Row) -> Int { if lo <= r.value { lo } else { r.value } })\n  let odd: Int = big.fold(0, fn(a: Int, r: Row) -> Int { if r.value % 2 == 1 { a * 1 + 1 } else { a } })\n",
        )
        .replace(
            r#"<p id="high">${high} high, ${values.len()} values</p>"#,
            r#"<p id="high">${high} high, ${values.len()} values, spread ${spread}, widest ${widest}, least ${least}, odd ${odd}</p>
    <p id="first">
      $for r in big.take(3) {
        <i>${r.id}</i>
      }
    </p>"#,
        )
}

#[test]
fn a_let_that_reads_a_followed_list_whole_is_worked_out_whole_alone() {
    let src = dash_whole();
    let r = report("whole", &src);
    for line in [
        "`spread` (fold, a sum)",
        "`widest` (fold, a max)",
        "`least` (fold, a min)",
        "`odd` is worked out whole, O(n), for every message: `fold` reads `big` as a whole list",
        "the page reads `big` as a whole list",
        "`big` (filter, kept as its count)",
        "`counts` (sum_by)",
        "`tops` (sort_by, take)",
        "Edit: `rows` followed by set(i) (O(change)); `odd` worked out whole (O(n))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    // The same, as JSON beside the page.
    let json = reported_json();
    for part in [
        r#""derived": true"#,
        r#"{"name": "spread", "worked_out": "by its changes", "as": "fold, a sum"}"#,
        r#"{"name": "widest", "worked_out": "by its changes", "as": "fold, a max"}"#,
        r#"{"name": "least", "worked_out": "by its changes", "as": "fold, a min"}"#,
        r#"{"name": "odd", "worked_out": "whole", "cost": "O(n)", "why": "fold reads big as a whole list"}"#,
        r#"{"name": "big", "worked_out": "by its changes", "as": "filter"}"#,
        r#"{"name": "tops", "worked_out": "by its changes", "as": "sort_by, take"}"#,
        r#""page_reads_whole": ["big"]"#,
        r#"{"message": "Edit", "lets": "follow", "lists": [{"list": "rows", "by": "set(i)", "cost": "O(change)"}], "worked_out_whole": ["odd"]}"#,
        r#"{"message": "Query(..)", "lets": "whole", "why": "changes query, which the lets read"}"#,
    ] {
        assert!(json.contains(part), "{part}\nnot in\n{json}");
    }
    commutes("whole", &src);
}

/// `dash_shapes` with a filter of the state's list that `$for`s go
/// through, with a key and without: kept with its places, so that a row
/// set, which may come into it or go out of it, and a row added, are
/// found in it by place.
fn dash_places() -> String {
    dash_shapes()
        .replace(
            "  let high = values.filter(fn(v: Int) -> Bool { v > 8000 }).len()\n",
            "  let high = values.filter(fn(v: Int) -> Bool { v > 8000 }).len()\n  let cheap = m.rows.filter(fn(r: Row) -> Bool { r.value < 3000 })\n  let cheap_page: Array[Row] = cheap.window(m.edits % 6, 3)\n",
        )
        .replace(
            r#"<p id="high">${high} high, ${values.len()} values</p>"#,
            r#"<p id="high">${high} high, ${values.len()} values, ${cheap.len()} cheap</p>
    <table id="cheap"><tbody>
      $for r in cheap key "${r.id}" {
        <tr><td>${r.id}</td><td>${r.value}</td></tr>
      }
    </tbody></table>
    <p id="cheap-plain">
      $for r in cheap {
        <i>${r.value}</i>
      }
    </p>
    <p id="cheap-page">
      $for r in cheap_page {
        <i>${r.id}</i>
      }
    </p>"#,
        )
        // Two rows set at once: one may come in or go out while the other
        // stays and changes.
        .replace("  Drop\n}", "  Drop\n  Bump\n}")
        .replace(
            "  Drop => {",
            "  Bump => if m.rows.len() < 2 {\n    (m, [])\n  } else {\n    let i = (m.edits * 7) % (m.rows.len() - 1)\n    let (a, b) = (m.rows.at(i), m.rows.at(i + 1))\n    (Model { rows: m.rows.set(i, Row { id: a.id, name: a.name, cat: a.cat, value: (a.value + 211) % 10000 }).set(i + 1, Row { id: b.id, name: b.name, cat: b.cat, value: (b.value + 5003) % 10000 }), query: m.query, edits: m.edits + 1 }, [])\n  }\n  Drop => {",
        )
        .replace(
            r#"<button id="drop" onclick=${Drop}>Drop a row</button>"#,
            r#"<button id="drop" onclick=${Drop}>Drop a row</button>
    <button id="bump" onclick=${Bump}>Bump two rows</button>"#,
        )
        // (A row added has an id no other row has: a key is one element's.)
        .replace(
            "Row { id: n, name: \"added row ${n}\"",
            "Row { id: n + m.edits * 1000, name: \"added row ${n}\"",
        )
}

#[test]
fn a_filter_a_for_goes_through_is_followed_by_place() {
    let src = dash_places();
    let r = report("places", &src);
    for line in [
        "`cheap` (filter, kept with its places, which a `$for` or a window reads)",
        "`cheap_page` (window of `cheap`, taken from it kept with its places)",
        "`big` (filter, kept as its count)",
        "Edit: `rows` followed by set(i) (O(change))",
        "Bump: `rows` followed by set(i) (O(change))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    assert!(!r.contains("the page reads `cheap` as a whole list"), "{r}");
    let json = reported_json();
    let part = r#"{"name": "cheap", "worked_out": "by its changes", "as": "filter, kept with its places"}"#;
    assert!(json.contains(part), "{part}\nnot in\n{json}");
    commutes("places", &src);
}

/// `dash_shapes` with its sums and its best rows made by loops of the
/// program's own functions, as one would write them: a loop that only adds
/// (per group, and in all) is read as `sum_by` and a fold that adds, and
/// one that pushes the first k of a sorted list as `sort_by(c).take(k)`, so
/// they follow the rows; a loop that keeps a largest is not, and the build
/// says why.
#[test]
fn loops_of_the_programs_functions_are_read_as_operators() {
    let fns = r#"fn totals(rows: Array[Row]) -> Array[Total] {
  var count: Array[Int] = Array.filled(10, 0)
  var sum: Array[Int] = Array.filled(10, 0)
  var all = 0
  for r in rows {
    count = count.set(r.cat, count.at(r.cat) + 1)
    sum = sum.set(r.cat, sum.at(r.cat) + r.value)
    all = all + r.value
  }
  var out: Array[Total] = []
  for c in 0..10 {
    out = out.push(Total { cat: c, count: count.at(c), sum: sum.at(c) + all % 3 })
  }
  out
}

fn top(rows: Array[Row]) -> Array[Row] {
  let sorted = rows.sort_by(by_value)
  var out: Array[Row] = []
  for r in sorted {
    if out.len() < 7 {
      out = out.push(r)
    }
  }
  out
}

fn widest(rows: Array[Row]) -> Int {
  var w = 0
  for r in rows {
    if r.value > w {
      w = r.value
    }
  }
  w
}

fn view("#;
    let src = dash_shapes();
    let sums = "  let sums: Array[Total] = totals_of(counts, amounts)\n";
    let best_at = src.find("  let best: Array[Row] = ").unwrap();
    let best_end = best_at + src[best_at..].find('\n').unwrap() + 1;
    let src = format!(
        "{}  let best: Array[Row] = top(hits)\n  let wide: Int = widest(hits)\n{}",
        &src[..best_at],
        &src[best_end..]
    )
    .replace(sums, "  let sums: Array[Total] = totals(hits)\n")
    .replacen("fn view(", fns, 1)
    .replace(
        r#"<p id="high">${high} high, ${values.len()} values</p>"#,
        r#"<p id="high">${high} high, ${values.len()} values, widest ${wide}</p>"#,
    );
    assert!(src.contains("totals(hits)") && src.contains("top(hits)") && src.contains("${wide}"));
    let r = report("loops", &src);
    for line in [
        "`sums`'s `count` (sum_by), `sums`'s `sum` (sum_by), `sums`'s `all` (fold, a sum)",
        "`best` (sort_by, take)",
        "`widest`, which `wide` calls, changes in its loop something other than its sums, so it is not read as operators",
        "Edit: `rows` followed by set(i) (O(change)); `wide` worked out whole (O(n))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    commutes("loops", &src);
}

/// `dash_places` with a cell whose hole is text for some rows and an
/// element for others: a row whose value crosses the line has its cell
/// drawn again, while the cells beside it, of a `String` or an `Int`, are
/// always text.
#[test]
fn a_hole_that_is_text_or_an_element_is_drawn_again_when_it_turns() {
    let src = dash_places()
        .replace(
            "<tr><td>${r.id}</td><td>${r.value}</td></tr>",
            "<tr><td>${r.id}</td><td>${r.value}</td><td>${badge(r.value)}</td></tr>",
        )
        .replace(
            "fn by_value(",
            "fn badge(v: Int) -> html.Html[Msg] = if v > 1500 { <b>${v}</b> } else { html.Text(\"${v}\") }\n\nfn by_value(",
        );
    assert!(src.contains("badge(r.value)") && src.contains("fn badge"));
    commutes("turns", &src);
}

#[test]
fn a_derived_page_that_computes_in_view_is_the_page_view_draws() {
    commutes("dash", DASH);
}

#[test]
fn the_todo_example_derived_is_the_page_view_draws() {
    commutes("todo", include_str!("../examples/todo/main.ayu"));
}

/// The benchmark's table: `update` sets rows in a loop (each row then
/// changes alone), and swaps two (their keys move, so the loop compares).
#[test]
fn the_benchmark_table_derived_is_the_page_view_draws() {
    // Few rows, so that the buttons are clicked as often as the rows.
    let small = include_str!("../bench/frontend/derived/rows.ayu")
        .replace("build(t, 10000)", "build(t, 9)")
        .replace("build(t, 1000)", "build(t, 4)")
        .replace("i = i + 10", "i = i + 3")
        .replace("998", "4");
    commutes("jsfb", &small);
}

/// The todo example with its items deriving Eq: its `left` (a filter's
/// `len()`, with no type written) follows the items, from an `update` that
/// returns the state alone.
fn todo_eq() -> String {
    include_str!("../examples/todo/main.ayu").replace("struct Item {", "struct Item derives Eq {")
}

#[test]
fn the_todo_example_with_eq_follows_its_items_and_is_the_page_view_draws() {
    commutes("todo-eq", &todo_eq());
    let r = report("todo-eq", &todo_eq());
    for line in [
        "updates: view's lets `left` (filter, kept as its count) follow `items` by its changes",
        "updates: Add: `items` followed by push (O(change))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    let r = report("todo", include_str!("../examples/todo/main.ayu"));
    assert!(r.contains("`Item` does not derive Eq"), "{r}");
}

#[test]
fn the_counter_example_derived_is_the_page_view_draws() {
    // A state that is not a struct, and a page of std/html's functions.
    commutes("counter", include_str!("../examples/counter.ayu"));
}

#[test]
fn the_web_app_lesson_derived_is_the_page_view_draws() {
    commutes("lesson", include_str!("../tour/13-web-app.ayu"));
}

#[test]
fn the_dashboard_bench_derived_is_the_page_view_draws() {
    // The page bench/frontend measures, with fewer rows so that the page
    // drawn whole after every event stays quick.
    let src = include_str!("../bench/frontend/dash/dash.ayu").replace("load(100000)", "load(500)");
    assert!(src.contains("load(500)"));
    commutes("dash", &src);
}

/// Drives a page built with `--debug` (in `page/`) by clicks on the
/// elements of these ids (`#q=text` types the text in `q`), and prints, for
/// each, what the message cost: the DOM operations, then each operation of
/// `updates.json`'s `ops` as `name how n`, or `all why n` when everything was
/// worked out again.
const COSTS: &str = r#"
import { start } from "./page/ayu.js";
import { readFileSync } from "node:fs";
STUB
const page = new Node_("main");
await start(readFileSync(new URL("./page/app.wasm", import.meta.url)), page);
const ops = JSON.parse(readFileSync(new URL("./page/updates.json", import.meta.url), "utf8")).ops;
const find = (n, id) => n.attrs?.id === id ? n : n.childNodes.map((c) => find(c, id)).find(Boolean);
for (const step of process.argv.slice(2)) {
  const [id, text] = step.split("=");
  const n = find(page, id);
  if (text !== undefined) { n.value = text; n.fire("input"); } else n.fire("click");
  const r = page.__ayuCosts?.at(-1) ?? { costs: [], dom: 0, copied: 0 };
  const k = r.costs;
  const said = [];
  for (let i = 0; i < k.length; i += 3) said.push(k[i] < 0 ? `all ${k[i + 1]} ${k[i + 2]}` : `${ops[k[i]]} ${["follows", "whole", "again"][k[i + 1]]} ${k[i + 2]}`);
  console.log(`${step}: dom ${r.dom}; copied ${r.copied}; ${said.join("; ")}`);
}
"#;

/// What each step of `steps` cost the page of `src`, built with `--debug`,
/// as `COSTS` prints it: one line for each step.
fn costs(label: &str, src: &str, steps: &[&str]) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("ayu-costs-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("app.ayu"), src).unwrap();
    let page = dir.join("page");
    let (ok, _, err) = ayu_cli(&[
        "build",
        dir.join("app.ayu").to_str().unwrap(),
        "--target",
        "web",
        "--debug",
        "-o",
        page.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    // The stand-in for the DOM that `DRIVE` uses.
    let from = DRIVE.find("// A stand-in for the DOM").unwrap();
    let to = DRIVE.find("const plain = new Node_").unwrap();
    std::fs::write(
        dir.join("costs.mjs"),
        COSTS.replace("STUB", &DRIVE[from..to]),
    )
    .unwrap();
    let out = std::process::Command::new("node")
        .arg(dir.join("costs.mjs"))
        .args(steps)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
    said.lines().map(String::from).collect()
}

/// Whether each step's line says only operations over at most `most`
/// elements, none worked out whole: what one row's change may cost.
/// How many elements a step that `COSTS` printed copied.
fn copied(line: &str) -> usize {
    let at = line.find("; copied ").unwrap() + "; copied ".len();
    line[at..].split(';').next().unwrap().parse().unwrap()
}

fn bounded(lines: &[String], most: usize) -> Result<(), String> {
    for line in lines {
        let (_, rest) = line.split_once("; ").unwrap_or((line, ""));
        let (_, ops) = rest.split_once("; ").unwrap_or((rest, ""));
        for op in ops.split("; ").filter(|o| !o.is_empty()) {
            let words: Vec<&str> = op.split(' ').collect();
            let n: usize = words.last().unwrap().parse().unwrap();
            if words[0] == "all" || words[1] == "whole" || n > most {
                return Err(format!("{line}: `{op}` is more than a change's cost"));
            }
        }
    }
    Ok(())
}

#[test]
fn a_rows_change_costs_the_dashboard_only_the_change() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let src = include_str!("../bench/frontend/dash/dash.ayu").replace("load(100000)", "load(2000)");
    let steps = ["load", "edit", "edit", "add", "q=an", "edit", "add"];
    let said = costs("dash", &src, &steps);
    assert_eq!(said.len(), steps.len(), "{said:?}");
    // Loading and a query work everything out again, and say why.
    assert!(said[0].contains("; all 2 2000"), "{}", said[0]);
    assert!(said[4].contains("; all 1 2001"), "{}", said[4]);
    // A row edited or added: each operation goes over that row, old and
    // new, and one DOM operation or two change the page.
    let changes: Vec<String> = [1, 2, 3, 5, 6].iter().map(|&i| said[i].clone()).collect();
    bounded(&changes, 2).unwrap();
    // Nor are the rows copied to change them: only the small lists the
    // lets keep are (a sum for each category, a run of the sorted list),
    // but for the first change that reaches the 100 largest, which sorts
    // what matches (kept unsorted until a change needs it), once.
    let big: Vec<&String> = changes.iter().filter(|l| copied(l) > 64).collect();
    assert!(big.len() <= 1, "{big:?}");
    assert!(said[1].starts_with("edit: dom 1; copied "), "{}", said[1]);
    assert!(said[1].ends_with("; rows follows 2; hits follows 2; sums.count follows 2; sums.sum follows 2; sums again 0; best follows 2"), "{}", said[1]);
    // Loading copies nothing: the rows are made by pushes on a list held
    // once.
    assert!(
        said[0].starts_with("load: dom 22; copied 0;"),
        "{}",
        said[0]
    );

    // The same page reading the rows itself, not only through the lets:
    // it keeps a reference to them, so `update` copies them to set one,
    // which the build says and the costs show.
    let reads = src.replace(
        r#"<p id="count">${hits.len()} match</p>"#,
        r#"<p id="count">${hits.len()} match of ${m.rows.len()}</p>"#,
    );
    assert_ne!(reads, src);
    let r = report("dash-reads", &reads);
    assert!(r.contains("the page reads `rows` itself, so it keeps a reference to it: `update` copies it, O(n), to change it"), "{r}");
    assert!(reported_json().contains(r#""update_copies": ["rows"]"#));
    let said = costs("dash-reads", &reads, &["load", "edit"]);
    assert!(copied(&said[1]) >= 2000, "{}", said[1]);

    // The same page with a loop the compiler does not read as a sum: the
    // page is the same (a test above drives it), but an edit now works out
    // the whole list of hits, which the costs show.
    let loop_ = "    count = count.set(r.cat, count.at(r.cat) + 1)";
    assert!(src.contains(loop_));
    let unread = src.replace(
        loop_,
        "    if r.value >= 0 {\n      count = count.set(r.cat, count.at(r.cat) + 1)\n    }",
    );
    let said = costs("dash-unread", &unread, &["load", "edit"]);
    let err = bounded(&said[1..], 2).unwrap_err();
    assert!(err.contains("`hits.whole whole 2000`"), "{err}");
    commutes("dash-unread", &unread.replace("load(2000)", "load(500)"));
}

/// A counter of `std/html`'s `program`, whose update, `main` or a helper
/// may give commands or listen: `update` is what `Up` does, `main` what
/// follows `browser.program(..)`, and `extra` more functions of the program.
fn counter_with(update: &str, main: &str, extra: &str) -> String {
    format!(
        r#"import "std/browser"
import "std/html"
import "std/json"

struct M derives Eq, Show, Json {{
  n: Int
}}

enum Msg derives Eq, Show {{
  Up
  Tick
  Got(Int)
}}

{extra}

fn update(m: M, msg: Msg) -> (M, Array[browser.Cmd[Msg]]) = match msg {{
  Up => {update}
  Tick => (M {{ n: m.n + 2 }}, [])
  Got(k) => (M {{ n: k }}, [])
}}

fn view(m: M) -> html.Html[Msg] = <button onclick=${{Up}}>${{m.n}}</button>

pub fn main() -> browser.App[M, Msg] with Dom = browser.program((M {{ n: 0 }}, []), update, view){main}
"#
    )
}

/// The `ayu.js` a web build of `src` writes.
fn runtime_written(label: &str, src: &str) -> String {
    let dir = std::env::temp_dir().join(format!("ayu-lean-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("app.ayu"), src).unwrap();
    std::fs::create_dir(dir.join("cmds")).unwrap();
    std::fs::write(
        dir.join("cmds/cmds.ayu"),
        "import \"std/browser\"\npub fn later[M](msg: M) -> browser.Cmd[M] = browser.after(10, msg)\n",
    )
    .unwrap();
    let out = dir.join("out");
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args([
            "build",
            dir.join("app.ayu").to_str().unwrap(),
            "--target",
            "web",
            "-o",
        ])
        .arg(&out)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{label}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let js = std::fs::read_to_string(out.join("ayu.js")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    js
}

#[test]
fn an_app_that_gives_commands_or_listens_gets_the_whole_runtime() {
    // (`setInterval` is how the runtime listens to `browser.every`, and only
    // the whole runtime has it.)
    let up = "(M { n: m.n + 1 }, [])";
    let plain = runtime_written("plain", &counter_with(up, "", ""));
    assert!(
        !plain.contains("setInterval"),
        "an app of no commands gets the lean runtime"
    );
    let later = "fn later(msg: Msg) -> browser.Cmd[Msg] = browser.after(10, msg)";
    let listens = "fn listens(m: M) -> Array[browser.Sub[Msg]] = [browser.every(1000, Tick)]";
    for (label, update, main, extra) in [
        ("after", "(m, [browser.after(5, Tick)])", "", ""),
        ("helper", "(m, [later(Tick)])", "", later),
        (
            "request",
            "(m, [browser.request(\"r\").after(5, Tick)])",
            "",
            "",
        ),
        // A function that gives a command, though nothing calls it.
        ("unused", up, "", later),
        ("to_js", "(m, [browser.to_js(m.n)])", "", ""),
        (
            "download",
            "(m, [browser.download(\"n.txt\", \"text/plain\", \"1\".to_bytes())])",
            "",
            "",
        ),
        ("subs", up, ".subs(listens)", listens),
        ("js", up, ".js(fn(k: Int) -> Msg { Got(k) })", ""),
        ("reload", up, ".keep_on_reload()", ""),
    ] {
        let js = runtime_written(label, &counter_with(update, main, extra));
        assert!(
            js.contains("setInterval"),
            "{label}: the app was given the lean runtime"
        );
    }
    // What gives the command is in another package of the project.
    let apart = counter_with("(m, [cmds.later(Tick)])", "", "").replacen(
        "import \"std/html\"",
        "import \"cmds\"\nimport \"std/html\"",
        1,
    );
    assert!(apart.contains("import \"cmds\""));
    assert!(
        runtime_written("apart", &apart).contains("setInterval"),
        "a command made in another package: the app was given the lean runtime"
    );
}

/// Parts whose `view` works out lists before its markup: at the root, in a
/// part placed once, in one a `match` shows or not, and in each element of
/// a list; a list read by a `$for`, whole, sorted, by a window and by folds;
/// events that change one element, several, the ends, the order, or all.
const KEPT_PARTS: &str = r#"
import "std/browser"
import "std/html"
import "std/url"

struct Item derives Eq {
  id: Int
  name: String
  size: Int
  open: Bool
}

struct Shelf {
  items: Array[Item]
  query: String
  from: Int
  picked: Int
  next: Int
}

fn words() -> Array[String] = ["milk", "eggs", "tea", "green tea"]

fn made(id: Int) -> Item = Item { id: id, name: words().at(id % 4), size: (id * 37) % 11, open: id % 3 == 0 }

impl Shelf {
  fn with_items(self, items: Array[Item]) -> Shelf = Shelf { items: items, query: self.query, from: self.from, picked: self.picked, next: self.next }

  fn push(self) -> Shelf = Shelf { items: self.items.push(made(self.next)), query: self.query, from: self.from, picked: self.picked, next: self.next + 1 }

  fn put_first(self) -> Shelf = Shelf { items: [made(self.next)].concat(self.items), query: self.query, from: self.from, picked: self.picked, next: self.next + 1 }

  fn toggle(self, id: Int) -> Shelf = self.with_items(self.items.map(fn(i: Item) -> Item { if i.id == id { Item { id: i.id, name: i.name, size: i.size, open: !i.open } } else { i } }))

  fn grow(self) -> Shelf {
    var items = self.items
    var k = 0
    while k < items.len() {
      let i = items.at(k)
      items = items.set(k, Item { id: i.id, name: i.name, size: i.size + 1, open: i.open })
      k = k + 3
    }
    self.with_items(items)
  }

  fn drop(self, id: Int) -> Shelf = self.with_items(self.items.filter(fn(i: Item) -> Bool { i.id != id }))

  fn search(self, q: String) -> Shelf = Shelf { items: self.items, query: q, from: 0, picked: self.picked, next: self.next }

  fn on(self, by: Int) -> Shelf = Shelf { items: self.items, query: self.query, from: if self.from + by < 0 { 0 } else { self.from + by }, picked: self.picked, next: self.next }

  fn pick(self, id: Int) -> Shelf = Shelf { items: self.items, query: self.query, from: self.from, picked: id, next: self.next }

  fn view(self) -> html.Html[Shelf] {
    let hits: Array[Item] = self.items.filter(fn(i: Item) -> Bool { i.name.contains(self.query) })
    let open: Array[Item] = hits.filter(fn(i: Item) -> Bool { i.open })
    let total: Int = open.fold(0, fn(a: Int, i: Item) -> Int { a + i.size })
    let best: Array[Item] = hits.sort_by(fn(a: Item, b: Item) -> Int { if a.size != b.size { b.size - a.size } else { a.id - b.id } }).take(3)
    let page: Array[Item] = self.items.sort_by(fn(a: Item, b: Item) -> Int { a.size * 100 + a.id - b.size * 100 - b.id }).window(self.from, 2)
    let all_open: Bool = self.items.all(fn(i: Item) -> Bool { i.open })
    let title: String = "${self.query}: ${total}"
    <section>
      <h2>${title}</h2>
      <p>${hits.len()} of ${self.items.len()}, ${open.len()} open, ${if all_open { "all" } else { "not all" }}</p>
      <input oninput=${fn(q: String) -> Shelf { self.search(q) }} />
      <button onclick=${self.push()}>push</button>
      <button onclick=${self.put_first()}>put first</button>
      <button onclick=${self.with_items(self.items.reverse())}>reverse</button>
      <button onclick=${self.grow()}>grow</button>
      <button onclick=${self.on(1)}>on</button>
      <button onclick=${self.on(-1)}>back</button>
      <button onclick=${self.pick(hits.len())}>pick by count</button>
      <ul>
        $for i in hits key i.id {
          <li class=${if i.id == self.picked { Some("on") } else { None }}>
            <b>${i.name}</b><button onclick=${self.toggle(i.id)}>${i.size}</button>
            <button onclick=${self.drop(i.id)}>drop</button><button onclick=${self.pick(i.id)}>pick</button>
          </li>
        }
      </ul>
      <ol>
        $for i in best key i.id {
          <li>${i.id}: ${i.size}</li>
        }
      </ol>
      <p>${named(open)}</p>
      <ol>
        $for i in page {
          <li><button onclick=${self.drop(i.id)}>${i.name}</button></li>
        }
      </ol>
    </section>
  }
}

fn named(items: Array[Item]) -> String = items.map(fn(i: Item) -> String { i.name }).join(", ")

struct Home {
  first: Shelf
  second: Option[Shelf]
  more: Array[Shelf]
  clicks: Int
}

fn shelf(n: Int) -> Shelf = Shelf { items: [made(n), made(n + 1), made(n + 2)], query: "", from: 0, picked: 0, next: n + 3 }

impl Home {
  fn with_first(self, s: Shelf) -> Home = Home { first: s, second: self.second, more: self.more, clicks: self.clicks }

  fn with_second(self, s: Option[Shelf]) -> Home = Home { first: self.first, second: s, more: self.more, clicks: self.clicks }

  // (Each has a `picked` of its own, its key.)
  fn add(self) -> Home = Home { first: self.first, second: self.second, more: self.more.push(shelf(self.clicks).pick(self.clicks)), clicks: self.clicks + 1 }

  fn with_more(self, more: Array[Shelf]) -> Home = Home { first: self.first, second: self.second, more: more, clicks: self.clicks }
}

// Each element of a list works out its own.
fn card(s: Shelf) -> html.Html[Home] {
  let open: Array[Item] = s.items.filter(fn(i: Item) -> Bool { i.open })
  let text: String = "${s.next}: ${named(open)}"
  <p title=${text}>${open.len()} open<i>${text}</i></p>
}

fn second(h: Home) -> html.Html[Home] = match h.second {
  Some(s) => <div>${s.view()}</div>
  None => <i>none</i>
}

fn view(h: Home) -> html.Html[Home] {
  let items: Int = h.first.items.len() + h.more.len()
  let full: Array[Shelf] = h.more.filter(fn(s: Shelf) -> Bool { s.items.len() > 2 })
  <main>
    <p>${items} and ${full.len()} full, ${h.clicks}</p>
    <button onclick=${Home { first: h.first, second: h.second, more: h.more, clicks: h.clicks + 1 }}>count</button>
    <button onclick=${h.with_second(if h.second.is_some() { None } else { Some(shelf(40)) })}>second</button>
    <button onclick=${h.add()}>more</button>
    <button onclick=${h.with_more(h.more.reverse())}>turn</button>
    <button onclick=${h.with_more(h.more.take(1))}>fewer</button>
    ${h.first.view()}
    ${second(h)}
    <ul>
      $for s in h.more key s.picked {
        <li>${card(s)}<button onclick=${h.with_more(h.more.map(fn(x: Shelf) -> Shelf { if x.picked == s.picked { x.push() } else { x } }))}>put in</button></li>
      }
    </ul>
  </main>
}

fn opened(h: Home, _: url.Url) -> Home = h

pub fn main() -> browser.App[Home, Home] with Dom = browser.page_app(Home { first: shelf(1), second: None, more: [], clicks: 0 }, view, opened)
"#;

#[test]
fn what_parts_work_out_is_kept_and_is_the_page_view_draws() {
    commutes("kept-parts", KEPT_PARTS);
}

/// The benchmarks' pages as parts: an event gives the next value.
fn as_parts(src: &str, state: &str, first: &str) -> String {
    let main = src.find("pub fn main()").unwrap();
    format!(
        "{}fn opened(m: {state}, _: url.Url) -> {state} = m\n\npub fn main() -> browser.App[{state}, {state}] with Dom = browser.page_app({first}, view, opened)\n",
        &src[..main]
    )
    .replacen("import \"std/html\"", "import \"std/html\"\nimport \"std/url\"", 1)
    .replace("html.Html[Msg]", &format!("html.Html[{state}]"))
}

#[test]
fn the_dashboard_of_operators_as_parts_is_the_page_view_draws() {
    let mut src = as_parts(
        &include_str!("../bench/frontend/dashops/dash.ayu").replace("load(100000)", "load(300)"),
        "Model",
        "Model { rows: [], query: \"\", edits: 0 }",
    );
    for m in ["Load", "Edit", "Add"] {
        src = src.replace(
            &format!("onclick=${{{m}}}"),
            &format!("onclick=${{update(m, {m}).0}}"),
        );
    }
    src = src.replace(
        "oninput=${Query}",
        "oninput=${fn(q: String) -> Model { update(m, Query(q)).0 }}",
    );
    commutes("dashops-parts", &src);
}

/// Builds `app` with and without derived updates and drives both with the
/// same 400 random events.
fn commutes(label: &str, app_src: &str) {
    commutes_as(label, app_src, false);
}

/// The same; with `in_ayu`, the derived page's module is the one that the
/// compiler written in Ayu makes.
fn commutes_as(label: &str, app_src: &str, in_ayu: bool) {
    same_pages(label, app_src, in_ayu, true);
}

/// The same, of a page that is or is not `derived`.
fn same_pages(label: &str, app_src: &str, in_ayu: bool, derived: bool) {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-derived-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // The page as `view` draws it (`--vdom`), and with its compiled updates.
    for (name, flags) in [("plain", &["--vdom"][..]), ("derived", &[][..])] {
        let src = dir.join("src").join(name);
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("ayu.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
        )
        .unwrap();
        let app = src.join("app.ayu");
        std::fs::write(&app, app_src).unwrap();
        let out = dir.join(name);
        let mut args = vec!["build", app.to_str().unwrap(), "--target", "web"];
        args.extend_from_slice(flags);
        args.extend(["-o", out.to_str().unwrap()]);
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{err}");
    }
    if in_ayu {
        let module = derived_by_selfhost(label, app_src);
        wasmparser::validate(&module).expect("generated module must validate");
        std::fs::write(dir.join("derived/app.wasm"), module).unwrap();
    }
    std::fs::write(dir.join("drive.mjs"), DRIVE).unwrap();
    // As under a content security policy without 'unsafe-eval': no code is
    // made from text.
    let node = std::process::Command::new("node")
        .arg("--disallow-code-generation-from-strings")
        .arg(dir.join("drive.mjs"))
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&node.stdout);
    assert!(
        out.trim().starts_with(&format!("{derived} 400 ")),
        "{out}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sorted list kept as runs (`browser.Sorted`, what `sort_by(c).take(k)`
/// in view is followed as), changed 400 times by elements taken out, put
/// in (enough for runs to split) and replaced, some equal by the order to
/// others but not the same: always the list sort_by gives, or worked out
/// whole where only the list knows the order; and `top_k` is `take` of it.
const SORTED_RUNS: &str = r##"import "std/browser"
import "std/html"

// Elements ordered by their first number only: ones with the same first
// number and another second are equal by `cmp` but not `==`.
fn cmp(a: (Int, Int), b: (Int, Int)) -> Int = a.0 - b.0

pub fn main() with Stdio {
  var all: Array[(Int, Int)] = []
  var seed = 7
  for _ in 0..100 {
    seed = (seed * 1103515245 + 12345) % 2147483648
    all = all.push((seed % 500, 0))
  }
  var s = browser.s_lazy(all)
  var bad = 0
  var whole = 0
  for round in 0..400 {
    seed = (seed * 1103515245 + 12345) % 2147483648
    let i = seed % all.len()
    seed = (seed * 1103515245 + 12345) % 2147483648
    let x = seed % 500
    // Taken out, put in (many in a row, so that runs split), replaced;
    // now and then one equal by `cmp` to others but not the same.
    let tag = if round % 7 == 0 { round } else { 0 }
    let kind = round % 3
    let d: browser.Delta[(Int, Int)] = if kind == 0 && all.len() > 10 {
      browser.Delta { gone: [all.at(i)], came: [], whole: false }
    } else if kind == 1 || round < 200 {
      browser.Delta { gone: [], came: [(x, tag), (x, 0), (x / 2, 0)], whole: false }
    } else {
      browser.Delta { gone: [all.at(i)], came: [(x, tag)], whole: false }
    }
    var next: Array[(Int, Int)] = []
    var taken = false
    for y in all {
      if !taken && d.gone.len() > 0 && y == d.gone.at(0) {
        taken = true
      } else {
        next = next.push(y)
      }
    }
    for y in d.came {
      next = next.push(y)
    }
    all = next
    s = match browser.d_sorted(s, d, cmp) {
      Some(n) => n
      None => {
        whole = whole + 1
        browser.s_lazy(all)
      }
    }
    let shown = match s.pending {
      Some(_) => all.sort_by(cmp)
      None => browser.s_take(s, 100000)
    }
    if shown != all.sort_by(cmp) || browser.top_k(all, 50, cmp) != all.sort_by(cmp).take(50) {
      bad = bad + 1
    }
  }
  var runs = 0
  match browser.d_sorted(s, browser.d_same(all), cmp) {
    Some(n) => runs = n.runs.len()
    None => {}
  }
  print("${bad} wrong of 400, ${whole} worked out whole, ${runs} runs")
}
"##;

#[test]
fn sorted_runs_follow_their_changes() {
    let dir = std::env::temp_dir().join(format!("ayu-sorted-runs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("main.ayu");
    std::fs::write(&src, SORTED_RUNS).unwrap();
    let (ok, out, err) = ayu_cli(&["run", src.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(out.starts_with("0 wrong of 400"), "{out}");
    let num = |i: usize| -> usize {
        out.split(", ")
            .nth(i)
            .unwrap()
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    assert!(num(2) > 2, "no run split: {out}");
    assert!(num(1) < 300, "mostly worked out whole: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}

thread_local! {
    /// The `updates.json` of the last `report` on this thread.
    static REPORTED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The `updates.json` the last `report` wrote, checked to be JSON where
/// Node is installed.
fn reported_json() -> String {
    let json = REPORTED.with(|r| r.borrow().clone());
    assert!(!json.is_empty(), "no updates.json");
    if let Ok(out) = std::process::Command::new("node")
        .args(["-e", "JSON.parse(require('fs').readFileSync(0, 'utf8'))"])
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            use std::io::Write;
            c.stdin.take().unwrap().write_all(json.as_bytes())?;
            c.wait_with_output()
        })
    {
        assert!(
            out.status.success(),
            "not JSON: {}\n{json}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    json
}

/// What `ayu build` says of a derived page (its lines `updates: ...`).
fn report(label: &str, src: &str) -> String {
    report_with(label, src, &[])
}

/// The same for a program with `files` of its own packages beside it.
fn report_with(label: &str, src: &str, files: &[(&str, &str)]) -> String {
    let dir = std::env::temp_dir().join(format!("ayu-report-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("app.ayu"), src).unwrap();
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let out = dir.join("out");
    let (ok, _, err) = ayu_cli(&[
        "build",
        dir.join("app.ayu").to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    let json = std::fs::read_to_string(out.join("updates.json")).unwrap_or_default();
    REPORTED.with(|r| *r.borrow_mut() = json);
    let _ = std::fs::remove_dir_all(&dir);
    err.lines()
        .filter(|l| l.starts_with("updates: "))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_build_says_which_messages_the_lets_follow() {
    let r = report("dashops", DASH_OPS);
    for line in [
        "updates: view's lets `hits` (filter, kept as its count), `counts` (sum_by), `amounts` (sum_by), `best` (sort_by, take) follow `rows` by its changes",
        "updates: Load: `rows` is made anew: the lets are worked out again whole",
        "updates: Query(..): changes `query`, which the lets read: they are worked out again whole",
        "updates: Edit: `rows` followed by set(i) (O(change))",
        "updates: Add: `rows` followed by push (O(change))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    // `dash` gives `hits` to functions of its own, whose loops are a sum
    // per group and the first k of a sorted list: they are read as
    // `sum_by` and `sort_by(c).take(k)`, and follow too.
    let r = report("dash", DASH);
    let line = "view's lets `hits` (filter, kept as its count), `sums`'s `count` (sum_by), `sums`'s `sum` (sum_by), `best` (sort_by, take) follow `rows` by its changes";
    assert!(r.contains(line), "{line}\nnot in\n{r}");
}

#[test]
fn the_pages_bench_turns_pages_without_sorting_again() {
    // The page bench/frontend's `pages` measures: a page turn takes the
    // window from the sorted list, and a ship follows the list.
    let r = report("pages", include_str!("../bench/frontend/pages/pages.ayu"));
    for line in [
        "`latest` (sort_by, window)",
        "Next: changes `offset`, which a window reads",
        "Prev: changes `offset`, which a window reads",
        "Ship: `orders` followed by set(i) (O(change))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    assert!(!r.contains("worked out whole, O(n)"), "{r}");
}

/// Lets the build once lost or could not type: one whose type its value
/// does not decide (`html.text` leaves the message type open), and a map
/// whose function does not write what it returns.
const LET_TYPES: &str = r#"import "std/browser"
import "std/html"

struct Model derives Eq, Show {
  n: Int
  names: Array[String]
}

enum Msg derives Eq, Show {
  Add
  Short
}

fn update(m: Model, msg: Msg) -> Model = match msg {
  Add => Model { n: m.n + 1, names: m.names.push("name ${m.n}") }
  Short => Model { n: m.n + 1, names: m.names.push("") }
}

fn view(m: Model) -> html.Html[Msg] {
  let hello: html.Html[Msg] = html.text("hello")
  let named = m.names.filter(fn(s: String) -> Bool { s.len() > 0 })
  let sizes = m.names.map(fn(s) { s.len() * 2 })
  <div>
    <p>${hello} ${named.len()}</p>
    <ul>
      $for s in sizes {
        <li>${s}</li>
      }
    </ul>
    <button onclick=${Add}>Add</button>
    <button onclick=${Short}>Short</button>
  </div>
}

pub fn main() -> browser.App[Model, Msg] with Dom = browser.app(Model { n: 0, names: [] }, update, view)
"#;

/// A let keeps the type written on it, a list of strings follows its
/// changes (a built-in type compares, as a struct that derives Eq does),
/// and so does a map whose function's body says what it makes.
#[test]
fn lets_keep_their_types_and_follow_without_written_ones() {
    let r = report("lettypes", LET_TYPES);
    for line in [
        "updates: view's lets `named` (filter, kept as its count), `sizes` (map, kept as its count) follow `names` by its changes",
        "updates: Add: `names` followed by push (O(change))",
    ] {
        assert!(r.contains(line), "{line}\nnot in\n{r}");
    }
    commutes("lettypes", LET_TYPES);
}

/// A page of no shape that is derived, and some of its edges.
fn edges() -> Vec<(&'static str, String)> {
    let of = |from: &str, to: &str| {
        assert!(APP.contains(from), "{from}");
        APP.replace(from, to)
    };
    vec![
        (
            "statement",
            of(
                "fn view(m: Model) -> html.Html[Msg] =",
                "fn shown(m: Model) -> html.Html[Msg] = html.text(\"a\")\n\nfn view(m: Model) -> html.Html[Msg] = shown(m)\n\nfn other(m: Model) -> html.Html[Msg] =",
            ),
        ),
        (
            "guarded",
            DASH_OPS.replace(
                "  Add => {",
                "  Add if m.edits > 100 => (m, [])\n  Add => {",
            ),
        ),
        (
            "untyped",
            DASH_OPS
                .replace("  let counts: Array[Int] = ", "  let counts = ")
                .replace("  let best: Array[Row] = ", "  let best = "),
        ),
        (
            "no-eq",
            DASH_OPS.replace("derives Eq, Show", "derives Show"),
        ),
    ]
}

/// The compiler written in Ayu (`selfhost/updates`) derives each page here
/// as this one does: the same program, the same lines said of it, and the
/// same `updates.json`.
#[test]
fn the_compiler_in_ayu_derives_the_same_pages() {
    let file = |path: &str| std::fs::read_to_string(path).unwrap();
    let mut pages = vec![
        ("rows", APP.to_string()),
        ("form", FORM.to_string()),
        ("form-pii", form_pii()),
        ("sent", SENT.to_string()),
        ("sent-pii", sent_pii()),
        ("links", links()),
        ("link-fns", LINK_FNS.to_string()),
        ("charts", charts()),
        ("parts", parts()),
        ("dash", DASH.to_string()),
        ("dashops", DASH_OPS.to_string()),
        ("shapes", dash_shapes()),
        ("windows", dash_windows()),
        ("split", dash_split()),
        ("whole", dash_whole()),
        ("places", dash_places()),
        ("todo-eq", todo_eq()),
        ("lettypes", LET_TYPES.to_string()),
        ("todo", file("examples/todo/main.ayu")),
        ("counter", file("examples/counter.ayu")),
        ("pages", file("examples/pages.ayu")),
        ("genui", file("examples/genui.ayu")),
        ("lesson", file("tour/13-web-app.ayu")),
    ];
    for bench in [
        "dash/dash",
        "dashfast/dash",
        "dashops/dash",
        "derived/rows",
        "rows/rows",
        "orders/orders",
        "pages/pages",
    ] {
        pages.push((bench, file(&format!("bench/frontend/{bench}.ayu"))));
    }
    pages.extend(edges());
    pages.extend(given_buttons());
    let dir = std::env::temp_dir().join(format!("ayu-pages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<String> = pages
        .iter()
        .map(|(name, src)| {
            let path = dir.join(format!("{}.ayu", name.replace('/', "-")));
            std::fs::write(&path, src).unwrap();
            path.to_str().unwrap().to_string()
        })
        .collect();
    // (No other test here compiles in this process.)
    ayu::updates::derive_pages(true);
    let mut differ = Vec::new();
    let mut derived = 0;
    for (stage, counts) in [("page", false), ("counting_page", true)] {
        ayu::updates::count_costs(counts);
        let mut args = vec!["run", "selfhost/typeck", "--", stage];
        args.extend(files.iter().map(String::as_str));
        let (ok, out, err) = ayu_cli(&args);
        assert!(ok, "{err}");
        // (Each file's part starts with a line `== path`.)
        let head = format!("== {}", dir.display());
        let mut ours = out.split(&head).skip(1);
        for path in &files {
            let got = ours.next().unwrap_or("").split_once('\n').unwrap().1;
            // (On the compiler's own stack, as `ayu build` checks a program.)
            let (program, json) = ayu::on_compiler_stack(|| {
                let program =
                    ayu::package::load(std::path::Path::new(path), &mut Vec::new()).unwrap();
                (program, ayu::updates::last_report().unwrap())
            });
            derived += usize::from(json.contains("\"derived\": true"));
            let want = format!("{}{json}", tree::dump_program(&program));
            // What is said of it is compared with what `ayu build` prints.
            let mine: Vec<&str> = got
                .lines()
                .filter(|l| !l.starts_with("updates: "))
                .collect();
            let theirs: Vec<&str> = want.lines().collect();
            if let Some(n) =
                (0..mine.len().max(theirs.len())).find(|n| mine.get(*n) != theirs.get(*n))
            {
                let at = |xs: &[&str]| xs.get(n).map_or("(end)".to_string(), |l| l.to_string());
                let (m, t) = (at(&mine), at(&theirs));
                let same = m.bytes().zip(t.bytes()).take_while(|(a, b)| a == b).count();
                let around = |s: &str| {
                    String::from_utf8_lossy(
                        &s.as_bytes()[same.saturating_sub(200)..s.len().min(same + 200)],
                    )
                    .into_owned()
                };
                differ.push(format!(
                    "{stage} {path}: line {n}:\n  rust: {}\n  ayu:  {}",
                    around(&t),
                    around(&m)
                ));
            }
            if !counts
                && (path.ends_with("whole.ayu")
                    || path.ends_with("places.ayu")
                    || path.ends_with("statement.ayu"))
            {
                let said: Vec<&str> = got.lines().filter(|l| l.starts_with("updates: ")).collect();
                let label = path.rsplit('/').next().unwrap();
                let src = std::fs::read_to_string(path).unwrap();
                let theirs = report(label, &src);
                if said.join(
                    "
",
                ) != theirs
                {
                    differ.push(format!(
                        "{path}: said:
  rust: {theirs}
  ayu:  {}",
                        said.join(
                            "
"
                        )
                    ));
                }
            }
        }
    }
    ayu::updates::derive_pages(false);
    ayu::updates::count_costs(false);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        differ.is_empty(),
        "{} differ:\n{}",
        differ.len(),
        differ.join("\n")
    );
    assert!(derived >= 2 * 20, "{derived} derived");
}

/// And the modules it makes of them run: the page each draws is the one
/// `view` draws, after every event.
#[test]
fn pages_built_by_the_compiler_in_ayu_are_the_pages_view_draws() {
    for (label, src) in [
        ("ayu-rows", APP.to_string()),
        ("ayu-form", FORM.to_string()),
        ("ayu-form-pii", form_pii()),
        ("ayu-charts", charts()),
        ("ayu-windows", dash_windows()),
        ("ayu-whole", dash_whole()),
        ("ayu-places", dash_places()),
        (
            "ayu-todo",
            include_str!("../examples/todo/main.ayu").to_string(),
        ),
    ] {
        commutes_as(label, &src, true);
    }
}

/// Those it builds mark personal data too, and no others; also where the
/// element is in a program that is no page.
#[test]
fn pages_built_by_the_compiler_in_ayu_mark_personal_data() {
    for (name, src, marks) in [
        ("pii", form_pii(), true),
        ("no-pii", FORM.to_string(), false),
        ("sent-pii", sent_pii(), true),
        ("sent", SENT.to_string(), false),
    ] {
        for module in [derived_by_selfhost(name, &src), by_selfhost(name, &src)] {
            assert_eq!(module.windows(8).any(|w| w == b"data-pii"), marks, "{name}");
        }
    }
}

/// Lists a `$for` goes through besides the state's own: what a function
/// gives, a list written out, an element's list, a list with something put
/// to it. The code made for a loop names its element's type.
const LISTS: &str = r#"
import "std/browser"
import "std/html"

struct Card { id: Int, title: String }

struct Col { id: Int, cards: Array[Card] }

struct Model { n: Int, cols: Array[Col], pick: Option[Array[Int]] }

enum Msg { More, Drop, Pick(Int), Swap }

fn card(id: Int) -> Card = Card { id: id, title: "card ${id % 3}" }

fn col(n: Int) -> Col = Col { id: n, cards: Array.filled(n % 3, 0).enumerate().map(fn(p: (Int, Int)) -> Card { card(p.0) }) }

fn next(m: Model) -> Array[Col] = if m.cols.len() < 4 { m.cols.push(col(m.n)) } else { m.cols.map(fn(c: Col) -> Col { Col { id: c.id, cards: c.cards.push(card(m.n + 100)).take(3) } }) }

fn update(m: Model, msg: Msg) -> (Model, Array[browser.Cmd[Msg]]) = match msg {
  More => (Model { n: m.n + 1, cols: next(m), pick: m.pick }, [])
  Drop => (Model { n: m.n + 1, cols: m.cols.take(2), pick: None }, [])
  Pick(i) => (Model { n: m.n, cols: m.cols, pick: Some([i, m.n + 100]) }, [])
  Swap => (Model { n: m.n, cols: m.cols.reverse(), pick: m.pick }, [])
}

fn sizes() -> Array[Int] = [5, 10, 15]

fn pairs(m: Model) -> Array[(Int, String)] = [(1, "one"), (m.n + 2, "more")]

fn big(m: Model) -> Array[Col] = m.cols.filter(fn(c: Col) -> Bool { c.cards.len() > 1 })

fn view(m: Model) -> html.Html[Msg] {
  let seen = big(m)
  <div>
    <button onclick=${More}>more</button>
    <button onclick=${Drop}>drop</button>
    <button onclick=${Swap}>swap</button>
    <p>$for s in sizes() key s {<button onclick=${Pick(s)}>${s} of ${m.n}</button>}</p>
    <p>$for s in ["a", "b"] key s {<i>${s}${m.n}</i>}</p>
    <p>$for (k, name) in pairs(m) key k {<i id=${name}>${k + 1}</i>}</p>
    <p>$for x in m.pick.unwrap_or([]) key x {<b>${x + 1}</b>}</p>
    <p>$for s in sizes().concat([m.n + 100]) key s {<i>${s}</i>}</p>
    <p>$for c in seen key c.id {<i>${c.cards.len()}</i>}</p>
    <div>$for c in m.cols key c.id {<ul>$for k in c.cards key k.id {<li><button onclick=${Pick(k.id)}>${c.id} ${k.title} ${m.n}</button></li>}</ul>}</div>
    <div>$for (i, c) in m.cols.enumerate() key c.id {<ol>$for k in c.cards key k.id {<li>${i} ${k.title}</li>}</ol>}</div>
  </div>
}

pub fn main() -> browser.App[Model, Msg] with Dom =
  browser.program((Model { n: 0, cols: [], pick: None }, []), update, view)
"#;

#[test]
fn a_list_the_state_does_not_hold_is_gone_through_as_view_draws_it() {
    commutes("lists", LISTS);
}

/// A list whose element type is not seen: the page is drawn by `view` as
/// before, and the build says why, rather than failing on code the program
/// does not hold.
#[test]
fn a_list_of_a_type_not_seen_is_drawn_by_view() {
    let dir = std::env::temp_dir().join(format!("ayu-unseen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    let src = LISTS
        .replace(
            "fn sizes()",
            "fn same[T](xs: Array[T]) -> Array[T] = xs\n\nfn sizes()",
        )
        .replace("in sizes() key", "in same(sizes()) key");
    assert!(src.contains("in same(sizes()) key"));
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
    assert!(
        ok && err.contains("not derived")
            && err.contains("a $for over a list whose element type is not seen here"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page of parts (`browser.page_app`, SPEC §10.8): a part with a value of
/// its own placed in a field, a form, a keyed list, a `$match` and an `$if`.
/// The compiler writes each function's code to draw and change it; after
/// every event the page is the one `view` draws.
const PARTS_PAGE: &str = r#"import "std/browser"
import "std/html"
import "std/url"

struct Dialog derives With { is_open: Bool }

impl Dialog {
  fn new() -> Dialog = Dialog { is_open: false }

  fn open(self) -> Dialog = self.with_is_open(true)

  fn close(self) -> Dialog = self.with_is_open(false)

  fn view(self, title: String) -> html.Html[Dialog] =
    <div>
      $if self.is_open {
        <section aria-label=${title}>
          <p>${title}</p>
          <button onclick=${self.close()}>close</button>
        </section>
      }
      <button onclick=${self.open()}>open ${title}</button>
    </div>
}

struct Row derives With { id: Int, label: String, done: Bool }

// A value that may be here yet, drawn by the page that is given it.
enum Here[T] { Yet, Got(T) }

impl[T] Here[T] {
  fn view[M](self, show: fn(T) -> html.Html[M]) -> html.Html[M] = match self {
    Got(x) => show(x)
    Yet => <p>loading</p>
  }
}

fn even(n: Int) -> Here[Int] = if n % 2 == 0 { Got(n) } else { Yet }

enum Tab { Rows, Draft(String), Empty }

struct Page derives With {
  rows: Array[Row]
  next: Int
  tab: Tab
  confirm: Dialog
}

fn added(p: Page) -> Page =
  p.with_rows(p.rows.concat([Row { id: p.next, label: "row ${p.next}", done: false }])).with_next(p.next + 1)

fn dropped(p: Page, id: Int) -> Page = p.with_rows(p.rows.filter(fn(r: Row) { r.id != id }))

fn flipped(p: Page, id: Int) -> Page =
  p.with_rows(p.rows.map(fn(r: Row) { if r.id == id { r.with_done(!r.done) } else { r } }))

fn row(p: Page, r: Row) -> html.Html[Page] =
  <li>
    <span>${r.label}</span>
    $if r.done { <b>done</b> }
    <button onclick=${flipped(p, r.id)}>flip</button>
    <button onclick=${dropped(p, r.id)}>drop</button>
  </li>

fn tab(p: Page) -> html.Html[Page] = match p.tab {
  Rows => <ul>$for r in p.rows key r.id {${row(p, r)}}</ul>
  Draft(text) =>
    <p>
      <input value=${text} oninput=${fn(s: String) -> Page { p.with_tab(Draft(s)) }}/>
      <span>${text.len()}</span>
    </p>
  Empty => <p>nothing</p>
}

fn view(p: Page) -> html.Html[Page] =
  <div>
    <button onclick=${added(p)}>add</button>
    <button onclick=${p.with_tab(Rows)}>rows</button>
    <button onclick=${p.with_tab(Draft(""))}>draft</button>
    <button onclick=${p.with_tab(Empty)}>empty</button>
    <p>${p.rows.len()} rows, next ${p.next}</p>
    ${p.confirm.view("Throw away?")}
    ${even(p.next).view(fn(n: Int) { <button onclick=${p.with_next(n + 1)}>${n} is even</button> })}
    ${tab(p)}
  </div>

fn opened(p: Page, _: url.Url) -> Page with Dom = p

pub fn main() -> browser.App[Page, Page] with Dom =
  browser.page_app(Page { rows: [], next: 1, tab: Rows, confirm: Dialog.new() }, view, opened)
"#;

#[test]
fn a_page_of_parts_is_the_page_view_draws_after_every_event() {
    assert_eq!(
        report("own-parts", PARTS_PAGE),
        "updates: the page is updated by its parts' own code"
    );
    commutes("own-parts", PARTS_PAGE);
}

/// A page given to a part that is worked out, not written where it is
/// given: the compiler cannot write code for it, so the page is drawn by
/// `view` for every change, and the build says why.
#[test]
fn a_page_of_parts_given_a_worked_out_page_is_drawn_by_view() {
    let src = PARTS_PAGE.replace(
        "${even(p.next).view(fn(n: Int) {",
        "${even(p.next).view(if p.next > 3 { fn(n: Int) -> html.Html[Page] { <b>${n}</b> } } else { fn(n: Int) {",
    );
    let src = src.replace("${n} is even</button> })}", "${n} is even</button> } })}");
    assert!(src.contains("is even</button> } })}"));
    assert_eq!(
        report("own-parts-out", &src),
        "updates: the page of parts is drawn by `view` for every change: a function that gives a page, worked out"
    );
    same_pages("own-parts-out", &src, false, false);
}
