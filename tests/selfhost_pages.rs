//! Pages updated by code of their own (SPEC §10.4), as `selfhost/typeck`
//! loads them (`selfhost/typeck/pages.ayu`) against `src/parts.rs`: the same
//! program must load to the same tree, with the same report.
//!
//! (A test binary of its own: the Rust compiler is told to write pages for
//! every program it loads after `derive_pages(true)`.)

mod tree;

use std::path::{Path, PathBuf};
use std::process::Command;
use tree::dump_program;

/// What the Rust compiler loads for the page at `path`, in the format of
/// `ayu run selfhost/typeck -- page`: the program, then what the build says
/// of its page; or the error.
fn rust_page(path: &Path) -> String {
    // (The report is the process's: one load at a time.)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let path = path.to_path_buf();
    // A page that may show a `PII` is type checked as it loads, on a stack
    // as deep as `ayu`'s.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            ayu::updates::derive_pages(true);
            let _ = ayu::updates::last_report();
            match ayu::package::load(&path, &mut Vec::new()) {
                Ok(p) => {
                    let said = ayu::updates::last_report().unwrap_or_else(|| "no page\n".into());
                    format!("{}{said}\n", dump_program(&p))
                }
                Err(e) => format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message),
            }
        })
        .unwrap()
        .join()
        .unwrap()
}

/// What `selfhost/typeck` loads for each of `files`, as `rust_page` writes
/// it.
fn selfhost_pages(files: &[PathBuf]) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(root)
        .args(["run", "selfhost/typeck", "--", "page"])
        .args(files)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    // Each file's part starts with a line `== path`.
    let mut parts: Vec<String> = Vec::new();
    for line in stdout.lines() {
        if line.starts_with("== ") {
            parts.push(String::new());
        } else if let Some(part) = parts.last_mut() {
            *part += line;
            *part += "\n";
        }
    }
    parts
}

/// The first difference in each of `files` that has one, and how many the
/// Ayu loader does not do yet (`todo`).
fn differences(files: &[PathBuf]) -> (Vec<String>, usize) {
    let ours = selfhost_pages(files);
    assert_eq!(ours.len(), files.len());
    let (mut diffs, mut todo) = (Vec::new(), 0);
    for (path, got) in files.iter().zip(&ours) {
        if got.starts_with("todo ") {
            todo += 1;
            continue;
        }
        let want = rust_page(path);
        if *got != want {
            let (n, (w, g)) = want
                .lines()
                .chain(std::iter::repeat("(end)"))
                .zip(got.lines().chain(std::iter::repeat("(end)")))
                .enumerate()
                .find(|(_, (w, g))| w != g)
                .unwrap();
            diffs.push(format!(
                "{}: line {n}:\n  rust: {w}\n  ayu:  {g}",
                path.display()
            ));
        }
    }
    (diffs, todo)
}

/// The pages of the repository's examples and tour.
fn repository_pages() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<PathBuf> = [
        "examples/counter.ayu",
        "examples/genui.ayu",
        "examples/todo",
        "tests/data/content.ayu",
        "tests/data/content_given.ayu",
        "tests/data/content_parts.ayu",
        "tests/data/content_several.ayu",
        "tests/data/events.ayu",
        "tests/data/js/app.ayu",
        "tests/data/js/numbers.ayu",
        "tests/data/tells.ayu",
        "tour/13-web-app.ayu",
        "tour/27-commands.ayu",
        "tour/28-subscriptions.ayu",
        "tour/29-pages.ayu",
    ]
    .iter()
    .map(|f| root.join(f))
    .collect();
    files.sort();
    files
}

