//! What a runner says about itself (`src/exe.rs`): the target it is built for,
//! and the Wasmtime version, whose compiled code only that version loads.

fn main() {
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
