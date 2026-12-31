//! `src/std/<name>/ayu.proofs`: the checks of each standard package that
//! the verifier proves, which every build leaves out (`ayu::std_proofs`,
//! SPEC §13.10). Without the `z3` command these tests pass without checking
//! anything.
//!
//! A change to a standard package (or the prelude) makes its file stale,
//! and the package keeps all of its checks until the file is written again:
//! CI does that once the change is on main (.github/workflows/proofs.yml),
//! or by hand, `AYU_BLESS=1 cargo test --test std_proofs -- --ignored`.

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Where the standard package `path` (`std/gzip`) keeps its proofs.
fn file_of(path: &str) -> String {
    format!("src/{path}/ayu.proofs")
}

/// Each standard package's `ayu.proofs`, as the checkout has it (an empty
/// text for a missing one), by path.
fn files() -> Vec<(&'static str, String)> {
    ayu::package::std_paths()
        .map(|p| (p, std::fs::read_to_string(file_of(p)).unwrap_or_default()))
        .collect()
}

/// Whether std/gzip's `ayu.proofs` is for the sources built in. A change to
/// its sources or to the prelude makes it stale until the bot writes it again
/// on main (SPEC §13.10); the tests that need proved checks wait for that.
fn gzip_proofs_current() -> bool {
    let current = ayu::std_proofs::stale(&files())
        .iter()
        .all(|p| p != "std/gzip");
    if !current {
        eprintln!("std/gzip's ayu.proofs is stale: skipped until it is written again");
    }
    current
}

fn pinned_z3() -> String {
    std::fs::read_to_string("tools/z3/VERSION")
        .unwrap()
        .trim()
        .to_string()
}

/// Each file says the solver that made it, and that is the pinned one.
#[test]
fn the_proofs_were_made_with_the_pinned_solver() {
    let want = format!("Z3 {}", pinned_z3());
    for (path, text) in files() {
        let proofs = ayu::std_proofs::Proofs::parse(&text)
            .unwrap_or_else(|e| panic!("{}: {e}", file_of(path)));
        assert_eq!(
            proofs.solver,
            want,
            "{} was made with another solver; write it again with {want} (tools/z3/install.sh)",
            file_of(path)
        );
    }
}

/// A file reads back as it was written.
#[test]
fn a_proofs_file_reads_back() {
    for (path, text) in files() {
        let proofs = ayu::std_proofs::Proofs::parse(&text).unwrap();
        assert_eq!(proofs.write(path), text, "{}", file_of(path));
    }
    let tricky = ayu::std_proofs::Proofs {
        solver: "Z3 5.4.1".to_string(),
        hash: "0123456789abcdef".to_string(),
        prelude: Vec::new(),
        proved: vec![(
            "std/a:f".to_string(),
            "ensures".to_string(),
            "match r {\n  Ok(\"x\\y\") => true,\n\t_ => false }".to_string(),
            2,
        )],
    };
    let text = tricky.write("std/a");
    assert_eq!(ayu::std_proofs::Proofs::parse(&text), Ok(tricky));
    assert!(ayu::std_proofs::Proofs::parse("solver = \"x\"\nsolver = \"y\"\n").is_err());
    assert!(ayu::std_proofs::Proofs::parse("solver = \"x\" hash = \"y\"\n").is_err());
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
        let stale = ayu::std_proofs::stale(&files());
        eprintln!("proving again: {stale:?}");
        let now = ayu::std_proofs::generate().expect("the standard packages verify");
        // A package whose sources did not change keeps its file, unless
        // `AYU_BLESS=fresh` (after a change to the verifier itself).
        let fresh = std::env::var("AYU_BLESS").as_deref() == Ok("fresh");
        for (path, text) in now {
            let old = match fresh {
                true => String::new(),
                false => std::fs::read_to_string(file_of(path)).unwrap_or_default(),
            };
            std::fs::write(file_of(path), ayu::std_proofs::keep_unchanged(&old, &text)).unwrap();
        }
        return;
    }
    let refuted = ayu::std_proofs::refuted(&files()).expect("the standard packages verify");
    assert!(
        refuted.is_empty(),
        "ayu.proofs lists checks of functions the verifier now refutes: {refuted:?}; write them again with `AYU_BLESS=1 cargo test --test std_proofs -- --ignored`"
    );
}

