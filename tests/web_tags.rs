// `<Counter />` and `self`'s names in markup (SPEC §10.4). A tag is the call of
// its part's `view`, and a name the field or method of `self`: the page is the
// one the program could have written out, and what does not say what it shows
// does not compile.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self, by: Int) -> Counter = self.with_n(self.n + by)
  fn view(self) -> html.Html[Counter] = <p><button onclick=${add(1)}>count</button> ${n}</p>
}

struct Row derives With { id: Int, name: String }

impl Row {
  fn view(self, mark: String) -> html.Html[Row] =
    <span>${mark}${name}<button onclick=${with_name(name + "!")}>${"row ${id}"}</button></span>
}

struct Page derives With { n: Int, title: String, saving: Bool, counter: Counter, rows: Array[Row] }

impl Page {
  fn view(self) -> html.Html[Page] {
    let shown = self.rows.filter(fn(r: Row) -> Bool { r.id > 0 })
    <main>
      <button onclick=${with_n(n + 1)}>+1</button>
      <i>${n}</i>
      <input aria-label="title" value=${title} oninput=${fn(s: String) { with_title(s) }}/>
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

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _u) { p })

"#;

const TEST: &str = r#"
test "tags" with Dom {
  let t = browser.trial(first(), Page.view, fn(p: Page, _u) { p }, "/")
  let u = t.click("+1").click("count").fill("title", "new")
  assert_eq(u.value().n, 1)
  assert_eq(u.value().counter.n, 6)
  assert_eq(u.value().title, "new")
}
"#;

/// The same page, written out.
fn written_out() -> String {
    let mut src = APP.to_string();
    for (from, to) in [
        ("<Counter />", "${self.counter.view()}"),
        ("<Row ${r} mark=\"-\" />", "${r.view(\"-\")}"),
        ("<Row ${r} mark=${title} />", "${r.view(self.title)}"),
        ("${add(1)}", "${self.add(1)}"),
        ("${with_n(n + 1)}", "${self.with_n(self.n + 1)}"),
        ("$if saving", "$if self.saving"),
        ("value=${title}", "value=${self.title}"),
        ("{ with_title(s) }", "{ self.with_title(s) }"),
        ("in rows key", "in self.rows key"),
        ("${mark}${name}", "${mark}${self.name}"),
        ("with_name(name + ", "self.with_name(self.name + "),
        ("row ${id}", "row ${self.id}"),
        ("${n}", "${self.n}"),
    ] {
        assert!(src.contains(from), "{from}");
        src = src.replace(from, to);
    }
    src
}

