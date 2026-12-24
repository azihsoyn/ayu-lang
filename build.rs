//! What a runner says about itself (`src/exe.rs`): the target it is built for,
//! and the Wasmtime version, whose compiled code only that version loads.
//! The version that `ayu version` prints. And the prelude, written in pieces (`src/prelude/*.ayu`), as one text.

fn main() {
    prelude();
    selfhost();
    version();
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

/// `AYU_VERSION`: the package's version with what `AYU_RELEASE` says, the
/// date and the commit of an alpha (`0.0.1-alpha.20261220-abc1234`,
/// .github/workflows/release.yml), or with `dev`.
fn version() {
    println!("cargo:rerun-if-env-changed=AYU_RELEASE");
    let release = std::env::var("AYU_RELEASE").unwrap_or_default();
    let release = if release.is_empty() { "dev" } else { &release };
    assert!(
        release
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'),
        "AYU_RELEASE is letters, digits, `.` and `-`: {release}"
    );
    let package = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    println!("cargo:rustc-env=AYU_VERSION={package}-{release}");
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
    // Each file's name and the line of the whole it starts at.
    let mut starts = String::new();
    for f in files {
        if !text.is_empty() {
            text.push('\n');
        }
        let name = f.file_name().expect("a file").to_string_lossy();
        starts += &format!("{}\t{name}\n", text.lines().count() + 1);
        text += &std::fs::read_to_string(&f).expect("a prelude file");
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out.join("prelude.ayu"), text).expect("writing the prelude");
    std::fs::write(out.join("prelude.starts"), starts).expect("writing the prelude");
}

/// `$OUT_DIR/selfhost.rs`: the files of `selfhost/`, the compiler written in
/// Ayu, so that `ayu build --selfhost` has them wherever `ayu` is.
fn selfhost() {
    println!("cargo:rerun-if-changed=selfhost");
    let root =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    let mut dirs = vec![root.join("selfhost")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).expect("selfhost") {
            let path = e.expect("selfhost").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|x| x == "ayu" || x == "toml") {
                files.push(path);
            }
        }
    }
    files.sort();
    let mut text = String::from("pub const SOURCES: &[(&str, &[u8])] = &[\n");
    for f in files {
        let rel = f
            .strip_prefix(&root)
            .expect("under the root")
            .to_string_lossy()
            .replace('\\', "/");
        text += &format!(
            "    ({rel:?}, include_bytes!({:?})),\n",
            f.display().to_string()
        );
    }
    text += "];\n";
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out.join("selfhost.rs"), text).expect("writing the selfhost sources");
}
