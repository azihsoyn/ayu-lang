// An app's address (SPEC §10.4, "Addresses"): `.url` hears it, `browser.go`
// and `browser.replace` change it, and `html.link` is a link that changes it
// without loading a page. Run under Node with the page's runtime and a
// window that keeps the address and its history. Each test is named for
// what goes wrong with routers elsewhere.
mod common;
use common::*;
use std::sync::OnceLock;

const APP: &str = r#"
import "std/browser"
import "std/html"
import "std/url"

struct Model derives Eq, Show {
  at: String
  heard: Int
}

enum Msg derives Eq, Show {
  Opened(String)
  Home
  Elsewhere
  Quietly
}

fn update(m: Model, msg: Msg) -> (Model, Array[browser.Cmd[Msg]]) = match msg {
  Opened(path) => (Model { at: path, heard: m.heard + 1 }, [])
  Home => (m, [browser.go("/")])
  Elsewhere => (m, [browser.go("//evil.example/x"), browser.go("https://evil.example/"), browser.go("javascript:alert(1)")])
  Quietly => (m, [browser.replace("/quiet")])
}

fn view(m: Model) -> html.Html[Msg] =
  html.div([], [
    html.link("/orders", [html.text("Orders")]),
    html.link("//evil.example/x", [html.text("Away")]),
    html.element("a", [Some(html.Prop("href", "/plain"))], [[html.text("Plain")]]),
    html.button([html.on_click(Home)], [html.text("Home")]),
    html.button([html.on_click(Elsewhere)], [html.text("Elsewhere")]),
    html.button([html.on_click(Quietly)], [html.text("Quietly")]),
    html.p([], [html.text("${m.at} ${m.heard}")]),
  ])

pub fn main() -> browser.App[Model, Msg] with Dom =
  browser.program((Model { at: "", heard: 0 }, []), update, view).url(fn(u: url.Url) -> Msg { Opened(u.path()) })

test "home goes to the first page" {
  assert_eq(update(Model { at: "/x", heard: 1 }, Home), (Model { at: "/x", heard: 1 }, [browser.go("/")]))
}
"#;

// Prints a line for each step: the paragraph (where the app is, and how
// many addresses it heard), then what the step says.
const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const on = {};
let href = "http://localhost:3000/orders/7";
const back = [];
const scrolled = [];
globalThis.window = {
  scrollTo({ top }) { scrolled.push(`top ${top}, showing ${app.html().match(/<p>(\S*)/)[1]}`); },
  get location() { return { href }; },
  history: {
    pushState(_, __, p) { back.push(href); href = new URL(p, href).href; },
    replaceState(_, __, p) { href = new URL(p, href).href; },
  },
  addEventListener(k, f) { on[k] = f; },
  removeEventListener() {},
  document: {
    getElementById: (id) => (id === "row 30" ? { scrollIntoView() { scrolled.push(id); } } : null),
    addEventListener(k, f) { on[k] = f; }, removeEventListener() {},
  },
};
const app = await start(readFileSync(new URL("./app.wasm", import.meta.url)), null, {});
const p = () => app.html().match(/<p>(.*)<\/p>/)[1];
const say = (what) => console.log(`${p()} | ${what} | ${href} | ${back.length}`);
say("started");
await Promise.resolve();
say("after the first microtask");
// A click on the n-th <a> of the page, as the browser makes it.
const anchors = [...app.html().matchAll(/<a ([^>]*)>/g)].map((m) => m[1]);
const click = (n, keys = {}) => {
  const attrs = anchors[n];
  const a = {
    getAttribute: (k) => attrs.match(new RegExp(`${k}="([^"]*)"`))?.[1] ?? null,
    closest: (sel) => (sel === "a[data-ayu-go]" && attrs.includes("data-ayu-go") ? a : null),
  };
  let prevented = false;
  on.click({ target: a, button: keys.button ?? 0, metaKey: !!keys.meta, ctrlKey: !!keys.ctrl, shiftKey: false, altKey: false, defaultPrevented: false, preventDefault: () => { prevented = true; } });
  return prevented ? "taken over" : "left to the browser";
};
say(`meta-click on the link: ${click(0, { meta: true })}`);
say(`ctrl-click on the link: ${click(0, { ctrl: true })}`);
say(`middle click on the link: ${click(0, { button: 1 })}`);
say(`click on the link: ${click(0)}`);
say(`click on the link to another host: ${click(1)}`);
say(`click on a plain <a href>: ${click(2)}`);
href = back.pop();
on.popstate();
say("back");
app.dispatch(1);
say("go elsewhere");
app.dispatch(2);
say("replace");
app.dispatch(0);
say("go home");
console.log(`| scrolled | ${scrolled.join(" | ")}`);
scrolled.length = 0;
for (const path of ["/a#row%2030", "/a#none", "/a#%"]) {
  anchors[0] = `href="${path}" data-ayu-go`;
  click(0);
}
console.log(`| parts | ${scrolled.join(" | ")}`);
"#;