#[test]
fn pages_agree_on_the_repository() {
    let (diffs, _) = differences(&repository_pages());
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

#[test]
fn pages_agree_on_edge_cases() {
    let cases = [
        // Not an app: nothing changes, and nothing is said.
        "pub fn main() -> Int = 0",
        // An app made elsewhere than in `main`.
        "import \"std/browser\"\nimport \"std/html\"\nfn view(n: Int) -> html.Html[Int] = <p>${n}</p>\nfn app() -> browser.App = browser.page_app(0, view, fn(a, b) { a })\npub fn main() -> browser.App = app()",
        // Its `view` worked out.
        "import \"std/browser\"\nimport \"std/html\"\nfn view(n: Int) -> html.Html[Int] = <p>${n}</p>\npub fn main() -> browser.App = browser.page_app(0, if true { view } else { view }, fn(a, b) { a })",
        // Its `view` is not the program's.
        "import \"std/browser\"\nimport \"std/html\"\npub fn main() -> browser.App = browser.page_app(0, html.text, fn(a, b) { a })",
        // Its `view` takes more than the app's value.
        "import \"std/browser\"\nimport \"std/html\"\nfn view(n: Int, m: Int) -> html.Html[Int] = <p>${n}</p>\npub fn main() -> browser.App = browser.page_app(0, view, fn(a, b) { a })",
        // A type's operation, of a type that takes arguments.
        "import \"std/browser\"\nimport \"std/html\"\nstruct M[T] { n: T }\nimpl M[T] { fn view(self) -> html.Html[M[T]] = <p>x</p> }\npub fn main() -> browser.App = browser.page_app(M { n: 0 }, M.view, fn(a, b) { a })",
        // What is between a part's tags, shown beside something else, in no
        // element of its own, twice, and worked out by a caller: drawn from
        // its value.
        r#"import "std/browser"
import "std/html"
struct Fold derives With { n: Int }
impl Fold {
  fn view(self, content: Array[html.Html[Fold]]) -> html.Html[Fold] = <p>it: ${content}</p>
}
struct Page derives With { n: Int, fold: Fold }
impl Page {
  fn view(self) -> html.Html[Page] = <main><Fold><button onclick=${with(n: n + 1)}>+</button>${n}</Fold></main>
}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page { n: 0, fold: Fold { n: 0 } }, Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"
struct Fold derives With { n: Int }
impl Fold {
  fn view(self, content: html.Html[Fold]) -> html.Html[Fold] = <p>${content}${content}</p>
}
struct Bold derives With { n: Int }
impl Bold {
  fn view(self, said: String, content: html.Html[Bold]) -> html.Html[Bold] {
    let it = content
    <b>${said}${it}</b>
  }
}
struct Page derives With { n: Int, fold: Fold, bold: Bold }
impl Page {
  fn view(self) -> html.Html[Page] = <main><Fold>${n}</Fold><Bold said="a"><i>${n}</i></Bold></main>
}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page { n: 0, fold: Fold { n: 0 }, bold: Bold { n: 0 } }, Page.view, fn(p, _u) { p })"#,
        // Given to a function as a value, and named by a `let`.
        r#"import "std/browser"
import "std/html"
fn wrap[M](kids: Array[Array[html.Html[M]]]) -> html.Html[M] = html.Element("p", [], html.children(kids))
struct Fold derives With { n: Int }
impl Fold {
  fn view(self, content: Array[html.Html[Fold]]) -> html.Html[Fold] = <div>${wrap([html.nodes(content)])}</div>
}
struct Bold derives With { n: Int }
impl Bold {
  fn view(self, said: String, content: html.Html[Bold]) -> html.Html[Bold] {
    let it = html.nodes(content)
    <b>${said}${it}</b>
  }
}
struct Page derives With { n: Int, fold: Fold, bold: Bold }
impl Page {
  fn view(self) -> html.Html[Page] = <main><Fold>${n}</Fold><Bold said="a"><i>${n}</i></Bold></main>
}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page { n: 0, fold: Fold { n: 0 }, bold: Bold { n: 0 } }, Page.view, fn(p, _u) { p })"#,
        // More children that listen than are looked for one after another.
        r#"import "std/browser"
import "std/html"
struct Page derives With { n: Int }
impl Page {
  fn view(self) -> html.Html[Page] =
    <form onsubmit=${with(n: 0)}>
      <button type="button" onclick=${with(n: 1)}>a</button><b>${n}</b><button type="button" onclick=${with(n: 2)}>b</button><i>text</i><button type="button" onclick=${with(n: 3)}>c</button>
      <button type="button" onclick=${with(n: 4)}>d</button><button type="button" onclick=${with(n: 5)}>e</button><button type="button" onclick=${with(n: 6)}>f</button><button type="button" onclick=${with(n: 7)}>g</button>
      <button type="button" onclick=${with(n: 8)}>h</button><button type="button" onclick=${with(n: 9)}>i</button><button type="button" onclick=${with(n: 10)}>j</button><ul>$for i in [1, 2] { <li><button type="button" onclick=${with(n: i)}>${i}</button></li> }</ul>
    </form>
}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page { n: 0 }, Page.view, fn(p, _u) { p })"#,
        // A part beside markup in a branch, with no element around the two.
        r#"import "std/browser"
import "std/html"
struct Edit derives With { n: Int }
impl Edit { fn view(self) -> html.Html[Edit] = <p><button onclick=${with(n: n + 1)}>+</button></p> }
struct Page derives With { open: Option[Edit], other: Edit, on: Bool }
impl Page {
  fn view(self) -> html.Html[Page] =
    <main>
      <p>$match open { Some(e) => { <Edit ${e} /> <button onclick=${with(open: None)}>close</button> } None => {} }</p>
      <p>$if on { <Edit ${other} /> <b>on</b> }</p>
    </main>
}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page { open: None, other: Edit { n: 0 }, on: true }, Page.view, fn(p, _u) { p })"#,
        // A loop with a key.
        r#"import "std/browser"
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
  browser.page_app(Page { rows: of([1, 2, 3, 4, 5]) }, view, fn(p, _) { p })"#,
        // A page made in a `let`, before the markup that holds it: kept.
        r#"import "std/browser"
