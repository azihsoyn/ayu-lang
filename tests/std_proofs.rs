//! `src/std/proved.txt`: the checks of the standard packages that the
//! verifier proves, which every build leaves out (`ayu::std_proofs`).
//! Without the `z3` command these tests pass without checking anything.
//!
//! After a change to a standard package (or the prelude), rewrite the list:
//! `AYU_BLESS=1 cargo test --test std_proofs -- --ignored`.

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

const LIST: &str = "src/std/proved.txt";

fn pinned_z3() -> String {
    std::fs::read_to_string("tools/z3/VERSION")
        .unwrap()
        .trim()
        .to_string()
}

/// The list says the solver that made it, and that is the pinned one.
#[test]
fn the_list_was_made_with_the_pinned_solver() {
    let listed = std::fs::read_to_string(LIST).unwrap();
    let want = format!("# Solver: Z3 {}", pinned_z3());
    assert!(
        listed.lines().any(|l| l == want),
        "{LIST} does not say `{want}`; rewrite it with that Z3 (tools/z3/install.sh)"
    );
}

#[test]
fn the_list_is_for_these_sources() {
    let listed = std::fs::read_to_string(LIST).unwrap();
    let stale = ayu::std_proofs::stale(&listed);
    assert!(
        stale.is_empty(),
        "{LIST} is out of date for {stale:?} (their sources changed); rewrite it with `AYU_BLESS=1 cargo test --test std_proofs -- --ignored`"
    );
}

/// Not run by default: what the solver proves or refutes depends on its
/// version, through the invariants the verifier infers with it
/// (`std/hash:words` is proved with Z3 5.4 and refuted with an older one,
/// which does not infer that its index stays at 0 or above). A proof once
/// found stays valid for the same sources, which the test above checks.
/// Run it with the list's rewrite, or after a change to the verifier:
/// `cargo test --test std_proofs -- --ignored`.
#[test]
#[ignore = "needs Z3 and a few minutes; run with `-- --ignored`"]
fn the_verifier_refutes_nothing_listed() {
    if !has_z3() {
        return;
    }
    // A few minutes of Z3, one goal at a time (each solver capped by the
    // verifier); the test process is capped as the `ayu` command is
    // (`AYU_MAX_MEMORY_MB`).
    ayu::runtime::watch_memory();
    if std::env::var_os("AYU_BLESS").is_some() {
        // The list is made with the pinned solver alone: another version
        // proves other goals (see above).
        let pinned = pinned_z3();
        let found = ayu::verify::solver_version();
        assert_eq!(
            found.as_deref(),
            Some(pinned.as_str()),
            "the list is made with Z3 {pinned} (tools/z3/VERSION); install it with `tools/z3/install.sh` and set AYU_SMT to its `z3`"
        );
        let now = ayu::std_proofs::generate().expect("the standard packages verify");
        // A package whose sources did not change keeps its lines, unless
        // `AYU_BLESS=fresh` (after a change to the verifier itself).
        let old = match std::env::var("AYU_BLESS").as_deref() {
            Ok("fresh") => String::new(),
            _ => std::fs::read_to_string(LIST).unwrap_or_default(),
        };
        std::fs::write(LIST, ayu::std_proofs::keep_unchanged(&old, &now)).unwrap();
        return;
    }
    let listed = std::fs::read_to_string(LIST).unwrap();
    let refuted = ayu::std_proofs::refuted(&listed).expect("the standard packages verify");
    assert!(
        refuted.is_empty(),
        "{LIST} lists checks of functions the verifier now refutes: {refuted:?}; rewrite it with `AYU_BLESS=1 cargo test --test std_proofs -- --ignored`"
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

/// Each package's hash covers only the parts of the prelude its functions
/// reach, so that a change to another part leaves its proofs listed: every
/// prelude function the list names is found in the prelude's text.
#[test]
fn the_list_places_the_prelude_functions_it_names() {
    let list = std::fs::read_to_string(LIST).unwrap();
    assert_eq!(ayu::std_proofs::unplaced(&list), Vec::<String>::new());
}

#[test]
fn a_rewrite_keeps_the_lines_of_a_package_whose_sources_did_not_change() {
    let old = "# head\npackage std/a 01 prelude=f\nstd/a.f\tOverflow\t0\t+\nstd/a.f\tOverflow\t1\t+\npackage std/b 02 prelude=\nstd/b.g\tRequires\t0\tx > 0\n";
    // std/a timed out this time; std/b's sources changed.
    let now = "# head\npackage std/a 01 prelude=f\npackage std/b 03 prelude=\nstd/b.h\tRequires\t0\ty > 0\npackage std/c 04 prelude=\n";
    assert_eq!(
        ayu::std_proofs::keep_unchanged(old, now),
        "# head\npackage std/a 01 prelude=f\nstd/a.f\tOverflow\t0\t+\nstd/a.f\tOverflow\t1\t+\npackage std/b 03 prelude=\nstd/b.h\tRequires\t0\ty > 0\npackage std/c 04 prelude=\n"
    );
}
