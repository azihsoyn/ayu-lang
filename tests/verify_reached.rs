//! `ayu check --verify` checks the functions of other packages only where
//! the program's own reach them (SPEC §7.1, "What is checked").

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Runs `ayu check --verify` (with `--json` if asked) on `src`, under a
/// memory cap; its standard output.
fn check(src: &str, json: bool) -> String {
    let dir = std::env::temp_dir().join(format!("ayu-reached-{}-{json}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("main.ayu");
    std::fs::write(&program, src).unwrap();
    let mut args = vec!["check", "--verify"];
    if json {
        args.push("--json");
    }
    args.push(program.to_str().unwrap());
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(&args)
        .env("AYU_MAX_MEMORY_MB", "1000")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    text
}

/// One function of std/base64 is called: its goals are checked, the
/// package's others are counted as not reached. The program's own
/// functions are all checked, called or not.
#[test]
fn only_what_the_program_reaches_is_checked() {
    if !has_z3() {
        return;
    }
    let src = "import \"std/base64\"\n\nfn unused(x: Int) -> Int\n  requires x > 0 && x < 100\n  ensures result > 1\n= x + 1\n\npub fn main() with Stdio {\n  print(base64.encode(\"hi\".to_bytes()))\n}\n";
    let text = check(src, false);
    assert!(text.contains("(unused)"), "{text}");
    assert!(text.contains("std/base64"), "{text}");
    let line = text
        .lines()
        .find(|l| l.starts_with("not reached: ") && l.contains("std/base64"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains("function(s) of std/base64"), "{line}");
    let json = check(src, true);
    assert!(json.contains("\"unreached\":{\"std/base64\":"), "{json}");
}

/// A server: std/http is large, and a program that uses a little of it is
/// verified in seconds.
#[test]
fn a_server_is_verified_quickly() {
    if !has_z3() {
        return;
    }
    let started = std::time::Instant::now();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["check", "--verify", "examples/api"])
        .env("AYU_MAX_MEMORY_MB", "1000")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("function(s) of std/http"), "{text}");
    assert!(started.elapsed().as_secs() < 120, "{:?}", started.elapsed());
}
