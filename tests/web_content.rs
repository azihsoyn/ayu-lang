// What a page puts between a part's tags (SPEC §10.4): `<Fold>...</Fold>` is
// the parameter `content` of its `view`, and its events are the page's.
mod common;
use common::*;
use std::time::{Duration, Instant};

const APP: &str = include_str!("data/content.ayu");

fn dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-content-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_trial_reaches_what_is_in_a_part() {
    let dir = dir("trial");
    let app = dir.join("content.ayu");
    std::fs::write(&app, APP).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("4 passed"), "{out}{err}");
    // (Where the part gives it something.)
    std::fs::write(&app, include_str!("data/content_given.ayu")).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("3 passed"), "{out}{err}");
    // (Where a part is made of that.)
    std::fs::write(&app, include_str!("data/content_parts.ayu")).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("5 passed"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page's own code, `view` and the compiler in Ayu do the same, and the
/// field a person types in stays the same element while what is beside it in
/// the part comes and goes.
#[test]
fn the_page_does_what_the_trial_does() {
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import * as dom from "./dom.js";
import { readFileSync } from "node:fs";
const root = dom.mount();
root.constructor.prototype.addEventListener = function (kind, f) { ((this.heard ??= {})[kind] ??= []).push(f); };
globalThis.document = dom.document;
const asked = [];
const fetch = (url) => new Promise((resolve) => asked.push([url, (text) => resolve({
  status: 200, ok: true,
  headers: { get: () => "application/json" },
  arrayBuffer: async () => new TextEncoder().encode(text).buffer,
  text: async () => text,
})]));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
await start(readFileSync(new URL("./app.wasm", import.meta.url)), root, { fetch });
const all = (n = root) => [n, ...n.childNodes.flatMap((c) => all(c))];
const text = (n) => n.data ?? n.childNodes.map(text).join("");
const input = () => all().find((n) => n.tag === "input");
const fire = (target, type, extra = {}) => {
  const e = { type, target, preventDefault() {}, ...extra };
  for (let n = target; n; n = n.parentNode) for (const f of n.heard?.[type] ?? []) f(e);
};
const press = (name) => fire(all().find((n) => n.tag === "button" && text(n).startsWith(name)), "click");
const answer = async (what, said) => {
  asked.splice(asked.findIndex(([url]) => url.includes(what)), 1)[0][1](said);
  await wait(10);
};
const say = () => console.log(all().filter((n) => ["p", "b", "i"].includes(n.tag)).map(text).join(" | "));
const first = input();
press("add"); say();
press("add"); press("hundred"); press("count"); say();
press("foot 2"); press("row 2"); press("row 1"); say();
first.value = "hi"; fire(first, "input"); say();
fire(first, "keydown", { key: "z" }); say();
press("ten"); press("own"); press("wrap"); say();
press("look"); await wait(1); await answer("look", "5"); say();
console.log(first === input());
press("ask"); await wait(1); press("top"); say();
await answer("put", "7"); say();
press("top"); say();
"#;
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
        // (There where the page is updated by code of its own.)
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
                "n 1 text  count 0 rows 0,0 | all 1 | 0",
                "n 102 text  count 1 rows 0,0 | many | all 102 | 0",
                "n 102 text  count 1 rows 0,1 | many | all 102 | 1",
                "n 102 text hi count 1 rows 0,1 | many | all 102 | 1",
                "n 102 text z count 1 rows 0,1 | many | all 102 | 1",
                "n 112 text z count 1 rows 0,1 | many | all 112 | 1",
                "n 112 text z count 6 rows 0,1 | many | all 112 | 1",
                "true",
                "n 112 text z count 6 rows 0,1 | all 112 | 1",
                "n 119 text z count 6 rows 0,1 | all 119 | 1",
                "n 119 text z count 6 rows 0,1 | many | all 119 | 1",
            ],
            "{flags:?}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    // Parts nested deep, by the compiler in Ayu, which is built by now.
    std::fs::write(&app, nested()).unwrap();
    let began = Instant::now();
    let made = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args([
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "--selfhost",
        ])
        .args(["-o", dir.join("deep").to_str().unwrap()])
        .env("AYU_HOME", std::env::temp_dir().join("ayu-selfhost-home"))
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&made.stderr);
    assert!(made.status.success(), "{err}");
    assert!(
        began.elapsed() < Duration::from_secs(60),
        "{:?}",
        began.elapsed()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_a_part_cannot_show_does_not_compile() {
    let dir = dir("refused");
    let app = dir.join("app.ayu");
    let page = |markup: &str| {
        format!(
            r#"import "std/html"
struct Fold derives With {{ open: Bool }}
impl Fold {{ fn view(self, content: html.Html[Fold]) -> html.Html[Fold] = <div>${{content}}</div> }}
struct Many derives With {{ open: Bool }}
impl Many {{ fn view(self, content: Array[html.Html[Many]]) -> html.Html[Many] = <div>${{content}}</div> }}
struct Each {{}}
impl Each {{ fn view(self, content: fn(Int) -> html.Html[Each]) -> html.Html[Each] = <div>${{content(1)}}</div> }}
struct Plain {{}}
impl Plain {{ fn view(self) -> html.Html[Plain] = <hr /> }}
struct Page derives With {{ n: Int, fold: Fold, many: Many, items: Array[Int] }}
impl Page {{ fn view(self) -> html.Html[Page] = <main>{markup}</main> }}
"#
        )
    };
    let check = |src: &str| {
        std::fs::write(&app, src).unwrap();
        let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        (ok, err)
    };
    for fine in [
        "<Fold><p>a</p></Fold>",
        "<Fold>${n}</Fold>",
        "<Plain />",
        "<Each>${fn(k) { <p>${k}</p> }}</Each>",
        "<Each>${fn(k) { \"${k}\" }}</Each>",
        "<Many>a $if n > 1 { <b>x</b> } <Plain /></Many>",
        "<Many content=${items.map(fn(i) { <p>${i}</p> })} />",
        "<Fold><Many><Fold><button onclick=${with(n: 1)}>x</button></Fold></Many></Fold>",
    ] {
        let (ok, err) = check(&page(fine));
        assert!(ok, "{fine}: {err}");
    }
    let one = "its `content` is one element or one text";
    let function = "<Each>: `content` is a function, which `view` of Each calls to have one element: write `${fn(x) { <p>...</p> }}`";
    for (markup, says) in [
        ("<Fold><p>a</p><p>b</p></Fold>", one),
        ("<Fold>$if n > 1 { <b>x</b> }</Fold>", one),
        ("<Fold />", "<Fold> needs `content`"),
        ("<Fold></Fold>", "<Fold> needs `content`"),
        ("<Plain>x</Plain>", "<Plain> has no 'content'"),
        (
            "<Fold content=${[<p>a</p>]} />",
            "this part takes one element here",
        ),
        (
            "<Fold content=${<p>a</p>}>b</Fold>",
            "<Fold> is given 'content' twice",
        ),
        (
            "<Many><button onclick=${fold}>x</button></Many>",
            "expected Array[std/html.Html[Page]]",
        ),
        ("<Fold><p>a</p></Many>", "expected </Fold>, found </Many>"),
        // Markup where the part calls a function, and the other way around.
        ("<Each><p>a</p></Each>", function),
        ("<Each>a</Each>", function),
        ("<Each>a ${fn(k) { <p>${k}</p> }}</Each>", function),
        ("<Each content=${<p>a</p>} />", function),
        (
            "<Fold>${fn(k) { <p>${k}</p> }}</Fold>",
            "<Fold>: `content` is markup, not a function: `view` of Fold gives it nothing",
        ),
        (
            "<Many>${fn(k) { <p>${k}</p> }}</Many>",
            "<Many>: `content` is markup, not a function: `view` of Many gives it nothing",
        ),
        (
            "<Each>${fn() { <p>a</p> }}</Each>",
            "<Each>: `view` of Each gives `content` 1 value, and this function takes 0",
        ),
        (
            "<Each>${fn(k: String) { <p>${k}</p> }}</Each>",
            "this parameter should have type Int, not String",
        ),
        (
            "<Each>${fn(k) { <button onclick=${fold}>${k}</button> }}</Each>",
            "expected Array[std/html.Html[Page]]",
        ),
    ] {
        let (ok, err) = check(&page(markup));
        assert!(!ok && err.contains(says), "{markup}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A call of std/html's that is given too few arguments is an error of the
/// program, where a page's own code is written too.
#[test]
fn a_call_given_too_few_is_an_error() {
    let dir = dir("few");
    let (app, out) = (dir.join("app.ayu"), dir.join("web"));
    for takes in ["html.Html[Fold]", "Array[html.Html[Fold]]"] {
        for (shown, says) in [
            ("html.element(\"p\", [])", "std/html.element"),
            ("<p>${html.element(\"p\", [])}</p>", "std/html.element"),
            ("<p>${html.nodes()}${content}</p>", "std/html.nodes"),
            ("html.element(\"p\", [], [html.nodes()])", "std/html.nodes"),
            (
                "html.element(\"p\", [], [html.children()])",
                "std/html.children",
            ),
        ] {
            let src = format!(
                r#"
import "std/browser"
import "std/html"
struct Fold derives With {{ n: Int }}
impl Fold {{ fn view(self, content: {takes}) -> html.Html[Fold] = {shown} }}
struct Page derives With {{ n: Int, fold: Fold }}
impl Page {{ fn view(self) -> html.Html[Page] = <main><Fold>${{n}}</Fold></main> }}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ n: 0, fold: Fold {{ n: 0 }} }}, Page.view, fn(p, _u) {{ p }})
"#
            );
            std::fs::write(&app, src).unwrap();
            let (ok, _, err) = ayu_cli(&[
                "build",
                app.to_str().unwrap(),
                "--target",
                "web",
                "-o",
                out.to_str().unwrap(),
            ]);
            let said = format!("'{says}' takes ");
            assert!(
                !ok && err.contains(&said) && !err.contains("panicked"),
                "{takes}: {shown}: {err}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page of 24 parts, each in the one before.
fn nested() -> String {
    let markup = format!(
        "{}<button onclick=${{with(n: n + 1)}}>${{n}}</button>{}",
        "<Card>".repeat(24),
        "</Card>".repeat(24)
    );
    format!(
        r#"import "std/browser"
import "std/html"
struct Card {{}}
impl Card {{ fn view(self, content: html.Html[Card]) -> html.Html[Card] = <div>${{content}}</div> }}
struct Page derives With {{ n: Int }}
impl Page {{ fn view(self) -> html.Html[Page] = <main>{markup}</main> }}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ n: 0 }}, Page.view, fn(p, _u) {{ p }})
test "deep" with Dom {{
  assert_eq(browser.trial(Page {{ n: 0 }}, Page.view, fn(p, _u) {{ p }}, "/").click("0").value().n, 1)
}}
fn still() -> html.Html[()] = <main>{}</main>
"#,
        markup.replace("<button onclick=${with(n: n + 1)}>${n}</button>", "a")
    )
}

/// Parts within parts are checked once each, not twice at each level: 24 of
/// them would take hours. (The compiler in Ayu's are in the test above.)
#[test]
fn parts_nested_deep_are_checked_once() {
    let dir = dir("nested");
    let app = dir.join("app.ayu");
    std::fs::write(&app, nested()).unwrap();
    let out = dir.join("web");
    let (app, out) = (app.to_str().unwrap(), out.to_str().unwrap());
    let began = Instant::now();
    for args in [
        &["test", app][..],
        &["build", app, "--target", "web", "-o", out],
    ] {
        let (ok, said, err) = ayu_cli(args);
        assert!(ok, "{args:?}: {said}{err}");
    }
    assert!(
        began.elapsed() < Duration::from_secs(60),
        "{:?}",
        began.elapsed()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// How much there is between the tags changes: pressed at random, the page's
/// own code shows what drawing all of it shows, and keeps the field a person
/// types in.
#[test]
fn what_comes_and_goes_in_a_part_is_as_drawn_anew() {
    as_drawn_anew("several", include_str!("data/content_several.ayu"), &[]);
}

/// So does what a part gives the markup, which may be of any of its rows, and
/// the compiler in Ayu's page.
#[test]
fn what_a_part_gives_its_content_is_as_drawn_anew() {
    let src = include_str!("data/content_given.ayu");
    as_drawn_anew("given", src, &["--selfhost"]);
}

/// So do parts made of what a part gives, whose own values are put back in the
/// page's list: each drawn by code of its own, and among other things in a
/// page drawn from its value.
#[test]
fn a_part_made_of_what_a_part_gives_is_as_drawn_anew() {
    let src = include_str!("data/content_parts.ayu");
    as_drawn_anew("parts", src, &["--selfhost"]);
    let beside = src.replace("<div>\n        $for", "$for");
    let beside = beside.replace("        }\n      </div>", "        }");
    assert_ne!(beside, src);
    as_drawn_anew("parts-beside", &beside, &["--selfhost"]);
}

/// Such a part says by its key which one it is, and the page by the list it
/// gives where that is.
#[test]
fn a_part_with_no_way_back_from_a_part_does_not_compile() {
    let dir = dir("given-refused");
    let app = dir.join("app.ayu");
    let check = |gives: &str| {
        let src = format!(
            r#"import "std/html"
struct Row derives With {{ id: Int, open: Bool }}
impl Row {{ fn view(self) -> html.Html[Row] = <button onclick=${{with(open: !open)}}>${{id}}</button> }}
struct Still {{ id: Int }}
impl Still {{ fn view[M](self) -> html.Html[M] = <i>${{id}}</i> }}
struct Each {{}}
impl Each {{
  fn view[T](self, all: Array[T], more: Array[T], content: fn(T) -> html.Html[Each]) -> html.Html[Each] =
    <ul>$for x in all {{ <li>${{content(x)}}</li> }} $for x in more {{ <li>${{content(x)}}</li> }}</ul>
}}
struct Group derives With {{ id: Int, rows: Array[Row] }}
struct Page derives With {{ rows: Array[Row], other: Array[Row], groups: Array[Group] }}
impl Page {{
  fn view(self) -> html.Html[Page] {{
    let shown = self.rows.filter(fn(r: Row) -> Bool {{ r.open }})
    <main>{gives}</main>
  }}
}}
"#
        );
        std::fs::write(&app, src).unwrap();
        let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        (ok, err)
    };
    let row = "${fn(r) { <Row ${r} key=${r.id} /> }}";
    for fine in [
        format!("<Each all=${{rows}} more=${{[]}}>{row}</Each>"),
        // One list, given twice.
        format!("<Each all=${{shown}} more=${{rows.take(1)}}>{row}</Each>"),
        format!(
            "$for g in groups key g.id {{ <Each all=${{g.rows}} more=${{[]}}>{row}</Each> }}"
        ),
        "<Each all=${rows} more=${[]}>${fn(r) { if r.open { <p>open</p> } else { <Row ${r} key=${r.id} /> } }}</Each>".into(),
        "<Each all=${rows} more=${[]}>${fn(r) { let k = r.id\n <p>${k} <Row ${r} key=${r.id} /></p> }}</Each>".into(),
        // One that gives no next value of its own needs no key.
        "<Each all=${rows} more=${other}>${fn(r) { <p>${r.id}</p> }}</Each>".into(),
    ] {
        let (ok, err) = check(&fine);
        assert!(ok, "{fine}: {err}");
    }
    for (refused, says) in [
        (
            "<Each all=${rows} more=${[]}>${fn(r) { <Row ${r} /> }}</Each>".to_string(),
            "which is put back by its key: write one, as in `<Row ${r} key=${r.id} />`",
        ),
        (
            "<Each all=${rows} more=${[]}>${fn(r) { <Row ${r} key=${1} /> }}</Each>".into(),
            "a part's `key` is worked out from the part it shows, as in `<Row ${r} key=${r.id} />`",
        ),
        (
            format!("<Each all=${{rows}} more=${{other}}>{row}</Each>"),
            "may be of `self.rows` or of `self.other`",
        ),
        // One in the page's value, and one that is not.
        (
            format!("<Each all=${{rows}} more=${{[Row {{ id: 9, open: false }}]}}>{row}</Each>"),
            "may be of `self.rows` or of another list",
        ),
        (
            format!("<Each all=${{rows}} more=${{if rows.is_empty() {{ rows }} else {{ other }}}}>{row}</Each>"),
            "may be of `self.rows` or of another list",
        ),
        // (What is returned early is the page's; `?` has nothing to give.)
        (
            "<Each all=${rows} more=${[]}>${fn(r) { let k = Some(r.id)?\n <p>${k}</p> }}</Each>".into(),
            "so the function must return an Option",
        ),
        (
            format!("<Each all=${{rows.map(fn(r: Row) -> Row {{ r }})}} more=${{[]}}>{row}</Each>"),
            "the page does not say where that is put back",
        ),
        (
            "$for r in groups key r.id { <Each all=${r.rows} more=${[]}>${fn(r) { <Row ${r} key=${r.id} /> }}</Each> }".into(),
            "`r` is also what the page gives beside this function",
        ),
    ] {
        let (ok, err) = check(&refused);
        assert!(!ok && err.contains(says), "{refused}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page of `src`, built with `other` too where it says something.
fn as_drawn_anew(name: &str, src: &str, other: &[&str]) {
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import * as dom from "./dom.js";
import { readFileSync } from "node:fs";
const root = dom.mount();
root.constructor.prototype.addEventListener = function (kind, f) { ((this.heard ??= {})[kind] ??= []).push(f); };
globalThis.document = dom.document;
await start(readFileSync(new URL("./app.wasm", import.meta.url)), root, {});
const all = (n = root) => [n, ...n.childNodes.flatMap((c) => all(c))];
const text = (n) => n.data ?? n.childNodes.map(text).join("");
const show = (n) => n.data ?? `<${n.tag}>${n.childNodes.map(show).join("")}</>`;
const fire = (target, type) => {
  const e = { type, target, preventDefault() {} };
  for (let n = target; n; n = n.parentNode) for (const f of n.heard?.[type] ?? []) f(e);
};
let seed = 7;
const some = (n) => (seed = (seed * 48271) % 2147483647) % n;
const input = () => all().find((n) => n.tag === "input");
const inputs = () => all().filter((n) => n.tag === "input");
let kept = true;
for (let i = 0; i < 200; i++) {
  const now = input();
  if (some(8) === 0 && now) {
    const typed = inputs()[some(inputs().length)];
    typed.value = ["t", "b", "", "an", `${i}`][some(5)];
    fire(typed, "input");
    console.log("type");
  } else {
    const buttons = all().filter((n) => n.tag === "button");
    const b = buttons[some(buttons.length)];
    console.log(text(b));
    fire(b, "click");
  }
  if (now && input() && now !== input()) kept = false;
  console.log(show(root));
}
console.error(kept);
"#;
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = dir(name);
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let run = |flags: &[&str]| {
        let out = dir.join(format!("web{}", flags.concat()));
        let mut args = vec!["build", app.to_str().unwrap(), "--target", "web", "-o"];
        args.push(out.to_str().unwrap());
        args.extend(flags);
        // (See `the_page_does_what_the_trial_does`.)
        let made = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(&args)
            .env("AYU_HOME", std::env::temp_dir().join("ayu-selfhost-home"))
            .env("AYU_NO_CACHE", "1")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&made.stderr);
        assert!(made.status.success(), "{err}");
        assert_eq!(
            out.join("updates.json").exists(),
            flags != ["--vdom"],
            "{err}"
        );
        std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
        let run = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&run.stderr).trim().to_string();
        assert!(run.status.success(), "{err}");
        let shown = String::from_utf8_lossy(&run.stdout).into_owned();
        (shown, err)
    };
    let ((own, kept), (drawn, _)) = (run(&[]), run(&["--vdom"]));
    let (mut a, mut b) = (own.lines(), drawn.lines());
    for step in 0..200 {
        let pressed = a.next().unwrap();
        assert_eq!(b.next(), Some(pressed), "step {step}");
        assert_eq!(a.next(), b.next(), "step {step}: {pressed}");
    }
    assert_eq!(kept, "true", "the field is another element");
    if !other.is_empty() {
        assert_eq!(run(other), (own, kept), "{other:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part that gives its content to a function, puts it beside something
/// else there, or names it, shows it as it is now.
#[test]
fn content_used_as_a_value_is_shown_as_it_is() {
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const app = await start(readFileSync(new URL("./app.wasm", import.meta.url)), null);
const text = () => app.html().replace(/<[^>]*>/g, " ").trim().split(/\s+/).join(" ");
const all = [text()];
for (let i = 0; i < 2; i++) { app.dispatch(0); all.push(text()); }
console.log(all.join(" | "));
"#;
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = dir("value");
    let (app, out) = (dir.join("app.ayu"), dir.join("web"));
    let one = "html.Html[Fold]";
    let several = "Array[html.Html[Fold]]";
    for (takes, body, shown) in [
        (
            several,
            "<div>${wrap([html.nodes(content)])}</div>",
            "head add 0 | head add odd 1 | head add 2",
        ),
        (
            one,
            "<div>${wrap([html.nodes(content)])}</div>",
            "head add 0 | head add 1 | head add 2",
        ),
        (
            one,
            "{\n    let it = html.nodes(content)\n    <div>${it}</div>\n  }",
            "add 0 | add 1 | add 2",
        ),
    ] {
        let odd = if takes == several {
            "<button onclick=${with(n: n + 1)}>add</button>$if n % 2 == 1 { <b>odd</b> }<i>${n}</i>"
        } else {
            "<button onclick=${with(n: n + 1)}>add ${n}</button>"
        };
        std::fs::write(
            &app,
            format!(
                r#"
import "std/browser"
import "std/html"

fn wrap[M](kids: Array[Array[html.Html[M]]]) -> html.Html[M] =
  html.Element("p", [], [html.Text("head ")].concat(html.children(kids)))

struct Fold derives With {{ n: Int }}

impl Fold {{
  fn view(self, content: {takes}) -> html.Html[Fold] = {body}
}}

struct Page derives With {{ n: Int, fold: Fold }}

impl Page {{
  fn view(self) -> html.Html[Page] = <main><Fold>{odd}</Fold></main>
}}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ n: 0, fold: Fold {{ n: 0 }} }}, Page.view, fn(p, _u) {{ p }})
"#
            ),
        )
        .unwrap();
        let (ok, _, err) = ayu_cli(&[
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(ok, "{body}: {err}");
        std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
        let run = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&run.stdout).trim(),
            shown,
            "{body}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An element of 2,000 children that listen: the compiler's stack holds. Of
/// 200, each is found. The 2,000 are not run: the page's functions have a few
/// locals for each child, and V8 takes gigabytes to compile those.
#[test]
fn an_element_of_many_children_is_built() {
    let dir = dir("many");
    let build = |children: usize| {
        let app = dir.join(format!("app{children}.ayu"));
        let out = dir.join(format!("web{children}"));
        let buttons: String = (0..children)
            .map(|i| format!("<button onclick=${{with(n: {i})}}>x</button>"))
            .collect();
        let src = format!(
            r#"
import "std/browser"
import "std/html"
struct Page derives With {{ n: Int }}
impl Page {{ fn view(self) -> html.Html[Page] = <main><p>${{n}}</p>{buttons}</main> }}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ n: -1 }}, Page.view, fn(p, _u) {{ p }})
"#
        );
        std::fs::write(&app, src).unwrap();
        let (ok, _, err) = ayu_cli(&[
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(ok, "{}", &err[..err.len().min(600)]);
        assert!(out.join("updates.json").exists(), "{err}");
        out
    };
    build(2000);
    let out = build(200);
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const app = await start(readFileSync(new URL("./app200.wasm", import.meta.url)), null);
let wrong = 0;
for (let i = 0; i < 200; i++) {
  app.dispatch(i);
  if (!app.html().includes(`>${i}</p>`)) wrong++;
}
console.log(wrong);
"#;
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
    let run = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "0",
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Neither typing beside a part nor a change to one of the rows in it draws
/// all that is in the part again.
#[test]
fn what_is_in_a_part_is_not_drawn_for_a_change_elsewhere() {
    const SRC: &str = r#"
import "std/browser"
import "std/html"

struct Fold derives With { open: Bool }

impl Fold {
  fn view(self, content: Array[html.Html[Fold]]) -> html.Html[Fold] = <div>${content}</div>
}

// (Slow, so that drawing every row is seen in the time it takes.)
fn slow(r: Int, n: Int) -> Int {
  var x = r + n
  for i in 0..2000 {
    x = (x * 31 + i) % 1000003
  }
  x
}

struct Page derives With { text: String, n: Int, fold: Fold, rows: Array[Int] }

impl Page {
  fn drop(self, r: Int) -> Page = self.with(rows: self.rows.filter(fn(x: Int) -> Bool { x != r }))

  fn view(self) -> html.Html[Page] =
    <main>
      <input aria-label="text" value=${text} oninput=${fn(s: String) { with(text: s) }} />
      <p>${text}</p>
      <button onclick=${with(n: n + 1)}>all</button>
      <Fold>$for r in rows key r { <li>${slow(r, n)} <button onclick=${drop(r)}>drop</button></li> }</Fold>
    </main>
}

fn first() -> Page {
  var rows: Array[Int] = []
  for i in 0..2000 {
    rows = rows.push(i)
  }
  Page { text: "", n: 0, fold: Fold { open: true }, rows: rows }
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })
"#;
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const app = await start(readFileSync(new URL("./app.wasm", import.meta.url)), null);
const middle = (f) => {
  const t = [];
  for (let i = 0; i < 15; i++) { const a = performance.now(); f(i); t.push(performance.now() - a); }
  return t.sort((a, b) => a - b)[7];
};
const typed = middle((i) => app.dispatch(0, `t${i}`));
const every = middle(() => app.dispatch(1));
const dropped = middle(() => app.dispatch(2));
console.log(app.html().includes("<p>t14</p>"), app.html().match(/<li/g).length, typed * 4 < every, dropped * 4 < every);
console.error(typed, every, dropped);
"#;
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = dir("typing");
    let (app, out) = (dir.join("app.ayu"), dir.join("web"));
    std::fs::write(&app, SRC).unwrap();
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    std::fs::write(out.join("drive.mjs"), DRIVE).unwrap();
    let run = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "true 1985 true true",
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The part of another package takes content as one of the program's own: its
/// tag is closed by its whole name, and in its package it is written `Card`.
#[test]
fn a_part_of_a_package_takes_content() {
    let dir = std::env::temp_dir().join(format!("ayu-content-package-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("my_ui")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"cards\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("my_ui/my_ui.ayu"),
        r#"import "std/html"

pub struct Card {}

impl Card {
  pub fn view(self, content: Array[html.Html[Card]]) -> html.Html[Card] = <section>${content}</section>
}

pub struct One {}

impl One {
  pub fn view(self, content: html.Html[One]) -> html.Html[One] = <b>${content}</b>
}
"#,
    )
    .unwrap();
    let app = dir.join("main.ayu");
    std::fs::write(
        &app,
        r#"import "my_ui"
import "std/browser"
import "std/html"

struct Page derives With { n: Int, card: my_ui.Card, one: my_ui.One }

impl Page {
  fn view(self) -> html.Html[Page] =
    <main><my_ui.Card ${card}><button onclick=${with(n: n + 1)}>Add</button>${n}</my_ui.Card><my_ui.One ${one}><i>${n}</i></my_ui.One></main>
}

fn first() -> Page = Page { n: 0, card: my_ui.Card {}, one: my_ui.One {} }

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _) { p })

test "the page's own event, in the package's part" with Dom {
  let page = browser.trial(first(), Page.view, fn(p, _) { p }, "/").click("Add")
  assert_eq(page.html(), "<main><section><button>Add</button>1</section><b><i>1</i></b></main>")
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        dir.join("web").to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
