// A component's own CSS (SPEC §10.4): `fn style()` in its `impl`, and a `.css`
// file beside its Ayu file. What each selector becomes is tested in
// `src/styles.rs`, and what the Ayu compiler makes of them in
// `tests/selfhost_pages.rs`.
mod common;
use common::*;
use std::path::{Path, PathBuf};

const CARD: &str = r#"
import "std/html"

pub struct Star derives With { on: Bool }

impl Star {
  pub fn view(self) -> html.Html[Star] = <b><p>star</p></b>
}

pub struct Card derives With { n: Int, color: String, star: Star }

impl Card {
  pub fn view(self, content: Array[html.Html[Card]]) -> html.Html[Card] =
    <section style="--accent: ${color}">
      <Star />
      ${foot()}
      ${count(n)}
      <div>${content}</div>
    </section>

  fn foot(self) -> html.Html[Card] = <footer>foot</footer>

  pub fn style() -> html.Css =
    <style>
      p { color: var(--accent) }
      section > b::before, div { content: "}" }
    </style>
}

fn count(n: Int) -> html.Html[Card] = <i>${n}</i>
"#;

const PAGE: &str = r#"
import "card"
import "std/browser"
import "std/html"

// Of the same name as the package's.
struct Card derives With { n: Int }

impl Card {
  fn view(self) -> html.Html[Card] = <p>mine</p>

  fn style() -> html.Css = <style>p { margin: 0 }</style>
}

struct Page derives With { theirs: card.Card, mine: Card }

impl Page {
  fn view(self) -> html.Html[Page] = <main><card.Card ${theirs}><p>given</p></card.Card><Card ${mine} /></main>
}

fn first() -> Page = Page { theirs: card.Card { n: 3, color: "red", star: card.Star { on: true } }, mine: Card { n: 0 } }

pub fn main() -> browser.App[Page] with Dom = browser.page_app(first(), Page.view, fn(p, _) { p })

test "each element says whose it is, where a component has a style" with Dom {
  assert_eq(browser.trial(first(), Page.view, fn(p, _) { p }, "/").html(), "<main><section style=\"--accent: red\" data-part=\"card.Card\"><b><p>star</p></b><footer data-part=\"card.Card\">foot</footer><i data-part=\"card.Card\">3</i><div data-part=\"card.Card\"><p>given</p></div></section><p data-part=\"Card\">mine</p></main>")
}
"#;

fn project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-web-styles-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["card", "page"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"cards\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[web]\nstyle = \"page/main.css\"\n\n[standards]\notel = \"1.45\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("card/card.ayu"), CARD).unwrap();
    std::fs::write(dir.join("page/main.ayu"), PAGE).unwrap();
    dir
}

fn build(dir: &Path, more: &[&str]) -> (bool, String) {
    let (page, out) = (dir.join("page"), dir.join("web"));
    let mut args = vec![
        "build",
        page.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ];
    args.splice(1..1, more.iter().copied());
    let (ok, _, err) = ayu_cli(&args);
    (ok, err)
}

