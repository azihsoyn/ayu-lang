// A form read as a type when it is sent (SPEC §10.4, "Forms"): markup's
// `ayu:onform`, `html.form_of` and `html.FormError`. Each test is named for what
// goes wrong with forms elsewhere.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"
import "std/json"

enum Plan derives Eq, Show, Json { Free, Paid }

struct Address derives Eq, Show, Json { city: String, zip: Option[Int] }

struct NewUser derives Eq, Show, Json {
  name: String
  age: Int
  height: Option[Float]
  news: Bool
  plan: Plan
  tags: Array[String]
  address: Address
}

enum Msg derives Eq, Show { Sent(Result[NewUser, html.FormError]) }

fn update(said: String, msg: Msg) -> (String, Array[browser.Cmd[Msg]]) = match msg {
  Sent(Ok(u)) => ("${u}", [])
  Sent(Err(e)) => (e.fields.map(fn(f: (String, html.Problem)) -> String { "${f.0}: ${f.1}" }).join("; "), [browser.focus(e.first())])
}

fn view(said: String) -> html.Html[Msg] =
  <div>
    <form ayu:onform=${Sent}>
      <input name="name" aria-label="Name"/>
      <input name="age" aria-label="Age"/>
      <input name="height" aria-label="Height"/>
      <input name="news" type="checkbox" aria-label="News"/>
      <select name="plan" aria-label="Plan"><option>Free</option><option>Paid</option></select>
      <input name="tags" type="checkbox" value="a" aria-label="A"/>
      <input name="tags" type="checkbox" value="b" aria-label="B"/>
      <input name="address.city" aria-label="City"/>
      <input name="address.zip" aria-label="Zip"/>
      <button>Add</button>
    </form>
    <p>${said}</p>
  </div>

pub fn main() -> browser.App[String, Msg] with Dom = browser.program(("", []), update, view)
"#;

const TESTS: &str = r#"
fn sent(name: String, age: String, rest: String) -> Result[NewUser, html.FormError] =
  html.form_of("[[\"name\",${json.write(name)}],[\"age\",${json.write(age)}],[\"address.city\",\"Oslo\"],[\"address.zip\",\"\"]${rest}]")

fn boxes() -> String = ",[\"height\",\"\"],[\"news\",null],[\"plan\",\"Paid\"],[\"tags\",null]"

fn ada() -> NewUser = NewUser { name: "Ada", age: 36, height: None, news: false, plan: Paid, tags: [], address: Address { city: "Oslo", zip: None } }

test "a form is the type it is read as" {
  assert_eq(sent("Ada", " 36 ", boxes()), Ok(ada()))
}

// Elsewhere a text of digits, or `true`, becomes a number or a Bool because it
// looks like one.
test "a text that looks like a number stays text" {
  for name in ["007", "1e3", "true", "null", "", " a ", "[1]", "\"x\"", "改行\nと絵文字😀"] {
    assert_eq(sent(name, "36", boxes()), Ok(NewUser { name: name, age: 36, height: None, news: false, plan: Paid, tags: [], address: Address { city: "Oslo", zip: None } }))
  }
}

// `Number("")` is 0 in JavaScript, and `parseInt("12abc")` is 12.
test "an empty number is missing, and one with more after it is not one" {
  for (age, why) in [("", html.Missing), ("  ", html.Missing), ("12abc", html.NotWhole), ("1.5", html.NotWhole), ("99999999999999999999", html.NotWhole)] {
    assert_eq(sent("Ada", age, boxes()), Err(html.FormError { fields: [("age", why)] }))
  }
}

test "every field that is wrong is said, in the type's order, without what was typed" {
  let r: Result[NewUser, html.FormError] = html.form_of("[[\"address.zip\",\"zip\"],[\"address.city\",\"Oslo\"],[\"plan\",\"Gold\"],[\"height\",\"tall\"],[\"age\",\"secret\"],[\"news\",\"on\"],[\"tags\",\"a\"],[\"name\",\"Ada\"]]")
  match r {
    Ok(_) => assert(false)
    Err(e) => {
      assert_eq(e.fields, [("age", html.NotWhole), ("height", html.NotNumber), ("plan", html.NotChoice), ("address.zip", html.NotWhole)])
      assert_eq(e.first(), "age")
      assert_eq(e.at("plan"), Some(html.NotChoice))
      assert_eq(e.at("name"), None)
      assert(!"${e}".contains("secret"))
    }
  }
}

