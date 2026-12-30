// What a page keeps in the browser, hands to the clipboard and shows as its
// title (SPEC §10.4): `tests/data/page_kept.ayu` has what a trial and the
// server's drawing see; here is what the runtime does in a browser that refuses
// too, and what `[web]` in `ayu.toml` makes of the page around the app.
mod common;
use common::*;
use std::path::{Path, PathBuf};

fn fresh(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-web-kept-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_trial_keeps_copies_and_has_a_title() {
    let (ok, out, err) = ayu_cli(&["test", "tests/data/page_kept.ayu"]);
    assert!(ok && out.contains("9 passed"), "{out}{err}");
}

const APP: &str = r#"
import "std/browser"
import "std/html"

struct Page derives With { said: String, count: Int, titled: Bool }

impl Page {
  fn read(self) -> Page with Dom = self.with(said: match browser.local_storage().get_item("theme") {
    Some(t) => "[${t}]"
    None => "none"
  })

  fn write(self) -> Page with Dom {
    browser.local_storage().set_item("theme", "a b\n鮎")
    self
  }

  fn empty(self) -> Page with Dom {
    browser.local_storage().set_item("theme", "")
    self
  }

  fn forget(self) -> Page with Dom {
    browser.local_storage().remove_item("theme")
    self
  }

  fn copy(self) -> Page with Dom {
    browser.navigator().clipboard().write_text("one two\n三", Page.copied)
    self
  }

  fn copied(self, ok: Bool) -> Page = self.with(said: if ok { "copied" } else { "not copied" })

  fn view(self) -> html.Html[Page] =
    <main>
      <svg><title>A drawing</title></svg>
      $if titled { <title>Count ${count}</title> }
      <button id="read" onclick=${read()}>r</button>
      <button id="write" onclick=${write()}>w</button>
      <button id="empty" onclick=${empty()}>e</button>
      <button id="forget" onclick=${forget()}>f</button>
      <button id="copy" onclick=${copy()}>c</button>
      <button id="count" onclick=${self.with(count: count + 1)}>+</button>
      <button id="title" onclick=${self.with(titled: !titled)}>t</button>
      <p>${said}</p>
    </main>
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page { said: "", count: 0, titled: false }, Page.view, fn(p, _) { p })
"#;

const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const SVG = "http://www.w3.org/2000/svg";
class El {
  constructor(tag, data, ns) { this.localName = tag; this.namespaceURI = ns ?? "http://www.w3.org/1999/xhtml"; this.data = data; this.childNodes = []; this.parentNode = null; this.listeners = {}; this.attrs = {}; }
  get tagName() { return this.localName?.toUpperCase(); }
  get ownerDocument() { return doc; }
  get firstChild() { return this.childNodes[0] ?? null; }
  get nextSibling() { const s = this.parentNode?.childNodes; return s ? s[s.indexOf(this) + 1] ?? null : null; }
  appendChild(c) { return this.insertBefore(c, null); }
  insertBefore(c, ref) {
    if (c.parentNode) c.parentNode.removeChild(c);
    this.childNodes.splice(ref ? this.childNodes.indexOf(ref) : this.childNodes.length, 0, c);
    c.parentNode = this;
    return c;
  }
  removeChild(c) { this.childNodes.splice(this.childNodes.indexOf(c), 1); c.parentNode = null; return c; }
  replaceChild(c, old) { this.insertBefore(c, old); return this.removeChild(old); }
  replaceWith(c) { this.parentNode.replaceChild(c, this); }
  remove() { this.parentNode.removeChild(this); }
  get textContent() { return this.localName === undefined ? this.data : this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(t) { for (const c of [...this.childNodes]) this.removeChild(c); if (t) this.appendChild(new El(undefined, t)); }
  cloneNode(deep) {
    const c = new El(this.localName, this.data, this.namespaceURI);
    c.attrs = { ...this.attrs };
    if (deep) for (const k of this.childNodes) c.appendChild(k.cloneNode(true));
    return c;
  }
  setAttribute(name, value) { this.attrs[name] = value; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(kind, f) { (this.listeners[kind] ??= []).push(f); }
  getElementsByTagName(tag) { return this.childNodes.flatMap((c) => [...(c.localName === tag ? [c] : []), ...c.getElementsByTagName(tag)]); }
  click() {
    const e = { type: "click", target: this, preventDefault() {} };
    for (let n = this; n; n = n.parentNode) for (const f of n.listeners.click ?? []) f(e);
  }
}
let drawn;
let titleSets = 0;
let title = "Rods";
const kept = new Map();
const store = {
  getItem: (k) => kept.get(k) ?? null,
  setItem: (k, v) => { kept.set(k, v); },
  removeItem: (k) => { kept.delete(k); },
};
const doc = {
  createElement: (t) => new El(t),
  createElementNS: (ns, t) => new El(t, undefined, ns),
  createTextNode: (t) => new El(undefined, t),
  addEventListener() {}, removeEventListener() {},
  get title() { return title; },
  set title(t) { title = t; titleSets++; },
  head: { querySelector: () => ({ dataset: drawn === undefined ? {} : { page: drawn } }) },
};
const window = {
  location: { href: "http://localhost/", origin: "http://localhost" },
  history: { pushState() {}, replaceState() {} },
  addEventListener() {}, removeEventListener() {},
  document: doc,
  localStorage: store,
};
doc.defaultView = window;
globalThis.window = window;
globalThis.document = doc;
console.warn = (m) => console.log(`warned: ${m}`);
const wasm = readFileSync(new URL("./app.wasm", import.meta.url));
const page = async () => {
  const root = new El("div");
  await start(wasm, root, { onFailure: (e) => console.log(`failed: ${e}`) });
  const byId = (n, id) => (n.attrs.id === id ? n : n.childNodes.map((c) => byId(c, id)).find((x) => x));
  return {
    click: async (id) => { byId(root, id).click(); await new Promise((r) => setTimeout(r, 2)); },
    said: () => JSON.stringify(root.getElementsByTagName("p")[0].textContent),
  };
};
const p = await page();
for (const step of ["read", "write", "read", "empty", "read", "forget", "read"]) {
  await p.click(step);
  if (step === "read") console.log(p.said());
}
// A browser that refuses its storage: no room left, then none at all.
store.setItem = () => { throw new Error("QuotaExceededError"); };
await p.click("write");
Object.defineProperty(window, "localStorage", { get() { throw new Error("SecurityError"); }, configurable: true });
await p.click("read");
console.log(p.said());
// The clipboard: none, one that refuses, one that takes it.
await p.click("copy");
console.log(p.said());
window.navigator = { clipboard: { writeText: async () => { throw new Error("NotAllowedError"); } } };
await p.click("copy");
console.log(p.said());
window.navigator = { clipboard: { writeText: async (t) => console.log(`copies ${JSON.stringify(t)}`) } };
await p.click("copy");
console.log(p.said());
// The title: the page's, the app's as it changes, the page's again; set only
// when it differs, and never a drawing's.
console.log(title, titleSets);
for (const step of ["title", "count", "read", "title"]) { await p.click(step); console.log(title, titleSets); }
// A page whose head has the title the server drew says its own beside it.
title = "Count 0"; drawn = "Rods";
const q = await page();
console.log(title);
"#;

#[test]
fn a_browser_that_refuses_stops_nothing() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the page");
        return;
    }
    let dir = fresh("page");
    let app = dir.join("app.ayu");
    std::fs::write(&app, APP).unwrap();
    let out = dir.join("web");
    let (ok, _, err) = build(&app, &out);
    assert!(ok, "{err}");
    std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
    let ran = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout)
            .lines()
            .collect::<Vec<_>>(),
        [
            "\"none\"",
            "\"[a b\\n鮎]\"",
            "\"[]\"",
            "\"none\"",
            "warned: browser.local_storage: QuotaExceededError",
            "warned: browser.local_storage: SecurityError",
            "\"none\"",
            "warned: navigator.clipboard: this page has none: it takes HTTPS, or localhost",
            "\"not copied\"",
            "warned: navigator.clipboard: NotAllowedError",
            "\"not copied\"",
            "copies \"one two\\n三\"",
            "\"copied\"",
            "Rods 0",
            "Count 0 1",
            "Count 1 2",
            "warned: browser.local_storage: SecurityError",
            "Count 1 2",
            "Rods 3",
            "Rods",
        ],
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the clipboard answers comes back to the part that asked, like a
/// server's answer: with no way back it does not compile.
#[test]
fn a_copy_with_no_way_back_does_not_compile() {
    let dir = fresh("way");
    let app = dir.join("app.ayu");
    std::fs::write(
        &app,
        r#"import "std/browser"
import "std/html"

struct Link derives With { note: String }

impl Link {
  fn copied(self, _ok: Bool) -> Link = self
}

struct Page derives With { link: Link }

impl Page {
  fn copy(self) -> Page with Dom {
    browser.navigator().clipboard().write_text("x", Link.copied)
    self
  }

  fn view(self) -> html.Html[Page] = <button onclick=${copy()}>Copy</button>
}
"#,
    )
    .unwrap();
    let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
    assert!(
        !ok && err.contains(
            "'write_text' comes back later to the Link it gives: here, where a Page is given, it has no way back"
        ),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------- [web]

fn build(app: &Path, out: &Path) -> (bool, String, String) {
    ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ])
}

/// A project with `web` in its `ayu.toml` and a page in `page/`.
fn project(name: &str, web: &str) -> PathBuf {
    let dir = fresh(name);
    std::fs::create_dir_all(dir.join("page")).unwrap();
    std::fs::write(
        dir.join("page/main.ayu"),
        "import \"std/browser\"\nimport \"std/html\"\n\npub fn main() -> browser.App[Int] with Dom = browser.page_app(0, fn(n: Int) -> html.Html[Int] { <p>${n}</p> }, fn(n, _) { n })\n",
    )
    .unwrap();
    with_web(&dir, web);
    dir
}

fn with_web(dir: &Path, web: &str) {
    std::fs::write(
        dir.join("ayu.toml"),
        format!("[package]\nname = \"rods\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n{web}"),
    )
    .unwrap();
}

#[test]
fn a_project_says_what_is_around_its_app() {
    let dir = project(
        "site",
        "[web]\ntitle = \"釣り竿DB & <co>\" # its name\nlang = \"ja\"\nstyle = \"look/style.css\"\nfiles = \"public\"\n\n[tasks]\ntitle = \"not this\"\n",
    );
    for (path, text) in [
        ("look/style.css", "p { color: teal }"),
        ("public/favicon.ico", "icon"),
        ("public/img/a b.png", "picture"),
        ("public/.well-known/security.txt", "who to tell"),
        ("public/.env", "not for anyone"),
        ("public/.git/config", "nor this"),
    ] {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let out = dir.join("web");
    let (ok, _, err) = build(&dir.join("page"), &out);
    assert!(ok, "{err}");
    let read = |p: &str| std::fs::read_to_string(out.join(p)).unwrap();
    let index = read("index.html");
    assert!(
        index.contains("<title>釣り竿DB &amp; &lt;co&gt;</title>")
            && index.contains("<html lang=\"ja\">"),
        "{index}"
    );
    assert_eq!(read("page.css"), "p { color: teal }");
    assert_eq!(read("favicon.ico"), "icon");
    assert_eq!(read("img/a b.png"), "picture");
    assert_eq!(read(".well-known/security.txt"), "who to tell");
    // (Bundlers have put `.env` files on the page.)
    assert!(!out.join(".env").exists() && !out.join(".git").exists());
    // Without the table, the page is as it was.
    with_web(&dir, "");
    let plain = dir.join("plain");
    let (ok, _, err) = build(&dir.join("page"), &plain);
    assert!(ok, "{err}");
    let index = std::fs::read_to_string(plain.join("index.html")).unwrap();
    assert!(
        index.contains("<title>page</title>") && index.contains("<html lang=\"en\">"),
        "{index}"
    );
    assert!(!plain.join("favicon.ico").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_would_put_a_wrong_file_on_the_page_is_refused() {
    let dir = project("refused", "");
    for path in ["mine/Page.js", "well/a.txt", "notes.txt"] {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x").unwrap();
    }
    std::fs::create_dir_all(dir.join("linked")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("ayu.toml"), dir.join("linked/a.txt")).unwrap();
    let out = dir.join("web");
    let inside = dir.join("well/web");
    for (web, out, says) in [
        ("titel = \"x\"", &out, "there is no `titel`"),
        ("title = x", &out, "title is a text in quotes"),
        ("title = \"a\\\"b\"", &out, "title is a text in quotes"),
        ("title", &out, "expected `key = \"value\"`"),
        (
            "style = \"../x.css\"",
            &out,
            "is no path within the project",
        ),
        ("files = \"/etc\"", &out, "is no path within the project"),
        (
            "style = \"gone.css\"",
            &out,
            "style = \"gone.css\": No such file",
        ),
        ("files = \"gone\"", &out, "files = \"gone\": No such file"),
        ("files = \"notes.txt\"", &out, "it is no directory"),
        ("files = \".\"", &out, "it is the project itself"),
        (
            "files = \"mine\"",
            &out,
            "the build writes a Page.js of its own",
        ),
        ("files = \"well\"", &inside, "the page is built into it"),
        #[cfg(unix)]
        ("files = \"linked\"", &out, "a.txt is a symbolic link"),
    ] {
        with_web(&dir, &format!("[web]\n{web}\n"));
        let (ok, _, err) = build(&dir.join("page"), out);
        assert!(!ok && err.contains(says), "{web}: {err}");
        assert!(err.contains("ayu.toml: [web]: "), "{web}: {err}");
        // Nothing of a page that is refused is written.
        assert!(!out.join("index.html").exists(), "{web}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