#[test]
fn a_components_css_reaches_its_own_elements() {
    let dir = project("page");
    // The project's own style sheet, which is beside an Ayu file too, is there
    // once; one beside no Ayu file is not the page's.
    std::fs::write(dir.join("page/main.css"), "p { color: black }\n").unwrap();
    std::fs::write(dir.join("card/card.css"), "@media print { p { x: y } }\n").unwrap();
    std::fs::write(dir.join("card/other.css"), "p { other: 1 }").unwrap();
    let (ok, err) = build(&dir, &[]);
    assert!(ok, "{err}");
    let css = std::fs::read_to_string(dir.join("web/page.css")).unwrap();
    assert_eq!(
        css,
        r#"p { color: black }

@media print { p { x: y } }

/* card.Card */
p:where([data-part="card.Card"]) { color: var(--accent) }
      section > b:where([data-part="card.Card"])::before, div:where([data-part="card.Card"]) { content: "}" }

/* Card */
p:where([data-part="Card"]) { margin: 0 }
"#
    );
    assert!(
        err.contains("the page is updated by its parts' own code"),
        "{err}"
    );
    let (ok, out, err) = ayu_cli(&["test", dir.join("page").to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn css_that_would_take_in_what_comes_after_it_is_refused() {
    let dir = project("open");
    std::fs::write(dir.join("page/main.css"), "").unwrap();
    std::fs::write(dir.join("card/card.css"), "p { color: red").unwrap();
    let (ok, err) = build(&dir, &[]);
    assert!(
        !ok && err.contains("card/card.css: `{` is not closed"),
        "{err}"
    );
    assert!(!dir.join("web/index.html").exists());
    std::fs::remove_file(dir.join("card/card.css")).unwrap();
    std::fs::write(
        dir.join("card/card.ayu"),
        CARD.replace("div { content: \"}\" }", "div { } }"),
    )
    .unwrap();
    // As it is checked, with no page built.
    let (ok, _, err) = ayu_cli(&["check", dir.join("page").to_str().unwrap()]);
    assert!(
        !ok && err.contains("card.ayu:24:5: the CSS of Card: `}` closes nothing"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page's `page.css` with `files` beside the card, whose file starts with
/// `imports`; and what the build says.
fn with_library(name: &str, imports: &str, files: &[(&str, &str)]) -> (PathBuf, bool, String) {
    let dir = project(name);
    std::fs::write(dir.join("page/main.css"), "p { own: 1 }\n").unwrap();
    std::fs::write(dir.join("card/card.ayu"), format!("{imports}\n{CARD}")).unwrap();
    for (file, text) in files {
        let file = dir.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let (ok, err) = build(&dir, &[]);
    (dir, ok, err)
}

fn page_css(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("web/page.css")).unwrap()
}

/// Bundlers have put a library's style sheet after the app's, which then does
/// not change it, and have lost its pictures, which it names from where it is
/// (Leaflet's markers, one of which only its script names).
#[test]
fn a_library_s_css_comes_first_and_finds_its_pictures() {
    let map = "\u{feff}@charset \"utf-8\";\n/* url(images/not.png) */\n.map { background: url(images/a.png) }\n.b { background: URL( 'images/a.png' ); content: \"url(images/x.png)\" }\n.c { behavior: url(#default#VML); src: url(data:image/png;base64,AA==), url(https://x.example/a.png), url(/root.png) }\n@font-face { src: url(\"../fonts/f.woff2?v=1#iefix\") }\n";
    let (dir, ok, err) = with_library(
        "library",
        "import \"./vendor/map.css\"\nimport \"../card/vendor/map.css\"",
        &[
            ("card/vendor/map.css", map),
            ("card/vendor/images/a.png", "a"),
            ("card/vendor/images/shadow.png", "s"),
            ("card/vendor/images/notes.txt", "n"),
            ("card/fonts/f.woff2", "f"),
            ("card/secret.png", "s"),
        ],
    );
    assert!(ok, "{err}");
    let css = page_css(&dir);
    let want = r#"/* card/vendor/map.css */
/* url(images/not.png) */
.map { background: url("card/vendor/images/a.png") }
.b { background: url("card/vendor/images/a.png"); content: "url(images/x.png)" }
.c { behavior: url(#default#VML); src: url(data:image/png;base64,AA==), url(https://x.example/a.png), url(/root.png) }
@font-face { src: url("card/fonts/f.woff2?v=1#iefix") }

p { own: 1 }
"#;
    assert!(css.starts_with(want), "{css}");
    // It is there once, and before the components' own.
    assert_eq!(css.matches(".map").count(), 1);
    let web = |f: &str| dir.join("web/card").join(f).exists();
    assert!(web("vendor/images/a.png") && web("vendor/images/shadow.png"));
    assert!(web("fonts/f.woff2"));
    assert!(!web("vendor/images/notes.txt") && !web("secret.png"));
    assert!(!web("vendor/map.css") && !err.contains("warning"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a library forgot is not the program's to mend: it is said.
#[test]
fn a_picture_that_is_not_there_is_a_warning() {
    let (dir, ok, err) = with_library(
        "missing",
        "import \"./vendor/map.css\"",
        &[(
            "card/vendor/map.css",
            "p { a: b }\ni { c: url(images/gone.png) }\nb { c: url(../../../out.png) }",
        )],
    );
    assert!(ok, "{err}");
    for line in [
        "warning: card/vendor/map.css:2: \"images/gone.png\" is not there",
        "warning: card/vendor/map.css:3: \"../../../out.png\" is not there",
    ] {
        assert!(err.contains(line), "{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `@import` holds only at the start of a style sheet: one that others are put
/// before is passed over, and nothing says so.
#[test]
fn what_a_style_sheet_imports_is_in_its_place() {
    let (dir, ok, err) = with_library(
        "imports",
        "import \"./vendor/all.css\"",
        &[
            (
                "page/main.css",
                "/* mine */\n@import url(\"https://fonts.example/f.css\");\np { own: 1 }\n",
            ),
            (
                "card/vendor/all.css",
                "@import \"./a/base.css\";\n@import url(print.css) print;\n.all { x: y }",
            ),
            // One that goes round comes to an end.
            (
                "card/vendor/a/base.css",
                "@import '../all.css';\n.base { b: url(i/b.png) }",
            ),
            ("card/vendor/a/i/b.png", "b"),
            ("card/vendor/print.css", ".print { x: y }"),
        ],
    );
    assert!(ok, "{err}");
    let css = page_css(&dir);
    let at = |s: &str| css.find(s).unwrap_or_else(|| panic!("{s}:\n{css}"));
    assert!(
        css.starts_with("/* mine */\n@import url(\"https://fonts.example/f.css\");"),
        "{css}"
    );
    let order = [
        ".base { b: url(\"card/vendor/a/i/b.png\") }",
        "@media print {",
        ".print",
        ".all",
        "p { own: 1 }",
        "p:where([data-part=\"card.Card\"])",
    ];
    assert!(order.windows(2).all(|w| at(w[0]) < at(w[1])), "{css}");
    assert_eq!(css.matches("@import").count(), 1, "{css}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_is_wrong_with_an_imported_style_sheet_is_said() {
    let cases = [
        (
            "import \"./vendor/none.css\"",
            "p { }",
            "\"./vendor/none.css\" is not there: no file card/vendor/none.css",
        ),
        (
            "import \"../../x.css\"",
            "p { }",
            "\"../../x.css\" is outside the project",
        ),
        (
            "import \"https://x.example/a.css\"",
            "p { }",
            "is not a file of the project",
        ),
        (
            "import \"./vendor/a.css\" as a",
            "p { }",
            "a style sheet has no name in the program",
        ),
        (
            "import \"./vendor/a.css\"",
            "p { a: b",
            "card/vendor/a.css: `{` is not closed",
        ),
        (
            "import \"./vendor/a.css\"",
            "@import \"https://x.example/b.css\";",
            "which is no file of the project",
        ),
        (
            "import \"./vendor/a.css\"",
            "@import \"./b.css\";",
            "which is not there: no file card/vendor/b.css",
        ),
        (
            "import \"./vendor/a.css\"",
            "p { } @import \"./b.css\";",
            "`@import` holds only at the start",
        ),
    ];
    for (import, css, says) in cases {
        let (dir, ok, err) = with_library("bad-library", import, &[("card/vendor/a.css", css)]);
        assert!(
            !ok && err.contains(says),
            "{import}, {css}: wanted {says:?}:\n{err}"
        );
        assert!(!dir.join("web/index.html").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
