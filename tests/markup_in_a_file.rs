//! `@experimental(...)` at the top of a file turns features that are syntax
//! on for that file alone, without an `ayu.toml` (SPEC §13.9). `markup` was
//! one until it became stable: naming it now only warns.

use std::path::Path;
use std::process::Command;

const PAGE: &str = "import \"std/html\"\n\npub fn main() with Stdio {\n  let n = 3\n  print(html.render(<p>${n}</p>))\n}\n";

fn err_of(src: &str) -> String {
    match ayu::check(src) {
        Ok(_) => panic!("compiled:\n{src}"),
        Err(e) => e.to_string(),
    }
}

/// Runs a file as `ayu run` does: (success, stdout, stderr).
fn run_file(name: &str, src: &str) -> (bool, String, String) {
    let dir = std::env::temp_dir().join(format!("ayu-markup-file-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.ayu"));
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap()])
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn markup_is_stable_and_naming_it_only_warns() {
    let (ok, out, err) = run_file("plain", PAGE);
    assert!(ok, "{err}");
    assert_eq!(out, "<p>3</p>\n");
    assert!(!err.contains("warning"), "{err}");

    let (ok, out, err) = run_file("named", &format!("@experimental(markup)\n\n{PAGE}"));
    assert!(ok, "{err}");
    assert_eq!(out, "<p>3</p>\n");
    assert!(
        err.contains("warning: 'markup' is stable since 0.1.0; take out `@experimental(markup)`"),
        "{err}"
    );
    // A program given as text, as the playground's.
    assert!(ayu::check(&format!("@experimental(markup)\n{PAGE}")).is_ok());
    assert!(ayu::check(PAGE).is_ok());
}

#[test]
fn what_a_file_may_turn_on_is_checked() {
    for (head, want) in [
        (
            "@experimental(nope)",
            "'nope' is not an experimental feature",
        ),
        (
            "@experimental(otel)",
            "'otel' is not an experimental feature",
        ),
    ] {
        let e = err_of(&format!("{head}\n{PAGE}"));
        assert!(e.contains(want), "{head}: {e}");
    }
    let e = err_of("import \"std/html\"\n@experimental(markup)\nfn f() = 1\n");
    assert!(
        e.contains("goes at the top of a file, before its imports"),
        "{e}"
    );
    // A file with no import is checked as well.
    let e = err_of("@experimental(nope)\nfn f() = 1\n");
    assert!(e.contains("'nope' is not an experimental feature"), "{e}");
}

/// A dependency's file cannot turn a feature on for itself: what a
/// dependency uses is in its `ayu.toml`, which the project must name too.
#[test]
fn a_dependency_turns_features_on_in_its_manifest() {
    let base = std::env::temp_dir().join(format!("ayu-markup-dep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let mirror = base.join("mirror");
    let write = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let git = |dir: &Path, args: &[&str]| {
        let ok = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    let dep = mirror.join("github.com/someone/ayu-view");
    std::fs::create_dir_all(&dep).unwrap();
    git(&dep, &["init", "-q"]);
    write(&dep.join("ayu.toml"), "[package]\nayu = \"0.1\"\n");
    write(
        &dep.join("view.ayu"),
        "@experimental(markup)\nimport \"std/html\"\npub fn page() -> String = html.render(<p>x</p>)\n",
    );
    git(&dep, &["add", "-A"]);
    git(&dep, &["commit", "-qm", "v1"]);
    git(&dep, &["tag", "v1.0.0"]);
    let app = base.join("app");
    write(
        &app.join("main.ayu"),
        "import \"github.com/someone/ayu-view\" as view\npub fn main() with Stdio {\n  print(view.page())\n}\n",
    );
    let ayu = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&app)
            .env("AYU_HOME", base.join("home"))
            .env("AYU_GIT_MIRROR", format!("file://{}", mirror.display()))
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    };
    let (ok, out) = ayu(&["get", "github.com/someone/ayu-view"]);
    assert!(ok, "{out}");
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("a module turns on experimental features in its ayu.toml"),
        "{out}"
    );
}