/// What the drive printed, a line a step, built and run once for all the
/// tests; `None` without Node.
fn steps() -> Option<&'static Vec<String>> {
    static OUT: OnceLock<Option<Vec<String>>> = OnceLock::new();
    OUT.get_or_init(|| {
        if std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("node is not installed: not running the web app");
            return None;
        }
        let dir = std::env::temp_dir().join(format!("ayu-addresses-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let app = dir.join("app.ayu");
        std::fs::write(&app, APP).unwrap();
        let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
        assert!(ok && out.contains("1 passed"), "{out}{err}");
        let web = dir.join("web");
        let (ok, _, err) = ayu_cli(&[
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            web.to_str().unwrap(),
        ]);
        assert!(ok, "{err}");
        std::fs::write(web.join("drive.mjs"), DRIVE).unwrap();
        let node = std::process::Command::new("node")
            .arg(web.join("drive.mjs"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&node.stdout).into_owned();
        assert!(
            node.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&node.stderr)
        );
        let _ = std::fs::remove_dir_all(&dir);
        Some(stdout.lines().map(String::from).collect())
    })
    .as_ref()
}

/// The line of the step that says `what`.
fn step(what: &str) -> Option<&'static str> {
    let lines = steps()?;
    Some(
        lines
            .iter()
            .find(|l| l.contains(&format!("| {what}")))
            .unwrap_or_else(|| panic!("no step {what:?} in {lines:#?}")),
    )
}

/// A router that reads the address only after the first paint shows the
/// wrong page for a moment: the first address is heard before that, once.
#[test]
fn the_first_address_is_heard_before_the_page_is_painted() {
    let Some(line) = step("after the first microtask") else {
        return;
    };
    assert!(line.starts_with("/orders/7 1 |"), "{line}");
}

/// Taking over a click with Cmd or Ctrl held, or with the middle button,
/// stops a person from opening the link in a new tab.
#[test]
fn a_click_that_opens_a_link_elsewhere_is_left_to_the_browser() {
    for what in [
        "meta-click on the link: left to the browser",
        "ctrl-click on the link: left to the browser",
        "middle click on the link: left to the browser",
    ] {
        let Some(line) = step(what) else {
            return;
        };
        assert!(line.starts_with("/orders/7 1 |"), "{line}");
    }
}

#[test]
fn a_click_on_a_link_changes_the_address_without_loading_a_page() {
    let Some(line) = step("click on the link: taken over") else {
        return;
    };
    assert_eq!(
        line,
        "/orders 2 | click on the link: taken over | http://localhost:3000/orders | 1"
    );
}

/// An open redirect: an address the app writes must not send the page to
/// another host, whether as a link or as a command, nor run a
/// `javascript:` URL.
#[test]
fn another_host_is_refused() {
    let Some(line) = step("click on the link to another host: left to the browser") else {
        return;
    };
    assert!(
        line.contains("| http://localhost:3000/orders | 1"),
        "{line}"
    );
    let line = step("go elsewhere").unwrap();
    assert!(
        line.starts_with("/orders/7 3 | go elsewhere | http://localhost:3000/orders/7 | 0"),
        "{line}"
    );
}

/// A router that takes over every `<a>` changes what plain links do.
#[test]
fn a_plain_link_is_not_taken_over() {
    let Some(line) = step("click on a plain <a href>: left to the browser") else {
        return;
    };
    assert!(line.starts_with("/orders 2 |"), "{line}");
}

/// A single-page app whose back button does nothing: back is heard as an
/// address like any other.
#[test]
fn back_is_heard() {
    let Some(line) = step("back") else {
        return;
    };
    assert_eq!(
        line,
        "/orders/7 3 | back | http://localhost:3000/orders/7 | 0"
    );
}

/// `replace` leaves the history as it was; `go` adds to it.
#[test]
fn replace_leaves_the_history_and_go_adds_to_it() {
    let Some(line) = step("replace") else {
        return;
    };
    assert_eq!(line, "/quiet 4 | replace | http://localhost:3000/quiet | 0");
    let line = step("go home").unwrap();
    assert_eq!(line, "/ 5 | go home | http://localhost:3000/ | 1");
}

/// A router that leaves the page where it was scrolled shows the next one
/// from its middle; one that scrolls before the page is drawn, on back or on
/// `replace`, moves what the person was reading.
#[test]
fn a_page_gone_to_is_shown_from_its_top() {
    let Some(line) = step("scrolled") else {
        return;
    };
    // The click on the link, and `go`: not back, not `replace`.
    assert_eq!(
        line,
        "| scrolled | top 0, showing /orders | top 0, showing /"
    );
    assert_eq!(
        step("parts").unwrap(),
        "| parts | row 30 | top 0, showing /a | top 0, showing /a"
    );
}
