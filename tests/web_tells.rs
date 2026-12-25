// A part that tells the page that holds it (SPEC §10.4): `view` takes a
// function that gives nothing, the page writes there its own next value, and
// a part's `key` tells it from another in the same place.
mod common;
use common::*;

const APP: &str = include_str!("data/tells.ayu");

fn dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-tells-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_trial_tells_the_page() {
    let (ok, out, err) = ayu_cli(&["test", "tests/data/tells.ayu"]);
    assert!(ok, "{out}{err}");
}

/// The page's own code, `view` and the compiler in Ayu do the same.
#[test]
fn the_page_does_what_the_trial_does() {
    // The buttons in order: edit 1, edit 2, then mid, top, later and only of
    // each leaf, then save and close.
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const asked = [];
const fetch = (url) => new Promise((resolve) => asked.push([url, (status, text) => resolve({
  status, ok: status === 200,
  headers: { get: () => "application/json" },
  arrayBuffer: async () => new TextEncoder().encode(text).buffer,
  text: async () => text,
})]));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const answer = async (what, status, text) => {
  const i = asked.findIndex(([url]) => url.includes(what));
  asked.splice(i, 1)[0][1](status, text);
  await wait(10);
};
const app = await start(readFileSync(new URL("./app.wasm", import.meta.url)), null, { fetch });
const say = () => console.log(app.html().replace(/<button.*?<\/button>/gs, "").replace(/<[^>]*>/g, " ").replace(/\s+/g, " ").trim());
const press = async (i) => { app.dispatch(i); await wait(1); };
await press(6); say();
await press(7); await answer("look", 200, "5"); say();
await press(8); await press(6); await press(9); say();
await answer("put", 200, "1000"); await answer("look", 200, "6"); say();
await press(0); await press(10); say();
await press(1); await answer("put", 200, "9"); say();
await press(11); say();
await press(0); await press(10); await answer("put", 200, "9"); say();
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
                "top 0 asked 0 mid 20 10 21",
                "top 21 asked 5 mid 20 10 22",
                "top 21 asked 5 mid 49 10 23",
                "top 1021 asked 11 mid 49 10 123",
                "top 1021 asked 11 mid 49 10 123 edit 1 saving",
                "top 1021 asked 11 mid 49 10 123 edit 2",
                "top 1021 asked 11 mid 49 10 123",
                "top 1030 asked 11 mid 49 10 123",
            ],
            "{flags:?}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_is_not_the_pages_next_value_does_not_compile() {
    let dir = dir("refused");
    let app = dir.join("app.ayu");
    let page = |markup: &str| {
        format!(
            "import \"std/html\"\nstruct Part derives With {{ n: Int }}\nimpl Part {{\n  fn view(self, on: fn(Int) with Dom) -> html.Html[Part] = <button onclick=${{on(n)}}>x</button>\n}}\nstruct Page derives With {{ part: Part, m: Int }}\nimpl Page {{\n  fn view(self) -> html.Html[Page] = <main>{markup}</main>\n}}\n"
        )
    };
    let check = |src: &str| {
        std::fs::write(&app, src).unwrap();
        let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        (ok, err)
    };
    for fine in [
        "<Part on=${fn(k) { with(m: k) }} />",
        "<Part on=${fn(k: Int) { with(m: k) }} />",
        "<Part on=${with(m: 1)} />",
        "<Part key=${part.n} on=${fn(_k) {}} />",
    ] {
        let (ok, err) = check(&page(fine));
        assert!(ok, "{fine}: {err}");
    }
    for (markup, says) in [
        (
            "<Part on=${fn(k) { k }} />",
            "gives the page's value after it, a Page, and this gives a Int",
        ),
        ("<Part on=${m} />", "a Page, and this gives a Int"),
        ("<Part />", "<Part> needs `on`"),
        (
            "<Part ${Part { n: 1 }} on=${fn(k) { with(m: k) }} />",
            "is no part of the page's value: show one of the page's fields",
        ),
        (
            "<Part key=${m} on=${fn(k) { with(m: k) }} />",
            "a part's `key` is worked out from the part it shows",
        ),
    ] {
        let (ok, err) = check(&page(markup));
        assert!(!ok && err.contains(says), "{markup}: {err}");
    }
    // Where there is no page to tell.
    let alone = page("x").replace(
        "impl Page {",
        "fn drawn(p: Part) -> String = html.render(<Part ${p} on=${fn(_k) {}} />)\nimpl Page {",
    );
    let (ok, err) = check(&alone);
    assert!(
        !ok && err.contains("a part tells something to the page it is placed in"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