// A checkbox that is not checked is not in what a browser sends, so a name
// written wrong reads as "not checked" for ever.
test "an input the form has not is told from a box not checked" {
  let r = sent("Ada", "36", ",[\"height\",\"\"],[\"nwes\",null],[\"plan\",\"Free\"],[\"tags\",null]")
  assert_eq(r, Err(html.FormError { fields: [("news", html.NoInput), ("nwes", html.NoField)] }))
}

test "boxes of one name are an array of those checked" {
  let r = sent("Ada", "36", ",[\"height\",\"1.5\"],[\"news\",\"on\"],[\"plan\",\"Free\"],[\"tags\",\"a\"],[\"tags\",\"b\"]")
  assert_eq(r, Ok(NewUser { name: "Ada", age: 36, height: Some(1.5), news: true, plan: Free, tags: ["a", "b"], address: Address { city: "Oslo", zip: None } }))
}

struct Private derives Json { email: PII[String], pin: PII[Int] }

test "personal data is read as such, and not said" {
  let ok: Result[Private, html.FormError] = html.form_of("[[\"email\",\"a@example.com\"],[\"pin\",\"12\"]]")
  assert(ok.is_ok())
  let wrong: Result[Private, html.FormError] = html.form_of("[[\"email\",\"a@example.com\"],[\"pin\",\"abc\"]]")
  match wrong {
    Ok(_) => assert(false)
    Err(e) => assert_eq("${e}", "FormError { fields: [(\"pin\", not a whole number)] }")
  }
}

test "a form is filled in by `screens`" {
  let found = browser.screens_cmds(("", []), update, view, None, ["", "7"], 1)
  assert_eq(found.len(), 3)
  assert_eq(found.at(2).steps, ["submit form \"NameAgeHeightNewsPlanABCityZipAdd\" with \"7\" in its inputs"])
}
"#;

fn node() -> bool {
    let has = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok();
    if !has {
        eprintln!("node is not installed: not running the web app");
    }
    has
}

