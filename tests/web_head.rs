// What a page puts in its `<head>` (SPEC §10.4): `fn head() -> html.Head`
// beside its `main`. What the Ayu compiler makes of it is tested in
// `tests/selfhost_pages.rs`.
mod common;
use common::*;
use std::path::{Path, PathBuf};

const PAGE: &str = r#"
import "std/browser"
import "std/html"

struct Page { n: Int }

fn view(p: Page) -> html.Html[Page] = <main>${p.n}</main>

fn head() -> html.Head =
  <head>
    <title>Rods &amp; &lt;reels&gt;</title>
    <link rel="icon" href="./icons/a.svg?v=2" />
    <link rel="preconnect" href="https://fonts.example" crossorigin />
    <meta name="description" content="a \"b\" & <c>" />
    <script src="./theme.js"></script>
  </head>

pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page { n: 1 }, view, fn(p, _) { p })
"#;

fn project(name: &str, web: &str, page: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-web-head-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("page")).unwrap();
    std::fs::create_dir_all(dir.join("public/icons")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        format!("[package]\nname = \"rods\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[web]\n{web}\n\n[standards]\notel = \"1.45\"\n"),
    )
    .unwrap();
    std::fs::write(dir.join("page/main.ayu"), page).unwrap();
    std::fs::write(dir.join("public/icons/a.svg"), "<svg/>").unwrap();
    std::fs::write(dir.join("public/theme.js"), "1").unwrap();
    dir
}

/// The page's `index.html`, or why it is not built.
fn build(dir: &Path) -> Result<String, String> {
    let (page, out) = (dir.join("page"), dir.join("web"));
    let (ok, _, err) = ayu_cli(&[
        "build",
        page.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    if !ok {
        assert!(!out.join("index.html").exists());
        return Err(err);
    }
    Ok(std::fs::read_to_string(out.join("index.html")).unwrap())
}

/// A script that must run before the page is drawn (the theme a person chose)
/// is before the style sheet and is no module, which would wait for the page.
#[test]
fn a_page_has_the_head_its_program_gives() {
    let dir = project("page", "files = \"public\"", PAGE);
    let html = build(&dir).unwrap_or_else(|e| panic!("{e}"));
    let want = r#"<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Rods &amp; &lt;reels&gt;</title>
<link rel="icon" href="./icons/a.svg?v=2">
<link rel="preconnect" href="https://fonts.example" crossorigin>
<meta name="description" content="a &quot;b&quot; &amp; &lt;c&gt;">
<script src="./theme.js"></script>
<link rel="stylesheet" href="./page.css">
<link rel="modulepreload" href="./ayu.js">
<script type="module" src="./page.js"></script>
</head>"#;
    assert!(html.contains(want), "{html}");
    // (`head` is called by nothing, and the build reads it.)
    let (ok, out, err) = ayu_cli(&["lint", dir.join("page").to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_page_s_own_viewport_is_the_only_one() {
    let page = PAGE.replace(
        "<meta name=\"description\"",
        "<meta name=\"viewport\" content=\"width=400\" />\n    <meta name=\"description\"",
    );
    let dir = project("viewport", "files = \"public\"", &page);
    let html = build(&dir).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(html.matches("viewport").count(), 1, "{html}");
    assert!(
        html.contains("<meta name=\"viewport\" content=\"width=400\">"),
        "{html}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A misspelt icon or script is a 404 that only a browser's console shows.
#[test]
fn a_file_the_page_does_not_have_is_an_error() {
    let dir = project("missing", "files = \"public\"", PAGE);
    std::fs::remove_file(dir.join("public/theme.js")).unwrap();
    let e = build(&dir).unwrap_err();
    assert!(
        e.contains("main.ayu:15:5: the page has no file theme.js: put it in public/, the `files` of `[web]` in ayu.toml"),
        "{e}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let dir = project("no-files", "lang = \"ja\"", PAGE);
    let e = build(&dir).unwrap_err();
    assert!(
        e.contains("main.ayu:12:5: the page has no file icons/a.svg: put it in a directory that `files` of `[web]` in ayu.toml names, `files = \"public\"`"),
        "{e}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_title_is_said_in_one_place() {
    let dir = project("titles", "title = \"Rods\"\nfiles = \"public\"", PAGE);
    let e = build(&dir).unwrap_err();
    assert!(
        e.contains("main.ayu:11:5: the page has a <title> here and a title in `[web]` of ayu.toml: leave one out"),
        "{e}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a page's content security policy refuses would be found only once it
/// is served with it; and what the program works out comes too late.
#[test]
fn what_does_not_go_in_a_head_is_refused() {
    let fixed = "holds only what is written out";
    for (head, error) in [
        (
            "<head><script>a()</script></head>",
            "refuses a script in its HTML",
        ),
        (
            "<head><script src=\"./a.js\">a()</script></head>",
            "refuses a script in its HTML",
        ),
        (
            "<head><style>p { }</style></head>",
            "refuses a <style> in its HTML",
        ),
        (
            "<head><base href=\"/\" /></head>",
            "a page has its <base> from the server",
        ),
        (
            "<head><meta charset=\"utf-8\" /></head>",
            "a page is in UTF-8",
        ),
        (
            "<head><p>a</p></head>",
            "<p> does not go in a page's <head>",
        ),
        ("<head>a</head>", "no text of its own"),
        (
            "<head><title>a</title><title>b</title></head>",
            "a page has one <title>",
        ),
        (
            "<head><title><b>a</b></title></head>",
            "<title> holds text alone",
        ),
        ("<head><title>${1}</title></head>", fixed),
        ("<head><link href=${\"./a.css\"} /></head>", fixed),
        ("<head>$if true { <title>a</title> }</head>", fixed),
        ("<p>a</p>", "a page's head is `<head>...</head>`"),
        ("html.head()", "a page's head is `<head>...</head>`"),
    ] {
        let e = compile_err(&format!(
            "import \"std/html\"\nfn head() -> html.Head = {head}"
        ));
        assert!(e.contains(error), "{head}: {e}");
    }
    for f in [
        "fn top()",
        "fn head(n: Int)",
        "fn head() -> Int = 1\nfn two()",
    ] {
        let e = compile_err(&format!(
            "import \"std/html\"\n{f} -> html.Head = <head></head>"
        ));
        assert!(
            e.contains("beside its `main`, with no parameters"),
            "{f}: {e}"
        );
    }
    // Which page is a package's to say?
    let page = PAGE.replace(
        "import \"std/html\"",
        "import \"std/html\"\nimport \"part\"",
    );
    let dir = project("package", "files = \"public\"", &page);
    std::fs::create_dir_all(dir.join("part")).unwrap();
    std::fs::write(
        dir.join("part/part.ayu"),
        "import \"std/html\"\npub fn head() -> html.Head = <head></head>\n",
    )
    .unwrap();
    let e = build(&dir).unwrap_err();
    assert!(
        e.contains("part.ayu:2:1") && e.contains("beside its `main`"),
        "{e}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