fn dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-tags-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_tag_is_a_part_and_a_name_is_selfs() {
    let dir = dir("trial");
    let app = dir.join("app.ayu");
    std::fs::write(&app, format!("{APP}{TEST}")).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// It costs a page nothing: the module is the same to the byte.
#[test]
fn the_module_is_that_of_the_page_written_out() {
    let dir = dir("same");
    for flags in [&[][..], &["--vdom"][..]] {
        let built = [APP.to_string(), written_out()].map(|src| {
            let (app, out) = (dir.join("app.ayu"), dir.join("web"));
            std::fs::write(&app, src).unwrap();
            let mut args = vec!["build", app.to_str().unwrap(), "--target", "web", "-o"];
            args.push(out.to_str().unwrap());
            args.extend(flags);
            let (ok, _, err) = ayu_cli(&args);
            assert!(ok, "{flags:?}: {err}");
            std::fs::read(out.join("app.wasm")).unwrap()
        });
        assert!(built[0] == built[1], "{flags:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A type and its function may be another package's.
#[test]
fn a_part_of_another_package_is_a_tag() {
    let dir = dir("package");
    std::fs::create_dir_all(dir.join("ui")).unwrap();
    std::fs::write(
        dir.join("ui/ui.ayu"),
        "import \"std/html\"\npub struct Counter derives With { n: Int }\nimpl Counter {\n  pub fn new() -> Counter = Counter { n: 0 }\n  pub fn view(self) -> html.Html[Counter] = <b>${n}</b>\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ayu"),
        "import \"std/html\"\nimport \"ui\"\nstruct Page derives With { counter: ui.Counter }\nimpl Page {\n  fn view(self) -> html.Html[Page] = <p><ui.Counter /></p>\n}\npub fn main() with Stdio { print(html.render(Page { counter: ui.Counter.new() }.view())) }\n",
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["run", dir.join("main.ayu").to_str().unwrap()]);
    assert!(ok, "{err}");
    assert_eq!(out.trim(), "<p><b>0</b></p>");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A name bound in the markup is seen beside its use, and is what it says;
/// the lint says that `self` has the name too. One from outside is an error.
#[test]
fn a_name_bound_in_markup_hides_selfs_and_lint_says_so() {
    let dir = dir("hides");
    let app = dir.join("app.ayu");
    let near = "fn(title: String) { with_title(title) }";
    let src = format!("{APP}{TEST}").replace("fn(s: String) { with_title(s) }", near);
    assert!(src.contains(near));
    let lint = |src: &str| {
        std::fs::write(&app, src).unwrap();
        let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
        assert!(ok, "{out}{err}");
        let found = ayu::lint::lint(&app).unwrap();
        found
            .into_iter()
            .filter(|f| f.rule.name == "hides_field")
            .map(|f| f.message)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        lint(&src),
        [
            "`title` here is the name bound in this markup, not the field `title` of `Page`: give it another name, or write `self.title` for the field"
        ]
    );
    let view = "  fn view(self) -> html.Html[Page] {";
    assert!(src.contains(view));
    let allowed = src.replace(view, &format!("  @allow(hides_field)\n{view}"));
    assert_eq!(lint(&allowed), [""; 0]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What does not say which value it shows, or which of two names it means.
#[test]
fn what_is_not_clear_does_not_compile() {
    let dir = dir("refused");
    let app = dir.join("app.ayu");
    let two = [
        ("counter: Counter,", "counter: Counter, other: Counter,"),
        (
            "counter: Counter { n: 5 }",
            "counter: Counter { n: 5 }, other: Counter { n: 5 }",
        ),
    ];
    let cases: &[(&[(&str, &str)], &str)] = &[
        (
            &[("<Counter />", "<Nope />")],
            "there is no part of this name",
        ),
        (
            &[("<Row ${r} mark=\"-\"", "<Row mark=\"-\"")],
            "Page has no field of type Row",
        ),
        (
            &two,
            "Page has 2 fields of type Counter, `counter`, `other`",
        ),
        (&[(" mark=\"-\"", "")], "<Row> needs `mark`"),
        (
            &[("mark=\"-\"", "marc=\"-\"")],
            "<Row> has no 'marc': `view` of Row takes `mark`",
        ),
        (&[("mark=\"-\"", "mark=\"-\" mark=\"a\"")], "'mark' twice"),
        (&[("mark=\"-\"", "mark=${3}")], "expected String, found Int"),
        (
            &[("<Row ${r} mark=\"-\"", "<Counter ${r}")],
            "expected Counter, found Row",
        ),
        (
            &[("<Counter />", "<Counter ${n} />")],
            "expected Counter, found Int",
        ),
        (
            &[("<Counter />", "<Counter>a</Counter>")],
            "a part's tag has no content",
        ),
        // A name from outside the markup, away from its use.
        (
            &[("    let shown", "    let saving = 1 > 0\n    let shown")],
            "'saving' is a variable here and a field of Page",
        ),
        (
            &[("fn first()", "fn with_n(a: Int) -> Int = a\nfn first()")],
            "'with_n' is a function of this package and a function of Page",
        ),
        (&[("<i>${n}", "<i>${m}")], "unknown variable 'm'"),
        (
            &[("self.rows.filter", "rows.filter")],
            "unknown variable 'rows'",
        ),
    ];
    for (edits, says) in cases {
        let mut src = APP.to_string();
        for (from, to) in *edits {
            assert!(src.contains(from), "{from}");
            src = src.replacen(from, to, 1);
        }
        std::fs::write(&app, src).unwrap();
        let (ok, _, err) = ayu_cli(&["check", app.to_str().unwrap()]);
        assert!(!ok && err.contains(says), "{says}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
