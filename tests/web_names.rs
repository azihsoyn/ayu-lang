//! A page leaves out its functions' names unless it is built with
//! `--debug`, as `ayu dev` builds it; what a failure says comes from
//! `ayu:sites`, which both put in a file of their own, `<name>.sites`, for
//! the page to fetch when there is a failure to explain.

use std::path::Path;

/// The custom sections of the page's module, built with `flags`, and the
/// page's sites file.
fn sections(dir: &Path, flags: &[&str]) -> (Vec<String>, String) {
    let src = dir.join("page.ayu");
    std::fs::write(
        &src,
        "fn half(n: Int) -> Int\n  requires n % 2 == 0\n= n / 2\n\npub fn main() with Stdio {\n  print(half(4))\n}\n",
    )
    .unwrap();
    let out = dir.join(format!("out{}", flags.len()));
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("build")
        .arg(&src)
        .args(["--target", "web", "-o"])
        .arg(&out)
        .args(flags)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let wasm = std::fs::read(out.join("page.wasm")).unwrap();
    let names = wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .filter_map(|p| match p.unwrap() {
            wasmparser::Payload::CustomSection(c) => Some(c.name().to_string()),
            _ => None,
        })
        .collect();
    let sites = std::fs::read_to_string(out.join("page.sites")).unwrap();
    let page = std::fs::read_to_string(out.join("page.js")).unwrap();
    assert!(page.contains(r#"const sites = "./page.sites";"#), "{page}");
    (names, sites)
}

#[test]
fn a_page_leaves_out_its_functions_names_unless_built_for_debugging() {
    let dir = std::env::temp_dir().join(format!("ayu-web-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (release, sites) = sections(&dir, &[]);
    assert!(!release.contains(&"name".to_string()), "{release:?}");
    assert!(!release.contains(&"ayu:sites".to_string()), "{release:?}");
    assert!(sites.contains("requires\thalf\t"), "{sites}");
    let (debug, sites) = sections(&dir, &["--debug"]);
    assert!(debug.contains(&"name".to_string()), "{debug:?}");
    assert!(!debug.contains(&"ayu:sites".to_string()), "{debug:?}");
    assert!(sites.contains("requires\thalf\t"), "{sites}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_module_without_names_is_the_same_otherwise() {
    let wasm = ayu::compile("pub fn main() -> Int = 1 + 2\n").unwrap();
    let out = ayu::web::without_names(&wasm);
    wasmparser::validate(&out).unwrap();
    assert!(out.len() < wasm.len());
    // Twice changes nothing more.
    assert_eq!(ayu::web::without_names(&out), out);
}

/// A content security policy without 'unsafe-inline' refuses a script or a
/// style written in the page, so a build writes none there.
#[test]
fn a_page_has_no_script_or_style_written_in_it() {
    let wasm = ayu::compile("pub fn main() -> Int = 1 + 2\n").unwrap();
    let dir = std::env::temp_dir().join(format!("ayu-web-csp-{}", std::process::id()));
    ayu::web::write(
        &dir,
        "sum",
        &wasm,
        false,
        &ayu::web::Site::default(),
        &Default::default(),
        &Default::default(),
    )
    .unwrap();
    let page = std::fs::read_to_string(dir.join("index.html")).unwrap();
    assert!(
        !page.contains("<style") && !page.contains(" style=") && !page.contains(" on"),
        "{page}"
    );
    assert_eq!(page.matches("<script").count(), 1, "{page}");
    assert!(
        page.contains(r#"<script type="module" src="./page.js"></script>"#),
        "{page}"
    );
    for file in ["page.js", "page.css"] {
        assert!(page.contains(&format!("\"./{file}\"")), "{page}");
        assert!(dir.join(file).is_file(), "{file} is missing");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An app that fails as it starts, run under Node with the page's runtime:
/// without the sites its failure says only which site failed, and with
/// them, fetched from `<name>.sites`, what the command line says.
#[test]
fn a_page_fetches_its_sites_to_explain_a_failure() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-web-sites-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("app.ayu");
    std::fs::write(
        &src,
        r#"import "std/browser"
import "std/html"

fn half(n: Int) -> Int
  requires n % 2 == 0
= n / 2

fn view(m: Int) -> html.Html[Int] = html.text("${m}")

pub fn main() -> browser.App[Int] with Dom = browser.page_app(half("abc".len()), view, fn(m, _) { m })
"#,
    )
    .unwrap();
    let out = dir.join("web");
    let built = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("build")
        .arg(&src)
        .args(["--target", "web", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    std::fs::write(
        out.join("run.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const fetch = async (url) => new Response(readFileSync(new URL(url, import.meta.url)));
const wasm = readFileSync(new URL("./app.wasm", import.meta.url));
for (const sites of [undefined, "./app.sites"]) {
  try {
    await start(wasm, null, { sites, fetch });
    console.log("started");
  } catch (e) {
    console.log(`${e.name}: ${e.message}`);
  }
}
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("run.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "{stdout}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    assert!(
        lines[0].starts_with("AyuFailure: failed at site "),
        "{stdout}"
    );
    assert!(
        lines[1].starts_with("AyuFailure: precondition failed at 5:")
            && lines[1].contains("'half' requires n % 2 == 0"),
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