#[test]
fn a_build_leaves_out_the_proved_checks() {
    if !gzip_proofs_current() {
        return;
    }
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

/// A program's `spawn` of a standard package's function keeps its
/// `requires`, as a call does: neither is verified.
#[test]
fn a_task_keeps_the_requires_of_what_it_calls() {
    if !gzip_proofs_current() {
        return;
    }
    for call in ["spawn ", ""] {
        let src = format!(
            "import \"std/gzip\"\npub fn main() with Spawn {{ let t = {call}gzip.inflate(\"abc\".to_bytes(), limit: -1) }}"
        );
        let wasm = ayu::compile(&src).unwrap();
        let err = ayu::runtime::run(&wasm, "main", &[], false).unwrap_err();
        assert!(err.to_string().contains("precondition failed"), "{err}");
    }
}

#[test]
fn a_package_whose_sources_changed_keeps_its_checks() {
    if !gzip_proofs_current() {
        return;
    }
    // The file as if written for other sources of std/gzip: its hash is
    // not the one of the sources built in, as after an edit.
    let text = std::fs::read_to_string(file_of("std/gzip")).unwrap();
    let mut proofs = ayu::std_proofs::Proofs::parse(&text).unwrap();
    proofs.hash = "0000000000000000".to_string();
    let list = [("std/gzip", text.clone())];
    let stale = [("std/gzip", proofs.write("std/gzip"))];
    let src =
        "import \"std/gzip\"\npub fn main() with Stdio { print(gzip.crc32(\"ayu\".to_bytes())) }";
    let mut with_list = 0;
    ayu::check_with_before(src, ayu::Mode::Build, |p| {
        with_list = ayu::std_proofs::apply_files(p, &list)
    })
    .unwrap();
    let mut with_stale = usize::MAX;
    ayu::check_with_before(src, ayu::Mode::Build, |p| {
        with_stale = ayu::std_proofs::apply_files(p, &stale)
    })
    .unwrap();
    assert!(
        with_list > 0,
        "std/gzip's ayu.proofs leaves out none of its checks"
    );
    assert_eq!(with_stale, 0, "proofs for other sources left checks out");
    assert!(ayu::std_proofs::stale(&stale).contains(&"std/gzip".to_string()));
}

/// Each package's hash covers only the parts of the prelude its functions
/// reach, so that a change to another part leaves its proofs as they are:
/// every prelude function a file names is found in the prelude's text. A
/// stale file is not asked: it leaves no check out, and a change that
/// removes a prelude function it names cannot write it again (the bot does,
/// on main).
#[test]
fn the_proofs_place_the_prelude_functions_they_name() {
    let files = files();
    let stale = ayu::std_proofs::stale(&files);
    let current: Vec<_> = files
        .into_iter()
        .filter(|(path, _)| !stale.iter().any(|s| s == path))
        .collect();
    assert_eq!(ayu::std_proofs::unplaced(&current), Vec::<String>::new());
}

#[test]
fn a_rewrite_keeps_the_file_of_a_package_whose_sources_did_not_change() {
    let file = |hash: &str, check: &str| {
        ayu::std_proofs::Proofs {
            solver: "Z3 5.4.1".to_string(),
            hash: hash.to_string(),
            prelude: vec!["f".to_string()],
            proved: vec![(
                "std/a.f".to_string(),
                "overflow".to_string(),
                check.to_string(),
                0,
            )],
        }
        .write("std/a")
    };
    // This time the solver timed out on `+`; the sources are the same.
    let (old, now) = (file("01", "+"), file("01", "-"));
    assert_eq!(ayu::std_proofs::keep_unchanged(&old, &now), old);
    // The sources changed.
    let now = file("02", "-");
    assert_eq!(ayu::std_proofs::keep_unchanged(&old, &now), now);
    // A file not there before.
    assert_eq!(ayu::std_proofs::keep_unchanged("", &now), now);
}