import "std/html"

struct Model { n: Int }

enum Msg { Up }

fn update(m: Model, msg: Msg) -> Model = match msg {
  Up => Model { n: m.n + 1 }
}

fn view(m: Model) -> html.Html[Model] {
  let b: html.Html[Model] = <button onclick=${update(m, Up)}>${m.n}</button>
  <div><p>${m.n}</p>${b}</div>
}

pub fn main() -> browser.App[Model] with Dom = browser.page_app(Model { n: 0 }, view, fn(s, _) { s })"#,
        // Lets of a type's operation, with their types written, that read one
        // field each: each is worked out again only when its field changes.
        r#"import "std/browser"
import "std/html"

struct M derives With { n: Int, name: String }

impl M {
  fn view(self) -> html.Html[M] {
    let twice: Int = self.n * 2
    let hello: String = "hi ${self.name}"
    <div><p>${twice}</p><p>${hello}</p><button onclick=${self.with(n: self.n + 1)}>up</button></div>
  }
}

pub fn main() -> browser.App[M] with Dom = browser.page_app(M { n: 0, name: "a" }, M.view, fn(a, _) { a })"#,
        // A `var` in the page: its lets are worked out whole at every change.
        r#"import "std/browser"
import "std/html"

struct M derives With { n: Int }

fn view(m: M) -> html.Html[M] {
  var x = m.n
  x = x + 1
  <button onclick=${m.with(n: x)}>${x}</button>
}

pub fn main() -> browser.App[M] with Dom = browser.page_app(M { n: 0 }, view, fn(a, _) { a })"#,
        // Each way a let follows a list: a filter kept with its places for a
        // `$for`, its count, `map`, `any`, `all`, `sum_by`, folds that add and
        // keep the greatest, `sort_by(c).take(k)`, `sort_by(c).window(from, n)`,
        // a window of a filter, and a let that reads the list whole.
        r#"import "std/browser"
import "std/html"

struct Row derives Eq, With { id: Int, score: Int, done: Bool }

struct M derives With { rows: Array[Row], from: Int, k: Int }

fn view(m: M) -> html.Html[M] {
  let open = m.rows.filter(fn(r: Row) -> Bool { !r.done })
  let left = m.rows.filter(fn(r: Row) -> Bool { r.done }).len()
  let scores = m.rows.map(fn(r: Row) -> Int { r.score })
  let any_done = m.rows.any(fn(r: Row) -> Bool { r.done })
  let all_done = m.rows.all(fn(r: Row) -> Bool { r.done })
  let by_done: Array[Int] = m.rows.sum_by(2, fn(r: Row) -> Int { if r.done { 1 } else { 0 } }, fn(r: Row) -> Int { r.score })
  let total: Int = m.rows.fold(0, fn(a: Int, r: Row) -> Int { a + r.score })
  let best: Int = m.rows.fold(0, fn(a: Int, r: Row) -> Int { if r.score > a { r.score } else { a } })
  let top: Array[Row] = m.rows.sort_by(fn(a: Row, b: Row) -> Int { b.score - a.score }).take(m.k)
  let page: Array[Row] = m.rows.sort_by(fn(a: Row, b: Row) -> Int { a.id - b.id }).window(m.from, 3)
  let shown: Array[Row] = open.window(m.from, 2)
  let all_rows: Array[Row] = m.rows.reverse()
  <div>
    <p>${left} ${scores.len()} ${if any_done { 1 } else { 0 }} ${if all_done { 1 } else { 0 }} ${by_done.len()} ${total} ${best} ${top.len()} ${page.len()} ${shown.len()} ${all_rows.len()}</p>
    <ul>$for r in open key r.id { <li>${r.score}</li> }</ul>
    <button onclick=${m.with(rows: m.rows.push(Row { id: m.rows.len(), score: 3, done: false }))}>add</button>
    <button onclick=${m.with(from: m.from + 1)}>next</button>
  </div>
}

pub fn main() -> browser.App[M] with Dom = browser.page_app(M { rows: [], from: 0, k: 2 }, view, fn(a, _) { a })"#,
        // A filter only a window reads, kept in runs; a sorted let put where it
        // is read; a filter read whole, worked out once and shared.
        r#"import "std/browser"
import "std/html"

struct Row derives Eq, With { id: Int, score: Int }

struct M derives With { rows: Array[Row], from: Int }

fn view(m: M) -> html.Html[M] {
  let hits = m.rows.filter(fn(r: Row) -> Bool { r.score > 2 })
  let sorted = m.rows.sort_by(fn(a: Row, b: Row) -> Int { b.score - a.score })
  let first: Array[Row] = sorted.take(2)
  let n: Int = sorted.len()
  let w: Array[Row] = hits.window(m.from, 2)
  let both: Array[Row] = hits.concat(hits)
  <div>
    <p>${first.len()} ${n} ${w.len()} ${both.len()}</p>
    <button onclick=${m.with(rows: m.rows.push(Row { id: m.rows.len(), score: 3 }))}>add</button>
    <button onclick=${m.with(from: m.from + 1)}>next</button>
  </div>
}

