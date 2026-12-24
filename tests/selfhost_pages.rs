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
    ayu::updates::derive_pages(true);
    let _ = ayu::updates::last_report();
    match ayu::package::load(path, &mut Vec::new()) {
        Ok(p) => {
            let said = ayu::updates::last_report().unwrap_or_else(|| "no page\n".into());
            format!("{}{said}\n", dump_program(&p))
        }
        Err(e) => format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message),
    }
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
    ];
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
