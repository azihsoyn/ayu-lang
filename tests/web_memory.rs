// What a page's memory comes to as it is used (SPEC §10.4): an event gives
// back what the page no longer shows. Run in Node.
mod common;
use common::*;

/// `count` clicks of `edit` on a page of 20,000 rows whose `view` works out
/// `lets` and shows `shown`: the bytes of its memory after a few, and after
/// all of them.
fn grown(name: &str, lets: &str, shown: &str, count: usize) -> Option<(u64, u64)> {
    let dir = std::env::temp_dir().join(format!("ayu-memory-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    let src = r#"
import "std/browser"
import "std/html"

struct Row derives Eq { id: Int, value: Int }
struct Page derives With { rows: Array[Row], edits: Int }

fn many() -> Array[Row] {
  var rows: Array[Row] = []
  for id in 0..20000 { rows = rows.push(Row { id: id, value: id * 7919 % 20011 }) }
  rows
}

impl Page {
  fn edit(self) -> Page {
    let i = self.edits * 7919 % self.rows.len()
    self.with_rows(self.rows.set(i, Row { id: i, value: self.edits * 31 % 20011 })).with_edits(self.edits + 1)
  }
}

fn view(p: Page) -> html.Html[Page] {
  LETS
  <div><button id="edit" onclick=${p.edit()}>edit</button><p>SHOWN</p></div>
}

pub fn main() -> browser.App[Page] with Dom =
  browser.page_app(Page { rows: many(), edits: 0 }, view, fn(p, _) { p })
"#;
    std::fs::write(&app, src.replace("LETS", lets).replace("SHOWN", shown)).unwrap();
    let out = dir.join("web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { readFileSync } from "node:fs";
import { start } from "./ayu.js";
let memory;
const instantiate = WebAssembly.instantiate;
WebAssembly.instantiate = async (...a) => {
  const made = await instantiate(...a);
  memory = (made.instance ?? made).exports.memory;
  return made;
};
const app = await start(readFileSync(new URL("./app.wasm", import.meta.url)));
const edit = Number(app.html().match(/onclick="(\d+)"/)[1]);
const count = Number(process.argv[2]);
for (let i = 0; i < 20; i++) app.dispatch(edit, "");
const few = memory.buffer.byteLength;
for (let i = 20; i < count; i++) app.dispatch(edit, "");
console.log(few, memory.buffer.byteLength);
"#,
    )
    .unwrap();
    let run = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .arg(count.to_string())
        .output();
    let Ok(run) = run else {
        eprintln!("no node: not running the web app");
        return None;
    };
    let said = String::from_utf8_lossy(&run.stdout).to_string();
    assert!(
        run.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let mut n = said.split_whitespace().map(|x| x.parse().unwrap());
    let both = (n.next().unwrap(), n.next().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
    Some(both)
}

/// A closure or a cache that keeps every version of a list alive: what `view`
/// worked out is kept from one event to the next, and only the last of it.
/// (Each event once kept the whole list it began with.)
#[test]
fn a_page_does_not_keep_the_lists_it_had() {
    let lets = "let hits = p.rows.filter(fn(r: Row) -> Bool { r.value % 2 == 0 })
  let sums = hits.sum_by(10, fn(r: Row) -> Int { r.id % 10 }, fn(r: Row) -> Int { r.value })";
    let Some((few, all)) = grown("lists", lets, "${hits.len()} ${sums.at(0)}", 300) else {
        return;
    };
    assert!(
        all <= few + (1 << 20),
        "{few} bytes after 20 events, {all} after 300"
    );
}

/// A sorted list is kept in runs of 64, which grow as rows are put in them:
/// each once took a freed copy of the whole list to grow into.
#[test]
fn the_runs_of_a_sorted_list_stay_small() {
    let lets = "let best = p.rows.sort_by(fn(a: Row, b: Row) -> Int { if a.value != b.value { b.value - a.value } else { a.id - b.id } }).take(10)";
    let Some((few, all)) = grown("sorted", lets, "${best.at(0).id}", 600) else {
        return;
    };
    assert!(
        all <= few + (2 << 20),
        "{few} bytes after 20 events, {all} after 600"
    );
}