pub fn main() -> browser.App[M] with Dom = browser.page_app(M { rows: [], from: 0 }, view, fn(a, _) { a })"#,
        // Elements without `Eq`: the filter is worked out again.
        r#"import "std/browser"
import "std/html"

struct Row derives With { id: Int, score: Int }

struct M derives With { rows: Array[Row], n: Int }

fn view(m: M) -> html.Html[M] {
  let big = m.rows.filter(fn(r: Row) -> Bool { r.score > m.n })
  <div>
    <p>${big.len()}</p>
    <button onclick=${m.with(n: m.n + 1)}>more</button>
  </div>
}

pub fn main() -> browser.App[M] with Dom = browser.page_app(M { rows: [], n: 0 }, view, fn(a, _) { a })"#,
        // Lets read through a function's loop: sums per group and in all, the
        // first k of a sorted list, and a loop that is not read so.
        r#"import "std/browser"
import "std/html"

struct Row derives Eq, With { id: Int, group: Int, score: Int }

struct M derives With { rows: Array[Row], n: Int }

fn totals(rows: Array[Row]) -> Array[Int] {
  var by = Array.filled(3, 0)
  var all = 0
  for r in rows {
    by = by.set(r.group, by.at(r.group) + r.score)
    all = all + r.score
  }
  by.push(all)
}

fn best(rows: Array[Row]) -> Array[Row] {
  let s = rows.sort_by(fn(a: Row, b: Row) -> Int { b.score - a.score })
  var out: Array[Row] = []
  for r in s {
    if out.len() < 2 {
      out = out.push(r)
    }
  }
  out
}

fn twice(rows: Array[Row]) -> Int {
  var n = 1
  for r in rows {
    n = n * 2
  }
  n
}

fn view(m: M) -> html.Html[M] {
  let sums: Array[Int] = totals(m.rows)
  let top: Array[Row] = best(m.rows)
  let t: Int = twice(m.rows)
  <div>
    <p>${sums.len()} ${top.len()} ${t}</p>
    <button onclick=${m.with(rows: m.rows.push(Row { id: m.rows.len(), group: 1, score: 3 }))}>add</button>
  </div>
}

pub fn main() -> browser.App[M] with Dom = browser.page_app(M { rows: [], n: 0 }, view, fn(a, _) { a })"#,
        // A page that shows a `PII` and takes one typed: those elements get
        // `data-pii` before the page's code is written.
        r#"import "std/browser"
import "std/html"

struct M derives With { email: PII[String], n: Int }

fn view(m: M) -> html.Html[M] =
  <div>
    <p>${m.email}</p>
    <p>${m.n}</p>
    <input aria-label="Email" oninput=${fn(s: PII[String]) { m.with(email: s) }}/>
  </div>

pub fn main() -> browser.App[M] with Dom = browser.page_app(M { email: PII.new("a@b"), n: 0 }, view, fn(a, _) { a })"#,
        // The same with a type error: it is left for the check to report, and
        // nothing is marked.
        r#"import "std/browser"
import "std/html"

struct M derives With { email: PII[String], n: Int }

fn view(m: M) -> html.Html[M] =
  <div>
    <p>${m.email}</p>
    <p>${m.n}</p>
    <input aria-label="Email" oninput=${fn(s: PII[String]) { m.with(email: s) }}/>
  </div>

fn wrong() -> Int = "no"

pub fn main() -> browser.App[M] with Dom = browser.page_app(M { email: PII.new("a@b"), n: 0 }, view, fn(a, _) { a })"#,
        // `$if`, events that ask the browser to act, and an `opened` that reads its address.
        r#"import "std/browser"
import "std/html"
import "std/url"

struct Model derives Eq, Show, With {
  editing: Bool
  lines: Array[Int]
}

impl Model {
  fn edit(self) -> Model with Dom {
    browser.focus("title")
    self.with(editing: true)
  }

  fn add(self) -> Model with Dom {
    let n = self.lines.len() + 1
    browser.scroll_to("line \"${n}\"")
    self.with(lines: self.lines.push(n))
  }

  fn lost(self) -> Model with Dom {
    browser.focus("outside")
    browser.scroll_to("outside")
    browser.focus("")
    self
  }

  fn title(self) -> Model with Dom {
    browser.focus("heading")
    self
  }
}

fn opened(m: Model, _: url.Url) -> Model with Dom = m.title()

fn view(m: Model) -> html.Html[Model] =
  <div>
    <h1 id="heading">Lines</h1>
    <button onclick=${m.edit()}>edit</button>
    <button onclick=${m.add()}>add</button>
    <button onclick=${m.lost()}>lost</button>
    <button onclick=${m.title()}>title</button>
    $if m.editing { <input id="title" value="a"/> }
    <ul>$for n in m.lines key n {<li id=${"line \"${n}\""}>${n}</li>}</ul>
  </div>