#[test]
fn a_form_is_read_as_its_type_or_says_each_field() {
    let dir = std::env::temp_dir().join(format!("ayu-forms-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("forms.ayu");
    std::fs::write(&app, format!("{APP}{TESTS}")).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("8 passed"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page hands over what the form holds, with its unchecked boxes, and the
/// browser does not send it.
#[test]
fn the_page_says_what_the_form_holds() {
    if !node() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-forms-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("forms.ayu");
    std::fs::write(&app, APP).unwrap();
    for vdom in [false, true] {
        let out = dir.join(if vdom { "vdom" } else { "web" });
        let mut args = vec![
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ];
        if vdom {
            args.push("--vdom");
        }
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok && !err.contains("not derived"), "{err}");
        // The stand-in for the DOM, with the controls of a form and the
        // browser's `FormData` of them.
        std::fs::write(
            out.join("drive.mjs"),
            r##"
import { start } from "./ayu.js";
import { document, mount as element } from "./dom.js";
import { readFileSync } from "node:fs";
globalThis.document = document;
globalThis.CSS = { escape: (s) => s };
console.warn = () => {};
const mount = element();
const all = (n) => [n, ...n.childNodes.flatMap(all)];
const attr = (n, k) => n[k] ?? n.getAttribute(k) ?? "";
Object.assign(Object.getPrototypeOf(mount), {
  addEventListener(kind, f) { ((this.heard ??= {})[kind] ??= []).push(f); },
  querySelector: () => null,
});
await start(readFileSync(new URL("./forms.wasm", import.meta.url)), mount);
const find = (tag) => all(mount).filter((n) => n.tag === tag);
const typed = {};
const checked = new Set();
const controls = () => all(find("form")[0]).filter((n) => ["input", "select", "button"].includes(n.tag)).map((n) => ({
  name: attr(n, "name"),
  type: n.tag === "button" ? "submit" : n.tag === "select" ? "select-one" : attr(n, "type") || "text",
  value: attr(n, "value") || "on",
}));
globalThis.FormData = class {
  *[Symbol.iterator]() {
    for (const c of controls()) {
      if (!c.name) continue;
      if (c.type === "checkbox") { if (checked.has(`${c.name} ${c.value}`)) yield [c.name, c.value]; }
      else yield [c.name, typed[c.name] ?? (c.type === "select-one" ? "Free" : "")];
    }
  }
};
globalThis.HTMLFormElement = class { get elements() { return controls(); } };
const submit = () => {
  const form = find("form")[0];
  // An input named "elements" hides the form's own, as in a browser.
  form.elements = form.childNodes[0];
  let prevented = false;
  for (let at = form; at; at = at.parentNode) {
    for (const f of at.heard?.submit ?? []) f({ target: form, currentTarget: at, preventDefault() { prevented = true; } });
  }
  console.log(`${prevented} ${find("p")[0].childNodes[0]?.data ?? ""}`);
};
submit();
Object.assign(typed, { name: "Ada", age: "36", "address.city": "Oslo" });
submit();
checked.add("news on").add("tags b");
typed["address.zip"] = "0150";
submit();
"##,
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
                "true age: nothing was given",
                r#"true NewUser { name: "Ada", age: 36, height: None, news: false, plan: Free, tags: [], address: Address { city: "Oslo", zip: None } }"#,
                r#"true NewUser { name: "Ada", age: 36, height: None, news: true, plan: Free, tags: ["b"], address: Address { city: "Oslo", zip: Some(150) } }"#,
            ],
            "vdom {vdom}: {}",
            String::from_utf8_lossy(&node.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What `ayu:onform` is given takes what the form holds, of a type that is read.
#[test]
fn a_form_of_a_type_that_is_not_read_is_an_error() {
    let src = APP.replace(
        "struct NewUser derives Eq, Show, Json",
        "struct NewUser derives Eq, Show",
    );
    let e = ayu::check(&src).err().expect("an error");
    assert!(
        e.message.contains(
            "ayu:onform reads the form as a type that derives Json, and NewUser does not"
        ),
        "{}",
        e.message
    );
}

/// `onform`, `oncheck` and `onfile` look like HTML's and are not, so each is
/// refused with the word that is meant, and so is any other name under `ayu:`.
#[test]
fn a_word_of_ayus_own_is_written_with_its_prefix() {
    let own = "Ayu's own attributes are `ayu:oncheck`, `ayu:onfile` and `ayu:onform`";
    for (word, says) in [
        ("onform", "written `ayu:onform=${...}`"),
        ("oncheck", "written `ayu:oncheck=${...}`"),
        ("onfile", "written `ayu:onfile=${...}`"),
        ("ayu:form", own),
        ("ayu:onsubmit", own),
        ("ayu:", own),
    ] {
        let src = APP.replace("<form ayu:onform=", &format!("<form {word}="));
        assert_ne!(src, APP);
        let e = ayu::check(&src).err().expect("an error");
        assert!(
            e.message.contains(&format!("markup has no '{word}'")) && e.message.contains(says),
            "{word}: {}",
            e.message
        );
    }
}

/// A form that takes personal data is marked for what records the page, as an
/// input that takes it typed is; one that does not is not.
#[test]
fn a_form_of_personal_data_is_marked() {
    let dir = std::env::temp_dir().join(format!("ayu-forms-pii-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#"import "std/html"
import "std/json"

struct Contact derives Json { email: PII[String] }
struct User derives Json { name: String, contact: Option[Contact] }
struct Note derives Json { text: String }
enum Msg { Sent(Result[User, html.FormError]), Noted(Result[Note, html.FormError]) }

fn view() -> html.Html[Msg] = <main>
  <form ayu:onform=${Sent}><input name="name" aria-label="Name"/></form>
  <form ayu:onform=${Noted}><input name="text" aria-label="Text"/></form>
</main>

pub fn main() with Stdio { print(html.render(view())) }
"#;
    let app = dir.join("app.ayu");
    std::fs::write(&app, src).unwrap();
    let (ok, out, err) = ayu_cli(&["run", app.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "<main><form data-pii><input name=\"name\" aria-label=\"Name\"></form><form><input name=\"text\" aria-label=\"Text\"></form></main>\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

const BOXES: &str = r#"import "std/browser"
import "std/html"

struct Model { on: Bool, text: Option[String] }

enum Msg { Flip }

fn update(m: Model, msg: Msg) -> Model = match msg {
  Flip => Model { on: !m.on, text: if m.on { None } else { Some("drawn") } }
}

fn view(m: Model) -> html.Html[Msg] =
  <div>
    <button onclick=${Flip}>flip</button>
    <input type="checkbox" aria-label="On" checked=${m.on}/>
    <input aria-label="Text" value=${m.text}/>
  </div>

pub fn main() -> browser.App[Model, Msg] with Dom = browser.app(Model { on: true, text: Some("drawn") }, update, view)
"#;

/// A box checked or a text typed is a property, which taking the attribute away
/// leaves as it was: a box the app unchecks stayed checked.
#[test]
fn a_box_the_app_unchecks_is_unchecked() {
    let dir = std::env::temp_dir().join(format!("ayu-boxes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let app = dir.join("boxes.ayu");
    std::fs::write(&app, BOXES).unwrap();
    for vdom in [false, true] {
        let out = dir.join(if vdom { "vdom" } else { "web" });
        let mut args = vec![
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ];
        if vdom {
            args.push("--vdom");
        }
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{err}");
        assert!(!err.contains("not derived"), "{err}");
        std::fs::write(
            out.join("drive.mjs"),
            r##"
import { start } from "./ayu.js";
import { document, mount as element } from "./dom.js";
import { readFileSync } from "node:fs";
globalThis.document = document;
const mount = element();
const all = (n) => [n, ...n.childNodes.flatMap(all)];
Object.assign(Object.getPrototypeOf(mount), {
  addEventListener(kind, f) { ((this.heard ??= {})[kind] ??= []).push(f); },
});
await start(readFileSync(new URL("./boxes.wasm", import.meta.url)), mount);
const say = () => {
  const [box, text] = all(mount).filter((n) => n.tag === "input");
  console.log(`${Boolean(box.checked)} [${text.value ?? ""}]`);
};
say();
for (let i = 0; i < 2; i++) {
  const target = all(mount).find((n) => n.tag === "button");
  for (let at = target; at; at = at.parentNode) {
    for (const f of at.heard?.click ?? []) f({ target, currentTarget: at, preventDefault() {} });
  }
  say();
}
"##,
        )
        .unwrap();
        let node = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&node.stdout)
                .lines()
                .collect::<Vec<_>>(),
            ["true [drawn]", "false []", "true [drawn]"],
            "vdom {vdom}: {}",
            String::from_utf8_lossy(&node.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const SHOWN: &str = r#"import "std/browser"
import "std/html"

struct Model { digits: String, country: String, on: Bool, locked: Bool, ticks: Int }

enum Msg { Typed(String), Check(Bool), Tick, Move }

fn update(m: Model, msg: Msg) -> Model = match msg {
  Typed(s) => if s == "" || s.to_int().is_some() { Model { digits: s, country: m.country, on: m.on, locked: m.locked, ticks: m.ticks } } else { m }
  Check(on) => if m.locked { m } else { Model { digits: m.digits, country: m.country, on: on, locked: true, ticks: m.ticks } }
  Tick => Model { digits: m.digits, country: m.country, on: m.on, locked: m.locked, ticks: m.ticks + 1 }
  Move => Model { digits: m.digits, country: "Peru", on: m.on, locked: m.locked, ticks: m.ticks }
}

fn view(m: Model) -> html.Html[Msg] =
  <div>
    <button onclick=${Tick}>tick</button>
    <button onclick=${Move}>move</button>
    <input aria-label="Digits" value=${m.digits} oninput=${Typed}/>
    <input aria-label="Country" value=${m.country}/>
    <input aria-label="Once" type="checkbox" checked=${m.on} ayu:oncheck=${Check}/>
    <input aria-label="Heard" type="checkbox" ayu:oncheck=${Check}/>
    <input aria-label="Alone" type="checkbox" checked=${m.on}/>
    <p>${m.ticks}</p>
  </div>

pub fn main() -> browser.App[Model, Msg] with Dom = browser.app(Model { digits: "", country: "Japan", on: false, locked: false, ticks: 0 }, update, view)
"#;

/// Elsewhere, text an app refuses stays in the input, or what is typed in an
/// input the app does not hear is lost when another part of the page changes.
#[test]
fn an_input_the_app_hears_shows_its_state_and_another_what_was_typed() {
    let dir = std::env::temp_dir().join(format!("ayu-shown-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("shown.ayu");
    std::fs::write(
        &app,
        "import \"std/html\"\n\nfn box(on: Bool) -> html.Html[Int] = <input type=\"checkbox\" checked=${on}/>\n\npub fn main() with Stdio { print(html.render(box(true)) + html.render(box(false))) }\n",
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["run", app.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "<input type=\"checkbox\" checked><input type=\"checkbox\">\n"
    );
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    std::fs::write(&app, SHOWN).unwrap();
    for vdom in [false, true] {
        let out = dir.join(if vdom { "vdom" } else { "web" });
        let mut args = vec![
            "build",
            app.to_str().unwrap(),
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ];
        if vdom {
            args.push("--vdom");
        }
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{err}");
        assert!(!err.contains("not derived"), "{err}");
        std::fs::write(
            out.join("drive.mjs"),
            r##"
import { start } from "./ayu.js";
import { document, mount as element } from "./dom.js";
import { readFileSync } from "node:fs";
globalThis.document = document;
const mount = element();
const all = (n) => [n, ...n.childNodes.flatMap(all)];
Object.assign(Object.getPrototypeOf(mount), {
  addEventListener(kind, f) { ((this.heard ??= {})[kind] ??= []).push(f); },
});
await start(readFileSync(new URL("./shown.wasm", import.meta.url)), mount);
const tags = (t) => all(mount).filter((n) => n.tag === t);
const [digits, country, once, heard, alone] = tags("input");
for (const n of [once, heard, alone]) n.type = "checkbox";
const fire = (kind, target, more = {}) => {
  for (let at = target; at; at = at.parentNode) {
    for (const f of at.heard?.[kind] ?? []) f({ target, currentTarget: at, preventDefault() {}, ...more });
  }
};
const say = (what) => console.log(`${what}: [${digits.value}] [${country.value}] ${[once, heard, alone].map((n) => Boolean(n.checked)).join(" ")}`);
const type = (text, more) => { digits.value = text; fire("input", digits, more); };
country.value = "France";
fire("click", tags("button")[0]);
say("typed where the app does not hear");
type("12");
type("12a");
say("refused");
type("12k", { isComposing: true });
say("being composed");
fire("compositionend", digits);
say("composed");
heard.checked = true;
alone.checked = true;
once.checked = true;
fire("change", once);
say("checked");
once.checked = false;
fire("change", once);
heard.checked = false;
fire("change", heard);
alone.checked = false;
fire("click", tags("button")[0]);
say("unchecking refused");
fire("click", tags("button")[1]);
say("another value");
"##,
        )
        .unwrap();
        let node = std::process::Command::new("node")
            .arg(out.join("drive.mjs"))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&node.stdout)
                .lines()
                .collect::<Vec<_>>(),
            [
                "typed where the app does not hear: [] [France] false false false",
                "refused: [12] [France] false false false",
                "being composed: [12k] [France] false false false",
                "composed: [12] [France] false false false",
                "checked: [12] [France] true true true",
                "unchecking refused: [12] [France] true false false",
                "another value: [12] [Peru] true false false",
            ],
            "vdom {vdom}: {}",
            String::from_utf8_lossy(&node.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
