//! What a runner says about itself (`src/exe.rs`): the target it is built for,
//! and the Wasmtime version, whose compiled code only that version loads.
//! And the prelude, written in pieces (`src/prelude/*.ayu`), as one text.

fn main() {
    prelude();
    println!("cargo:rerun-if-changed=Cargo.lock");
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=AYU_TARGET={target}");
    let lock = std::fs::read_to_string("Cargo.lock").unwrap_or_default();
    let package = lock
        .split("[[package]]")
        .find(|p| p.contains("\nname = \"wasmtime\"\n"));
    let version = package
        .and_then(|p| p.lines().find_map(|l| l.strip_prefix("version = \"")))
        .map_or("unknown", |v| v.trim_end_matches('"'));
    // greent's patched Wasmtime is a development version: its commit tells
    // two builds of it apart.
    let commit = package
        .and_then(|p| p.lines().find_map(|l| l.strip_prefix("source = \"git+")))
        .and_then(|s| s.trim_end_matches('"').rsplit_once('#'))
        .map(|(_, c)| format!("+{}", &c[..c.len().min(8)]))
        .unwrap_or_default();
    println!("cargo:rustc-env=AYU_WASMTIME={version}{commit}");
}

/// `src/prelude/*.ayu` in the order of their names, a blank line between
/// two, as `$OUT_DIR/prelude.ayu`: the prelude is one text to the compiler (its
/// spans count the lines of the whole), split only to be edited.
fn prelude() {
    println!("cargo:rerun-if-changed=src/prelude");
    let mut files: Vec<_> = std::fs::read_dir("src/prelude")
        .expect("src/prelude")
        .map(|e| e.expect("src/prelude").path())
        .filter(|p| p.extension().is_some_and(|x| x == "ayu"))
        .collect();
    files.sort();
    let mut text = String::new();
    for f in files {
        if !text.is_empty() {
            text.push('\n');
        }
        text += &std::fs::read_to_string(&f).expect("a prelude file");
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out.join("prelude.ayu"), text).expect("writing the prelude");
}
