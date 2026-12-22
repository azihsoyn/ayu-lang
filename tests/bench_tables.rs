//! The tables of README.md and bench/README.md are written from the
//! measurements kept in bench/results (`bench/readme.py`), which the site's
//! benchmark page draws too, so all three show one measurement. A table
//! edited by hand, or a measurement kept without writing the tables again,
//! makes them differ.

#[test]
fn the_tables_are_those_of_bench_results() {
    let root = env!("CARGO_MANIFEST_DIR");
    let run = std::process::Command::new("python3")
        .args(["-I", "bench/readme.py", "--check"])
        .current_dir(root)
        .output();
    let out = match run {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipped: there is no python3");
            return;
        }
        Err(e) => panic!("python3 did not start: {e}"),
    };
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