pub fn main() -> browser.App[Model] with Dom = browser.page_app(Model { editing: false, lines: [] }, view, opened)"#,
        // Parts with their own pages, a `match`, and a page given a function that gives a page.
        r#"import "std/browser"
import "std/html"
import "std/url"

struct Dialog derives With { is_open: Bool }

impl Dialog {
  fn new() -> Dialog = Dialog { is_open: false }

  fn open(self) -> Dialog = self.with(is_open: true)

  fn close(self) -> Dialog = self.with(is_open: false)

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
  p.with(rows: p.rows.concat([Row { id: p.next, label: "row ${p.next}", done: false }]), next: p.next + 1)

fn dropped(p: Page, id: Int) -> Page = p.with(rows: p.rows.filter(fn(r: Row) { r.id != id }))

fn flipped(p: Page, id: Int) -> Page =
  p.with(rows: p.rows.map(fn(r: Row) { if r.id == id { r.with(done: !r.done) } else { r } }))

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
      <input value=${text} oninput=${fn(s: String) -> Page { p.with(tab: Draft(s)) }}/>
      <span>${text.len()}</span>
    </p>
  Empty => <p>nothing</p>
}

fn view(p: Page) -> html.Html[Page] =
  <div>
    <button onclick=${added(p)}>add</button>
    <button onclick=${p.with(tab: Rows)}>rows</button>
    <button onclick=${p.with(tab: Draft(""))}>draft</button>
    <button onclick=${p.with(tab: Empty)}>empty</button>
    <p>${p.rows.len()} rows, next ${p.next}</p>
    ${p.confirm.view("Throw away?")}
    ${even(p.next).view(fn(n: Int) { <button onclick=${p.with(next: n + 1)}>${n} is even</button> })}
    ${tab(p)}
  </div>

fn opened(p: Page, _: url.Url) -> Page with Dom = p

pub fn main() -> browser.App[Page] with Dom =
  browser.page_app(Page { rows: [], next: 1, tab: Rows, confirm: Dialog.new() }, view, opened)"#,
        // Parts placed by tags, and `self`'s names; then what is refused.
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} mark="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Nope />
      <ul>$for r in shown key r.id { <li><Row ${r} mark="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row mark="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} marc="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} mark="-" mark="a" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(title: String) { with(title: title) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} mark="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn more(self) -> Page = self.with(n: self.n + 1)
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${more()}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} mark="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn more(a: Int) -> Int = a
fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let saving = 1 > 0
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} mark="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, other: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} mark="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
        r#"import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with(n: self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with(name: name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with(n: n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with(title: s) }}/>
      $if saving { <b>Saving</b> }
      <Counter />
      <ul>$for r in shown key r.id { <li><Row ${r} mark="-" /></li> }</ul>
      <ol>$for r in rows key r.id { <li><Row ${r} mark=${title} /></li> }</ol>
    </main>
  }
}

