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
