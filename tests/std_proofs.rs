//! `src/std/proved.txt`: the checks of the standard packages that the
//! verifier proves, which every build leaves out (`ayu::std_proofs`).
//! Without the `z3` command these tests pass without checking anything.
//!
//! After a change to a standard package (or the prelude), rewrite the list:
//! `AYU_BLESS=1 cargo test --test std_proofs`.

use std::collections::BTreeSet;

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

const LIST: &str = "src/std/proved.txt";

/// Each package's line, and each check listed under it.
fn read(text: &str) -> (BTreeSet<String>, BTreeSet<(String, String)>) {
    let mut packages = BTreeSet::new();
    let mut checks = BTreeSet::new();
    let mut current = String::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        if line.starts_with("package ") {
            packages.insert(line.to_string());
            current = line.to_string();
        } else {
            checks.insert((current.clone(), line.to_string()));
        }
    }
    (packages, checks)
}

#[test]
fn the_list_is_what_the_verifier_proves() {
    if !has_z3() {
        return;
    }
    // A few minutes of Z3, one goal at a time (each solver capped by the
    // verifier); the test process is capped as the `ayu` command is
    // (`AYU_MAX_MEMORY_MB`).
    ayu::runtime::watch_memory();
    let now = ayu::std_proofs::generate().expect("the standard packages verify");
    if std::env::var_os("AYU_BLESS").is_some() {
        std::fs::write(LIST, &now).unwrap();
        return;
    }
    let listed = std::fs::read_to_string(LIST).unwrap();
    let (listed_packages, listed_checks) = read(&listed);
    let (packages, checks) = read(&now);
    let stale: Vec<&String> = packages.difference(&listed_packages).collect();
    assert!(
        stale.is_empty(),
        "{LIST} is out of date for {stale:?} (their sources changed); rewrite it with `AYU_BLESS=1 cargo test --test std_proofs`"
    );
    // A check listed must be one proved: a build leaves it out.
    let unproved: Vec<&(String, String)> = listed_checks.difference(&checks).collect();
    assert!(
        unproved.is_empty(),
        "{LIST} lists checks the verifier does not prove now: {unproved:?}; rewrite it with `AYU_BLESS=1 cargo test --test std_proofs`"
    );
}

#[test]
fn a_build_leaves_out_the_proved_checks() {
    let src = r#"import "std/gzip"
pub fn main() with Stdio {
  match gzip.inflate(gzip.deflate("ayu ayu ayu".to_bytes()), limit: 100) {
    Ok(b) => print(b.len()),
    Err(_) => print(-1),
  }
}"#;
    let mut left_out = 0;
    ayu::check_with_before(src, ayu::Mode::Build, |p| {
        left_out = ayu::std_proofs::apply(p)
    })
    .unwrap();
    assert!(left_out > 0, "no check of std/gzip was left out");
    let wasm = ayu::compile(src).unwrap();
    let out = ayu::runtime::run(&wasm, "main", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(out, vec![11]);
}

#[test]
fn a_package_whose_sources_changed_keeps_its_checks() {
    // The list as if written for other sources of std/gzip: its hash is
    // not the one of the sources built in, as after an edit.
    let list = std::fs::read_to_string(LIST).unwrap();
    let stale: String = list
        .lines()
        .map(|l| match l.strip_prefix("package std/gzip ") {
            Some(_) => "package std/gzip 0000000000000000".to_string(),
            None => l.to_string(),
        })
        .map(|l| l + "\n")
        .collect();
    let src =
        "import \"std/gzip\"\npub fn main() with Stdio { print(gzip.crc32(\"ayu\".to_bytes())) }";
    let mut with_list = 0;
    ayu::check_with_before(src, ayu::Mode::Build, |p| {
        with_list = ayu::std_proofs::apply_list(p, &list)
    })
    .unwrap();
    let mut with_stale = usize::MAX;
    ayu::check_with_before(src, ayu::Mode::Build, |p| {
        with_stale = ayu::std_proofs::apply_list(p, &stale)
    })
    .unwrap();
    assert!(
        with_list > 0,
        "the list leaves out none of std/gzip's checks"
    );
    assert_eq!(with_stale, 0, "a list for other sources left checks out");
}
