//! Source nested past the parser's limits is a compile error, not a stack
//! overflow; nested as deep as they allow, it goes through every stage.

mod deep;

use deep::CASES;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// What the parser says past each limit.
const TOO_DEEP: &str = "nested too deeply: more than 128 levels";
const TOO_TALL: &str = "expression nested too deeply: more than 256 levels";

/// A directory of this test's own, removed when it ends.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("ayu-nesting-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn write(&self, name: &str, src: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, src).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `ayu <args[0]> <file> <args[1..]>`.
fn ayu(args: &[&str], file: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg(args[0])
        .arg(file)
        .args(&args[1..])
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "status {:?}\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn has_z3() -> bool {
    Command::new("z3").arg("--version").output().is_ok()
}

/// One level past each limit, every command that compiles says so, with
/// status 1: no stage overflows its stack first.
#[test]
fn one_level_too_deep_is_an_error() {
    let dir = Dir::new("over");
    for (name, make, deepest) in CASES {
        let file = dir.write("over.ayu", &make(deepest + 1));
        for args in [&["check"][..], &["run"], &["test"], &["build", "--verify"]] {
            let out = ayu(args, &file);
            let said = text(&out);
            assert_eq!(out.status.code(), Some(1), "{name}, ayu {args:?}: {said}");
            assert!(
                said.contains(TOO_DEEP) || said.contains(TOO_TALL),
                "{name}, ayu {args:?}: {said}"
            );
        }
    }
}

/// As deep as the limits allow, a program checks, builds, runs, is
/// formatted and tested, and the verifier goes through it.
#[test]
fn as_deep_as_allowed_compiles_and_runs() {
    let dir = Dir::new("at");
    let out_wasm = dir.0.join("out.wasm");
    let z3 = has_z3();
    for (name, make, deepest) in CASES {
        let src = make(*deepest);
        let file = dir.write("at.ayu", &src);
        let out = ayu(&["run"], &file);
        assert!(out.status.success(), "{name}: {}", text(&out));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).lines().count(),
            1,
            "{name}"
        );
        let out = ayu(&["build", "-o", out_wasm.to_str().unwrap()], &file);
        assert!(out.status.success(), "{name}, build: {}", text(&out));
        if z3 {
            let out = ayu(
                &["build", "-o", out_wasm.to_str().unwrap(), "--verify"],
                &file,
            );
            assert!(
                out.status.success(),
                "{name}, build --verify: {}",
                text(&out)
            );
        }
        let tested = dir.write(
            "tested.ayu",
            &format!("{src}\ntest \"f\" {{\n  assert_eq(f(1), f(1))\n}}\n"),
        );
        let out = ayu(&["test"], &tested);
        assert!(out.status.success(), "{name}, test: {}", text(&out));
        // The formatter works on tokens; it lays out what it is given.
        let out = ayu(&["fmt"], &file);
        assert!(out.status.success(), "{name}, fmt: {}", text(&out));
        let out = ayu(&["check"], &file);
        assert!(
            out.status.success(),
            "{name}, check after fmt: {}",
            text(&out)
        );
    }
}

/// Far past the limit, the parser stops at it: the rest is never read.
#[test]
fn far_too_deep_stops_at_the_limit() {
    let dir = Dir::new("far");
    let n = 100_000;
    let cases = [
        format!("fn main() -> Int = {}1{}\n", "(".repeat(n), ")".repeat(n)),
        format!("fn main() -> Int = {}1\n", "- ".repeat(n)),
        format!("fn main() -> Int = 1{}\n", " + 1".repeat(n)),
        format!(
            "fn main() -> Int = {}1{}.len()\n",
            "[".repeat(n),
            "]".repeat(n)
        ),
        format!("fn f(x: {}Int{}) = 0\n", "List[".repeat(n), "]".repeat(n)),
        format!(
            "fn main() -> String = \"{}a{}\"\n",
            "${\"".repeat(n),
            "\"}".repeat(n)
        ),
    ];
    for src in cases {
        let file = dir.write("far.ayu", &src);
        let out = ayu(&["check"], &file);
        let said = text(&out);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{}",
            &said[..said.len().min(400)]
        );
        assert!(said.contains(TOO_DEEP) || said.contains(TOO_TALL), "{said}");
        // The formatter has no limit of its own: it works on tokens.
        let out = ayu(&["fmt", "--check"], &file);
        assert!(out.status.code().is_some(), "fmt: {}", text(&out));
    }
}
