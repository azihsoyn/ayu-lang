// A web app's first page, drawn by the server (`browser.pages`, SPEC §10.4):
// `tests/data/pages_drawn.ayu` has what must not happen, as Ayu's own tests; here is
// what the browser does with the answers, and `examples/first_page` as a server
// sends it.
mod common;
use common::*;

fn node() -> bool {
    let there = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok();
    if !there {
        eprintln!("node is not installed: not running the page");
    }
    there
}

fn fresh(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-first-page-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_server_draws_each_persons_page_within_its_time() {
    let (ok, out, err) = ayu_cli(&["test", "tests/data/pages_drawn.ayu", "--explore", "20"]);
    assert!(ok && out.contains("10 passed"), "{out}{err}");
}

/// The page of the example is updated by code of its own, though a function
/// of a package makes its app; and with the server's answers it shows the order
/// at once, asking for nothing, and asks for the next page's as ever.
#[test]
fn the_page_goes_on_from_the_servers_answers() {
    const DRIVE: &str = r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
globalThis.window = {
  location: { href: "http://localhost/orders/7" },
  addEventListener() {}, removeEventListener() {},
  document: { addEventListener() {}, removeEventListener() {} },
};
const asked = [];
const fetch = async (url) => {
  asked.push(url);
  const text = '{"id":7,"customer":"asked","shipped":true}';
  return {
    status: 200, ok: true,
    headers: { get: () => "application/json" },
    arrayBuffer: async () => new TextEncoder().encode(text).buffer,
    text: async () => text,
  };
};
const wasm = readFileSync(new URL("./page.wasm", import.meta.url));
const show = (app) => app.html().replace(/ on\w+="\d+"/g, "");
const wait = () => new Promise((r) => setTimeout(r, 20));
const sent = (status, json, body) => [{ url: "/api/orders/7", status, json, body }];
const good = '{"id":7,"customer":"sent","shipped":false}';
// Known answers are there before anything is painted: with no wait.
const a = await start(wasm, null, { fetch, answers: sent(200, true, good) });
console.log(show(a), asked.length);
await wait();
console.log(show(a), asked.length);
// One that the server left to the browser is asked for.
const b = await start(wasm, null, { fetch, answers: [] });
console.log(show(b));
await wait();
console.log(show(b), asked.length);
// An error the server's API answered is shown as one that was asked for.
const c = await start(wasm, null, { fetch, answers: sent(404, false, "There is no such order.") });
await wait();
console.log(show(c), asked.length);
"#;
    if !node() {
        return;
    }
    let dir = fresh("answers");
    let (ok, _, err) = ayu_cli(&[
        "build",
        "examples/first_page/page",
        "--target",
        "web",
        "-o",
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    assert!(
        err.contains("the page is updated by its parts' own code"),
        "{err}"
    );
    std::fs::write(dir.join("drive.mjs"), DRIVE).unwrap();
    let out = std::process::Command::new("node")
        .arg(dir.join("drive.mjs"))
        .output()
        .unwrap();
    let order = |who: &str| {
        format!("<main><title>Order 7</title><h1>{who}</h1><button>Details</button></main>")
    };
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .collect::<Vec<_>>(),
        [
            format!("{} 0", order("sent")),
            format!("{} 0", order("sent")),
            "<main><title>Order 7</title><p>Loading...</p></main>".to_string(),
            format!("{} 1", order("asked")),
            "<main><title>Order 7</title><p>There is no such order.</p></main> 1".to_string(),
        ],
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
