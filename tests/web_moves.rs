// The rows of a list that change places (`$for ... key`, SPEC §10.4) are moved
// without being taken out of the page, where the browser can (`moveBefore`).
// Named after the failure other frameworks are known for: a keyed list that
// is sorted loses the focus, and what a frame in it shows.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"

struct Row derives Eq { id: Int }
struct Page derives With { rows: Array[Row] }

fn of(ids: Array[Int]) -> Array[Row] = ids.map(fn(i: Int) -> Row { Row { id: i } })

fn view(p: Page) -> html.Html[Page] =
  <main>
    <button id="turned" onclick=${p.with(rows: of([5, 4, 3, 2, 1]))}>a</button>
    <button id="swapped" onclick=${p.with(rows: p.rows.set(1, p.rows.at(3)).set(3, p.rows.at(1)))}>b</button>
    <button id="mixed" onclick=${p.with(rows: of([1, 7, 5, 2, 8]))}>c</button>
    <button id="sorted" onclick=${p.with(rows: p.rows.sort_by(fn(a: Row, b: Row) -> Int { a.id - b.id }))}>d</button>
    <ul>$for r in p.rows key r.id { <li>${r.id}</li> }</ul>
  </main>

pub fn main() -> browser.App[Page] with Dom =
  browser.page_app(Page { rows: of([1, 2, 3, 4, 5]) }, view, fn(p, _) { p })
"#;

const DRIVE: &str = r#"
let moved = 0, taken = 0;
const insert = Node_.prototype.insertBefore;
if (CAN) {
  Node_.prototype.moveBefore = function (c, ref) {
    if (c.parentNode !== this) throw new Error("moveBefore of what is not there");
    moved++;
    insert.call(this, c, ref);
  };
  Node_.prototype.insertBefore = function (c, ref) {
    if (c.parentNode === this && c.tag) taken++;
    return insert.call(this, c, ref);
  };
}
const rows = () => {
  let ul;
  const go = (n) => { if (n.tag === "ul") ul = n; n.childNodes.forEach(go); };
  go(root);
  return ul.childNodes.filter((n) => n.tag === "li");
};
for (const op of ["turned", "swapped", "mixed", "sorted"]) {
  const were = new Map(rows().map((n) => [text(n), n]));
  moved = 0;
  click(op);
  const now = rows();
  const same = now.every((n) => !were.has(text(n)) || were.get(text(n)) === n);
  console.log(op, now.map(text).join(""), same, moved > 0 === CAN, taken);
}
console.log(failures.length);
"#;

fn drive(name: &str, flags: &[&str], can: bool) {
    let dir = std::env::temp_dir().join(format!("ayu-moves-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("app.ayu");
    std::fs::write(&app, APP).unwrap();
    let out = dir.join("web");
    let mut args = vec!["build", app.to_str().unwrap(), "--target", "web", "-o"];
    args.push(out.to_str().unwrap());
    args.extend(flags);
    let (ok, _, err) = ayu_cli(&args);
    assert!(ok, "{err}");
    let file = out.join("drive.mjs");
    let page = include_str!("common/page.mjs");
    std::fs::write(&file, format!("{page}\nconst CAN = {can};\n{DRIVE}")).unwrap();
    let Ok(run) = std::process::Command::new("node").arg(&file).output() else {
        eprintln!("no node: not running the web app");
        return;
    };
    let said = String::from_utf8_lossy(&run.stdout).to_string();
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        [
            "turned 54321 true true 0",
            "swapped 52341 true true 0",
            "mixed 17528 true true 0",
            "sorted 12578 true true 0",
            "0",
        ],
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn a_sorted_list_keeps_the_focus_and_its_frames() {
    drive("can", &[], true);
}

#[test]
fn a_sorted_list_keeps_the_focus_with_a_page_drawn_by_view() {
    drive("vdom", &["--vdom"], true);
}

#[test]
fn a_browser_that_cannot_move_puts_the_rows_in_order() {
    drive("cannot", &[], false);
}
