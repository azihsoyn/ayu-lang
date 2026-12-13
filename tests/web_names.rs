//! A page leaves out its functions' names unless it is built with
//! `--debug`, as `ayu dev` builds it; what a failure says comes from
//! `ayu:sites`, which both keep.

use std::path::Path;

/// The custom sections of the page's module, built with `flags`.
fn sections(dir: &Path, flags: &[&str]) -> Vec<String> {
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
    wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .filter_map(|p| match p.unwrap() {
            wasmparser::Payload::CustomSection(c) => Some(c.name().to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_page_leaves_out_its_functions_names_unless_built_for_debugging() {
    let dir = std::env::temp_dir().join(format!("ayu-web-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let release = sections(&dir, &[]);
    assert!(!release.contains(&"name".to_string()), "{release:?}");
    assert!(release.contains(&"ayu:sites".to_string()), "{release:?}");
    let debug = sections(&dir, &["--debug"]);
    assert!(debug.contains(&"name".to_string()), "{debug:?}");
    assert!(debug.contains(&"ayu:sites".to_string()), "{debug:?}");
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
