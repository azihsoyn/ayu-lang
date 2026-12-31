// JavaScript libraries from Ayu's code (SPEC §10.4): `import "./vendor/x.js"`,
// `js.Value`, `{ name: value }`, `ayu:mount`, `ayu:update` and `ayu:unmount`.
// Each test is named after a failure that other frameworks are known for.
mod common;
use common::*;

/// A library that keeps what is done with it.
const PINS: &str = include_str!("data/js/vendor/pins.js");

const APP: &str = include_str!("data/js/app.ayu");
const KEPT: &str = include_str!("data/js/kept.ayu");
const NUMBERS: &str = include_str!("data/js/numbers.ayu");

fn project(name: &str, app: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-js-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("vendor")).unwrap();
    std::fs::write(dir.join("app.ayu"), app).unwrap();
    std::fs::write(dir.join("vendor/pins.js"), PINS).unwrap();
    std::fs::write(
        dir.join("vendor/said.js"),
        include_str!("data/js/vendor/said.js"),
    )
    .unwrap();
    dir
}

/// What the page says as `script` drives it, from the page its parts' own
/// code changes and from the one drawn by `view`.
fn says(name: &str, script: &str, lines: &[&str]) {
    app_says(APP, name, script, lines);
}

fn app_says(app: &str, name: &str, script: &str, lines: &[&str]) {
    for vdom in [false, true] {
        let dir = project(&format!("{name}-{vdom}"), app);
        let (app, out) = (dir.join("app.ayu"), dir.join("web"));
        let mut args = vec!["build", app.to_str().unwrap(), "--target", "web"];
        args.extend(["-o", out.to_str().unwrap()]);
        if vdom {
            args.push("--vdom");
        }
        let (ok, _, err) = ayu_cli(&args);
        assert!(ok, "{err}");
        // `page.js` loads the file; here the test does.
        let page = std::fs::read_to_string(out.join("page.js")).unwrap();
        assert!(
            page.contains(r#"import * as js0 from "./vendor/pins.js";"#)
                && page.contains(r#"modules: { "./vendor/pins.js": js0 }"#),
            "{page}"
        );
        let driver = include_str!("common/page.mjs").replace(
            "root, { fetch,",
            "root, { fetch, modules: { \"./vendor/pins.js\": pins },",
        );
        let file = out.join("drive.mjs");
        std::fs::write(
            &file,
            format!(
                "import * as pins from \"./vendor/pins.js\";\n{driver}\nconst log = () => console.log(pins.log.splice(0).join(\"; \"));\n{script}"
            ),
        )
        .unwrap();
        let Ok(run) = std::process::Command::new("node").arg(&file).output() else {
            eprintln!("node is not installed: not running the web app");
            return;
        };
        let said = String::from_utf8_lossy(&run.stdout).to_string();
        let err = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "vdom: {vdom}\n{said}{err}");
        assert_eq!(said.lines().collect::<Vec<_>>(), lines, "vdom: {vdom}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// React's effect without a dependency list, which makes the chart again at
/// every render: here nothing but a value that the function reads has it run.
#[test]
fn an_update_runs_only_when_what_it_reads_has_changed() {
    says(
        "update",
        r#"
log();
click("n");
await wait(5);
log();
click("at");
await wait(5);
log();
say("page");
"#,
        &[
            r#"new DIV {"type":"board","for":[1,2],"data-x":{},"pins":[{"name":"a","at":1}]}"#,
            "",
            r#"moveTo [10]; moveTo {"at":1}"#,
            "page: - 1",
        ],
    );
}

/// The stale closure: a function given to a library once sees the values of
/// that time (React's `useEffect(..., [])`).
#[test]
fn a_function_given_to_a_library_sees_the_latest_value() {
    says(
        "stale",
        r#"
click("n");
click("n");
pins.Board.last.press(3);
await wait(5);
say("pressed");
pins.Board.last.press(4);
await wait(5);
say("again");
console.log(failures.length);
"#,
        &[
            "pressed: 3 - half on p nothing 7 3",
            "again: 4 - half on p nothing 7 4",
            "0",
        ],
    );
}

/// A leak: what a library made is left when the component goes, and its
/// events reach a component that is no longer there.
#[test]
fn what_was_made_is_undone_when_the_element_goes() {
    says(
        "undone",
        r#"
log();
click("n");
await wait(0);
click("open");
await wait(5);
log();
pins.Board.last.press(9);
await wait(5);
click("open");
await wait(5);
log();
say("shown again");
console.log(failures.length);
"#,
        &[
            r#"new DIV {"type":"board","for":[1,2],"data-x":{},"pins":[{"name":"a","at":1}]}"#,
            "close 1; remove",
            r#"new DIV {"type":"board","for":[1,2],"data-x":{},"pins":[{"name":"a","at":1}]}"#,
            "shown again: - 1",
            "0",
        ],
    );
}

#[test]
fn a_test_and_a_server_draw_the_page_without_javascript() {
    let dir = project("test", APP);
    let (ok, out, err) = ayu_cli(&["test", dir.join("app.ayu").to_str().unwrap()]);
    assert!(ok && out.contains("2 passed"), "{out}{err}");
    // What does need JavaScript says so.
    let needs = format!(
        "{APP}\ntest \"needs a browser\" with Dom {{ let _ = first().board.open(js.of({{}})) }}\n"
    );
    std::fs::write(dir.join("app.ayu"), needs).unwrap();
    let (ok, out, err) = ayu_cli(&["test", dir.join("app.ayu").to_str().unwrap()]);
    assert!(
        !ok && format!("{out}{err}").contains("needs a browser"),
        "{out}{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_is_wrong_is_said_where_it_is() {
    let all = |from: &str, to: &str| {
        assert!(APP.contains(from), "{from}");
        APP.replacen(from, to, 1)
    };
    let cases = [
        (
            all("\"./vendor/pins.js\"", "\"./vendor/none.js\""),
            "\"./vendor/none.js\" is not there",
        ),
        (
            all("\"./vendor/pins.js\"", "\"../pins.js\" as pins"),
            "\"../pins.js\" is outside the project",
        ),
        (
            all("\"./vendor/pins.js\"", "\"https://x.example/pins.js\""),
            "is not a file of the project",
        ),
        (
            all("ayu:mount=${open} ", ""),
            "`ayu:update` goes with `ayu:mount`",
        ),
        (
            all("ayu:mount=${open}", "ayu:mount=${1}"),
            "`ayu:mount` takes a function of the component by its name",
        ),
        (
            all("onPress: Board.pressed", "onPress: show"),
            "JavaScript cannot be given a fn(Option[Int]) -> String",
        ),
        (all("for: [1, 2]", "type: [1, 2]"), "'type' is given twice"),
        // Personal data does not reach a script that others wrote.
        (
            all("pins: self.pins", "pins: PII.new(\"a@b.example\")"),
            "which holds a PII; take the value out with `.expose()`",
        ),
        // Ayu's own names are written as before.
        (
            all("fn place(self)", "fn thePlace(self)"),
            "`thePlace` is not a name",
        ),
        (
            all(
                "n: Int, said: String }",
                "n: Int, said: String, lastOne: Int }",
            ),
            "`lastOne` is not a name",
        ),
    ];
    let dir = project("wrong", APP);
    let app = dir.join("app.ayu");
    for (src, says) in cases {
        std::fs::write(&app, src).unwrap();
        let (ok, out, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        assert!(!ok && err.contains(says), "wanted {says:?}:\n{out}{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An error in one component that takes the whole page away (React's, from an
/// effect with no error boundary): it is said once, the component's own
/// buttons and the others go on, and what was made is still undone.
#[test]
fn an_error_of_the_library_does_not_stop_the_page() {
    says(
        "error",
        r#"
log();
click("fail");
await wait(5);
console.log(failures.length, failures.join().replace(/^.*?(?=noSuch)/, ""));
click("n");
click("at");
pins.Board.last.press(3);
await wait(5);
say("goes on");
log();
click("open");
await wait(5);
log();
click("open");
await wait(5);
log();
console.log(failures.length);
"#,
        &[
            r#"new DIV {"type":"board","for":[1,2],"data-x":{},"pins":[{"name":"a","at":1}]}"#,
            "1 noSuchFunction is not a function of the JavaScript value it is called on (at app.ayu:29 Board.move)",
            "goes on: - 1",
            "",
            "close 0; remove",
            r#"new DIV {"type":"board","for":[1,2],"data-x":{},"pins":[{"name":"a","at":1}]}"#,
            "1",
        ],
    );
}

/// A cleanup that is forgotten: React's effect that returns nothing, whose
/// charts pile up, and nothing says so.
#[test]
fn lint_finds_an_element_that_nothing_undoes() {
    let dir = project("lint", APP);
    let app = dir.join("app.ayu");
    let lint = |src: &str| {
        std::fs::write(&app, src).unwrap();
        ayu::lint::lint(&app)
            .unwrap()
            .into_iter()
            .filter(|f| f.rule.name == "no_unmount")
            .map(|f| format!("{}: {}", f.span.line, f.message))
            .collect::<Vec<_>>()
    };
    assert_eq!(lint(APP), [""; 0]);
    let left = APP.replacen(" ayu:unmount=${close}", "", 1);
    assert_ne!(left, APP);
    assert_eq!(
        lint(&left),
        [
            "14: nothing undoes what `ayu:mount=${open}` makes when the element goes: add `ayu:unmount=${...}`, a function that calls what the library has for it (`destroy()`, `remove()`), or `@allow(no_unmount)` where there is nothing to undo"
        ]
    );
    let view = "  fn view(self) -> html.Html[Board]";
    assert!(left.contains(view));
    let allowed = left.replace(view, &format!("  @allow(no_unmount)\n{view}"));
    assert_eq!(lint(&allowed), [""; 0]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Numbers sent as text lose what JSON has no word for (`NaN` is `null`), and
/// an array made again with the same numbers is drawn again. Numbers are a
/// plain array, on which a library's `Array.isArray` and `push` work.
#[test]
fn numbers_and_bytes_come_as_they_are() {
    app_says(
        NUMBERS,
        "numbers",
        r#"
log();
click("n");
click("same");
await wait(5);
log();
click("one");
await wait(5);
log();
click("turned");
await wait(5);
log();
click("none");
await wait(5);
log();
console.log(failures.join());
"#,
        &[
            "Array 1.5 -0 NaN 1e+300 | Array 9007199254740991 -1 | Uint8Array 97 195 169 | Array 1.5 2",
            "",
            "Array 2.5 -0 NaN 1e+300 | Array 9007199254740991 -1 | Uint8Array 97 195 169 | Array 1.5 2",
            "Array 2.5 -0 NaN 1e+300 | Array -1 9007199254740991 | Uint8Array 97 195 169 | Array 1.5 2",
            "Array  | Array -1 9007199254740991 | Uint8Array  | Array 1.5 2",
            "",
        ],
    );
    let dir = project("numbers-test", NUMBERS);
    let (ok, out, err) = ayu_cli(&["test", dir.join("app.ayu").to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An error in the middle of a function that JavaScript calls: what it would
/// have made of `undefined` is not the component's next value.
#[test]
fn a_call_that_fails_half_way_changes_nothing() {
    says(
        "half",
        r#"
pins.Board.last.options.onPress({ get index() { throw new Error("no index"); }, half: 0.5 });
await wait(5);
console.log(failures.join());
say("as it was");
click("n");
say("goes on");
"#,
        &[
            "Error: no index (at app.ayu:47 Board.pressed)",
            "as it was: - 0",
            "goes on: - 1",
        ],
    );
}

/// React's ref whose parts have to be kept in step by hand: what `ayu:mount`
/// gives is of a type of the program's own, and `ayu:update` gives the next.
#[test]
fn what_is_kept_is_a_value_of_the_program_s_own_type() {
    app_says(
        KEPT,
        "kept",
        r#"
log();
click("n");
await wait(5);
log();
click("more");
await wait(5);
log();
click("same");
await wait(5);
log();
click("open");
await wait(5);
log();
console.log(failures.join());
"#,
        &[
            "new DIV {}",
            "",
            "remove a; remove b; moveTo \"a\"",
            "remove a; remove b; remove p2; moveTo \"a\"",
            "remove p2; remove b; remove a; close 2; remove",
            "",
        ],
    );
}

/// A leak: each update makes values and lets the last ones go, and the page
/// still has them all. And the other way: a value that a function has, let go
/// of with the update that made it, so that the function finds another.
#[test]
fn values_that_nothing_keeps_are_let_go_of() {
    app_says(
        KEPT,
        "leak",
        r#"
import v8 from "node:v8";
import vm from "node:vm";
v8.setFlagsFromString("--expose-gc");
const gc = vm.runInNewContext("gc");
const settled = async () => { for (let i = 0; i < 4; i++) { gc(); await wait(5); } };
for (let i = 0; i < 100; i++) { click("same"); await wait(0); }
await settled();
console.log(pins.left());
pins.Pin.last(1);
await wait(5);
say("pressed");
click("open");
pins.Pin.last = null;
await settled();
console.log(pins.left(), failures.join());
"#,
        &["2", "pressed: b 1", "0 "],
    );
}

/// An error half way through an update: what was kept before it is what is
/// undone, not what the update would have made of `undefined`.
#[test]
fn an_update_that_fails_keeps_what_there_was() {
    app_says(
        KEPT,
        "kept-error",
        r#"
log();
click("more");
await wait(5);
log();
click("bad");
await wait(5);
log();
console.log(failures.length);
click("open");
await wait(5);
log();
console.log(failures.length);
"#,
        &[
            "new DIV {}",
            "remove a; remove b; moveTo \"a\"",
            "remove a; remove b; remove p2",
            "1",
            "remove a; remove b; remove p2; close 1; remove",
            "1",
        ],
    );
}

#[test]
fn functions_that_do_not_agree_on_what_is_kept_are_an_error() {
    let dir = project("agree", KEPT);
    let app = dir.join("app.ayu");
    let cases = [
        (
            "fn close(self, drawn: Drawn) with Dom",
            "fn close(self, drawn: js.Value) with Dom",
            "14:65: type mismatch: expected Option[fn(Board, Drawn) with Dom], found Option[fn(Board, std/js.Value) with Dom]",
        ),
        (
            "fn change(self, drawn: Drawn) -> Drawn with Dom {",
            "fn change(self, drawn: Drawn) -> Int with Dom {\n    return 1",
            "14:43: type mismatch: expected Option[fn(Board, Drawn) -> Drawn with Dom], found Option[fn(Board, Drawn) -> Int with Dom]",
        ),
    ];
    for (from, to, says) in cases {
        assert!(KEPT.contains(from));
        std::fs::write(&app, KEPT.replacen(from, to, 1)).unwrap();
        let (ok, out, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        assert!(!ok && err.contains(says), "wanted {says:?}:\n{out}{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