fn loose() -> html.Html[Counter] = <p><Counter /></p>
fn first() -> Page = Page {
  n: 0, title: "t", saving: true, counter: Counter { n: 5 }
  rows: [1, 2].map(fn(i: Int) -> Row { Row { id: i, name: "r${i}" } })
}

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })"#,
    ];
    // What a part gives its content, written in other ways, and refused.
    let given = [
        "<Each>${fn(k) { <p>${k}</p> }}</Each>",
        "<Each>${fn(k: Int) -> html.Html[Page] { <p>${k}</p> }}</Each>",
        "<Each>${fn(k) { if k > n { return <i>a</i> }\n <p>${k}</p> }}</Each>",
        "<Each>${fn(k) { let m = k + n\n <p>${m}</p> }}</Each>",
        "<Each>${fn(k) { \"${k}\" }}</Each>",
        "<Each content=${fn(self) { <p>a</p> }} />",
        "<Each>${row}</Each>",
        "<Each>${rows.at(0)}</Each>",
        "<Pair>${fn(a, b) { <p>${a} ${b}</p> }}</Pair>",
        "$for a in pairs key a.n { <Pair ${a}>${fn(a, b) { <p>${a} ${b} ${n}</p> }}</Pair> }",
        "<Each><p>a</p></Each>",
        "<Each>a</Each>",
        "<Each>a ${fn(k) { <p>${k}</p> }}</Each>",
        "<Each content=${<p>a</p>} />",
        "<Pair>a</Pair>",
        "<Fold>${fn(k) { <p>${k}</p> }}</Fold>",
        "<Many>${fn(k) { <p>${k}</p> }}</Many>",
        "<Many>a ${fn(k) { <p>${k}</p> }}</Many>",
        "<Each>${fn() { <p>a</p> }}</Each>",
        "<Pair>${fn(a) { <p>a</p> }}</Pair>",
        "<Plain>a</Plain>",
    ]
    .map(|markup| {
        format!(
            r#"import "std/browser"
import "std/html"
struct Fold {{}}
impl Fold {{ fn view(self, content: html.Html[Fold]) -> html.Html[Fold] = <div>${{content}}</div> }}
struct Many {{}}
impl Many {{ fn view(self, content: Array[html.Html[Many]]) -> html.Html[Many] = <div>${{content}}</div> }}
struct Each {{}}
impl Each {{ fn view(self, content: fn(Int) -> html.Html[Each]) -> html.Html[Each] = <div>${{content(1)}}</div> }}
struct Pair derives With {{ n: Int }}
impl Pair {{ fn view(self, content: fn(Int, Int) -> html.Html[Pair]) -> html.Html[Pair] = <div><button onclick=${{with(n: n + 1)}}>+</button>${{content(n, 2)}}</div> }}
struct Plain {{}}
impl Plain {{ fn view(self, content: Int) -> html.Html[Plain] = <hr /> }}
fn row(k: Int) -> html.Html[Page] = <p>${{k}}</p>
struct Page derives With {{ n: Int, pair: Pair, pairs: Array[Pair], rows: Array[fn(Int) -> html.Html[Page]] }}
impl Page {{ fn view(self) -> html.Html[Page] = <main><button onclick=${{with(n: n + 1)}}>+</button>{markup}</main> }}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ n: 0, pair: Pair {{ n: 0 }}, pairs: [], rows: [] }}, Page.view, fn(p, _u) {{ p }})"#
        )
    });
    // Lists that a `let` names, looped over beside something else.
    let loops = [
        "let shown = rows.filter(fn(r: Row) -> Bool { r.id > 1 })\n<main><h1>rows</h1> $for r in shown key r.id { <Row ${r} /> }</main>",
        "let few = rows.take(2)\nlet shown = few.reverse()\n<main><h1>rows</h1> $for r in shown key r.id { <p><Row ${r} /></p> }</main>",
        "let shown = rows\n<main>$if shown.len() > 1 { many } $for r in shown.take(1) key r.id { <Row ${r} /> } $for r in rows key r.id { <Row ${r} /> }</main>",
        "let shown = rows.map(fn(r: Row) -> Row { r })\n<main><h1>rows</h1> $for r in shown key r.id { <p>${r.id}</p> }</main>",
    ]
    .map(|body| {
        format!(
            r#"import "std/browser"
import "std/html"
struct Row derives With {{ id: Int }}
impl Row {{ fn view(self) -> html.Html[Row] = <button onclick=${{with(id: id + 1)}}>${{id}}</button> }}
struct Page derives With {{ rows: Array[Row] }}
impl Page {{
  fn view(self) -> html.Html[Page] {{
    {body}
  }}
}}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ rows: [] }}, Page.view, fn(p, _u) {{ p }})"#
        )
    });
    // Parts made of what a part gives, however that is worked out.
    let parts = [
        "<Each all=${rows}>${fn(r) { <Row ${r} key=${r.id} /> }}</Each>",
        "<Each all=${shown}>${fn(r) { <p><Row ${r} key=${r.id} /></p> }}</Each>",
        "<Each all=${shown}>${fn(r) { if r.id > 1 { <Row ${r} key=${r.id} /> } else { <p>one</p> } }}</Each>",
        "<Each all=${shown}>${fn(r) { if r.id > 1 { return <Row ${r} key=${r.id} /> }\n <p>one</p> }}</Each>",
        "<Each all=${shown}>${fn(r) { let k = r.id\n match k { 1 => <Row ${r} key=${r.id} />\n _ => <p>${k}</p> } }}</Each>",
        "<Each all=${shown}>${fn(r) { match r.id { 1 => { return <Row ${r} key=${r.id} /> }\n _ => {} }\n <Row ${r} key=${r.id} /> }}</Each>",
        "<Each all=${rows}>${fn(self) { <Row ${self} key=${self.id} /> }}</Each>",
        "<p>a</p> $for g in groups key g.id { <Each all=${g.rows}>${fn(r) { <Row ${r} key=${r.id} /> }}</Each> }",
        "<Each all=${rows}>${fn(r) { <Each all=${rows}>${fn(x) { <p>${x.id} <Row ${r} key=${r.id} /></p> }}</Each> }}</Each>",
        "<Each all=${rows}>${fn(r) { <Row ${r} /> }}</Each>",
        "<Each all=${rows.map(fn(r: Row) -> Row { r })}>${fn(r) { <Row ${r} key=${r.id} /> }}</Each>",
        "$for r in groups key r.id { <Each all=${if r.id > 1 { r.rows } else { rows }}>${fn(r) { <Row ${r} key=${r.id} /> }}</Each> }",
        "<Each all=${if rows.is_empty() { rows } else { shown }}>${fn(r) { <Row ${r} key=${r.id} /> }}</Each>",
    ]
    .map(|markup| {
        format!(
            r#"import "std/browser"
import "std/html"
struct Row derives With {{ id: Int }}
impl Row {{ fn view(self) -> html.Html[Row] = <button onclick=${{with(id: id + 1)}}>${{id}}</button> }}
struct Each {{}}
impl Each {{ fn view(self, all: Array[Row], content: fn(Row) -> html.Html[Each]) -> html.Html[Each] = <ul>$for x in all key x.id {{ <li>${{content(x)}}</li> }}</ul> }}
struct Group derives With {{ id: Int, rows: Array[Row] }}
struct Page derives With {{ rows: Array[Row], groups: Array[Group] }}
impl Page {{
  fn view(self) -> html.Html[Page] {{
    let shown = self.rows.filter(fn(r: Row) -> Bool {{ r.id > 1 }})
    <main>${{shown.len()}} {markup}</main>
  }}
}}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ rows: [], groups: [] }}, Page.view, fn(p, _u) {{ p }})"#
        )
    });
    // A component's CSS: its elements say whose they are, in its methods and
    // in a function that gives its page; or why the CSS cannot go on a page.
    let styled = [
        "pub fn style() -> html.Css = <style>\n    p { color: red }\n  </style>",
        "fn style() -> html.Css { <style></style> }",
        "fn style() -> html.Css = <style>a[b=\"}\"] { c: URL( 'x)' ) url(x\\){) } /* } */ \\} {}</style>",
        "fn style() -> html.Css = <style>p { color: red } }</style>",
        "fn style() -> html.Css = <style>p { color: rgb(1 }</style>",
        "fn style() -> html.Css = <style>p { color: red</style>",
        "fn style() -> html.Css = <style>p { a: url(b }</style>",
        "fn style() -> html.Css = <style>/* p</style>",
        "fn style() -> html.Css = <style>p { content: 'a\n }</style>",
        "fn style() -> html.Css = <style>p { color: ${n} }</style>",
        "fn style() -> html.Css = <style>@Import 'a.css';</style>",
        "fn style(self) -> html.Css = <style>p { }</style>",
        "fn style() -> html.Css = <style class=\"a\">p { }</style>",
        "fn style() -> html.Css = <p>a</p>",
        "fn style() -> html.Css = html.css(\"p { }\")",
        "fn look() -> html.Css = <style>p { }</style>",
        "fn style() -> html.Html[Card] = <style>p { }</style>",
    ]
    .map(|style| {
        format!(
            r#"import "std/browser"
import "std/html"
struct Card derives With {{ n: Int }}
impl Card {{
  fn view(self, content: Array[html.Html[Card]]) -> html.Html[Card] = <section>${{foot()}} ${{row(n)}} <div>${{content}}</div></section>
  fn foot(self) -> html.Html[Card] = if self.n > 1 {{ <p>${{n}}</p> }} else {{ <b>$for x in [1, 2] key x {{ <i>${{x}}</i> }}</b> }}
  {style}
}}
fn row(n: Int) -> html.Html[Card] = <button onclick=${{Card {{ n: n }}}}>${{n}}</button>
struct Page derives With {{ card: Card }}
impl Page {{ fn view(self) -> html.Html[Page] = <main><Card><p>given</p></Card></main> }}
pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page {{ card: Card {{ n: 0 }} }}, Page.view, fn(p, _u) {{ p }})"#
        )
    });
    // A page's `<head>`, and what does not go in it.
    let heads = [
        "fn head() -> html.Head = <head><title>A</title><link rel=\"icon\" href=\"./a.svg\" /><script src=\"./a.js\" defer></script></head>",
        "fn head() -> html.Head { <head></head> }",
        "fn head() -> html.Head = <head><script>a()</script></head>",
        "fn head() -> html.Head = <head><style>p { }</style></head>",
        "fn head() -> html.Head = <head><base href=\"/\" /></head>",
        "fn head() -> html.Head = <head><meta charset=\"utf-8\" /></head>",
        "fn head() -> html.Head = <head><p>a</p></head>",
        "fn head() -> html.Head = <head>a</head>",
        "fn head() -> html.Head = <head><title>a</title><title>b</title></head>",
        "fn head() -> html.Head = <head><title><b>a</b></title></head>",
        "fn head() -> html.Head = <head><title>${1}</title></head>",
        "fn head() -> html.Head = <head><link href=${\"./a.css\"} /></head>",
        "fn head() -> html.Head = <head>$if true { <title>a</title> }</head>",
        "fn head() -> html.Head = html.head()",
        "fn head(n: Int) -> html.Head = <head></head>",
        "fn top() -> html.Head = <head></head>",
    ]
    .map(|head| {
        format!(
            r#"import "std/browser"
import "std/html"
fn view(n: Int) -> html.Html[Int] = <p>${{n}}</p>
{head}
pub fn main() -> browser.App[Int] with Dom = browser.page_app(1, view, fn(n, _u) {{ n }})"#
        )
    });
    let cases: Vec<&str> = cases
        .into_iter()
        .chain(heads.iter().map(|s| &**s))
        .chain(styled.iter().map(|s| &**s))
        .chain(parts.iter().map(|s| &**s))
        .chain(loops.iter().map(|s| &**s))
        .chain(given.iter().map(|s| &**s))
        .collect();
    let dir = std::env::temp_dir().join(format!("ayu-selfhost-pages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = cases
        .iter()
        .enumerate()
        .map(|(i, src)| {
            let path = dir.join(format!("case{i}.ayu"));
            std::fs::write(&path, src).unwrap();
            path
        })
        .collect();
    let (diffs, todo) = differences(&files);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert_eq!(todo, 0, "every edge case is one the Ayu loader does");
}

/// An app that a function of a package makes, which `main` calls: its page has
/// code of its own, kept lets and `data-pii` as one that `main` makes has.
#[test]
fn pages_agree_on_an_app_made_in_a_package() {
    let dir = std::env::temp_dir().join(format!("ayu-selfhost-pages-in-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |path: &str, text: &str| {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "ayu.toml",
        "[package]\nname = \"split\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n",
    );
    write(
        "part/part.ayu",
        "import \"std/html\"\npub struct Fold derives With { open: Bool }\nimpl Fold { pub fn view(self) -> html.Html[Fold] = <button onclick=${with(open: !open)}>fold</button> }\n",
    );
    let shop = |view: &str, app: &str| {
        format!(
            r#"import "part"
import "std/browser"
import "std/html"
pub enum Kind {{ Small, Large }}
trait Named {{ fn name(self) -> String }}
impl Named for Kind {{ fn name(self) -> String = match self {{ Small => "small", Large => "large" }} }}
struct Row {{ id: Int, who: PII[String] }}
pub struct Shop derives With {{ rows: Array[Row], least: Int, kind: Kind, fold: part.Fold }}
fn first() -> Shop = Shop {{ rows: [], least: 0, kind: Small, fold: part.Fold {{ open: false }} }}
impl Shop {{
  fn view(self) -> html.Html[Shop] {{
    let shown = self.rows.filter(fn(r: Row) -> Bool {{ r.id > self.least }})
    <main><button onclick=${{with(least: least + 1)}}>${{shown.len()}} ${{kind.name()}}</button><ul>$for r in shown key r.id {{ <li>${{r.who}}</li> }}</ul><part.Fold ${{fold}} /></main>
  }}
}}
fn drawn(s: Shop) -> html.Html[Shop] = <p>${{s.least}}</p>
{view}
{app}
"#
        )
    };
    let made = "pub fn app() -> browser.App[Shop] with Dom = browser.page_app(first(), Shop.view, fn(s, _) { s })";
    write("shop/shop.ayu", &shop("", made));
    write(
        "plain/plain.ayu",
        &shop(
            "",
            "pub fn app(n: Int) -> browser.App[Shop] with Dom = browser.page_app(first().with(least: n), drawn, fn(s, _) { s })",
        ),
    );
    write(
        "over/over.ayu",
        "import \"shop\"\nimport \"std/browser\"\npub fn app() -> browser.App[shop.Shop] with Dom = shop.app()\n",
    );
    let mains = [
        (
            "a",
            "import \"shop\"\nimport \"std/browser\"\npub fn main() -> browser.App[shop.Shop] with Dom = shop.app()\n",
        ),
        (
            "b",
            "import \"plain\"\nimport \"std/browser\"\npub fn main() -> browser.App[plain.Shop] with Dom = plain.app(3)\n",
        ),
        (
            "c",
            "import \"over\"\nimport \"shop\"\nimport \"std/browser\"\npub fn main() -> browser.App[shop.Shop] with Dom = over.app()\n",
        ),
        // The main package asks the browser for something.
        (
            "d",
            "import \"shop\"\nimport \"std/browser\"\nfn there() with Dom = browser.go(\"/\")\npub fn main() -> browser.App[shop.Shop] with Dom { there()\n shop.app() }\n",
        ),
    ];
    let files: Vec<PathBuf> = mains
        .iter()
        .map(|(name, text)| {
            write(&format!("{name}/main.ayu"), text);
            dir.join(format!("{name}/main.ayu"))
        })
        .collect();
    let (diffs, todo) = differences(&files);
    let said: Vec<String> = files.iter().map(|f| rust_page(f)).collect();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert_eq!(todo, 0);
    for (i, own) in [(0, true), (1, true), (2, false), (3, true)] {
        assert!(
            said[i].contains(&format!("\"own_code\": {own}")),
            "{}",
            said[i]
        );
    }
    assert!(said[0].contains("data-pii"), "{}", said[0]);
    assert!(said[0].contains("page_app_still") && said[3].contains("page_app_here"));
}
