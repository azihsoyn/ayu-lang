//! The parts of the compiler written in Ayu (`selfhost/`) against the Rust
//! ones they stand for: the same input must give the same output.

use ayu::lexer::{Tok, lex};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A string token's text on one line, as `selfhost/lexer` writes it.
fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\t' => out += "\\t",
            '\r' => out += "\\r",
            '\0' => out += "\\0",
            c => out.push(c),
        }
    }
    out
}

/// What the Rust lexer gives for `src`, in the format of `selfhost/lexer`:
/// `line:col start-end kind text` for each token, or the error.
fn rust_tokens(src: &str) -> String {
    let tokens = match lex(src) {
        Ok(tokens) => tokens,
        Err(e) => {
            return format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message);
        }
    };
    let mut out = String::new();
    for t in tokens {
        let text = &src[t.start..t.end];
        let shown = match &t.tok {
            Tok::Int(n) => format!("int {n}"),
            // The Ayu lexer keeps a Float's text: it cannot read the value.
            Tok::Float(_) => format!("float {}", text.replace('_', "")),
            Tok::Char(c) => format!("char {c}"),
            Tok::Lower(s) => format!("lower {s}"),
            Tok::Upper(s) => format!("upper {s}"),
            Tok::Hole(s) => format!("hole {s}"),
            Tok::Str(s) => format!("str {}", escape(s)),
            Tok::StrStart(s) => format!("str_start {}", escape(s)),
            Tok::StrMid(s) => format!("str_mid {}", escape(s)),
            Tok::StrEnd(s) => format!("str_end {}", escape(s)),
            Tok::Eof => "eof".into(),
            // An inserted `;` has no text.
            Tok::Semi => "punct ;".into(),
            tok if text.chars().all(|c| c.is_ascii_alphabetic() || c == '_') => {
                assert!(!text.is_empty(), "{tok:?}");
                format!("kw {text}")
            }
            _ => format!("punct {text}"),
        };
        out += &format!(
            "{}:{} {}-{} {shown}\n",
            t.span.line, t.span.col, t.start, t.end
        );
    }
    out
}

/// Every `.ayu` file under `dir`.
fn ayu_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            ayu_files(&path, out);
        } else if path.extension().is_some_and(|x| x == "ayu") {
            out.push(path);
        }
    }
}

/// Runs `selfhost/lexer` over `files`: its output for each, in order.
fn ayu_tokens(files: &[PathBuf]) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(root)
        .args(["run", "selfhost/lexer", "--"])
        .args(files)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    // Each file's part starts with a line `== path`.
    let mut parts: Vec<String> = Vec::new();
    for line in stdout.lines() {
        if line.starts_with("== ") {
            parts.push(String::new());
        } else if let Some(part) = parts.last_mut() {
            *part += line;
            *part += "\n";
        }
    }
    parts
}

/// Compares the two lexers over `files`; returns the first difference in
/// each file that has one.
fn differences(files: &[PathBuf]) -> Vec<String> {
    let ours = ayu_tokens(files);
    assert_eq!(ours.len(), files.len());
    let mut diffs = Vec::new();
    for (path, got) in files.iter().zip(&ours) {
        let want = rust_tokens(&std::fs::read_to_string(path).unwrap());
        if *got != want {
            let (n, (w, g)) = want
                .lines()
                .chain(std::iter::repeat("(end)"))
                .zip(got.lines().chain(std::iter::repeat("(end)")))
                .enumerate()
                .find(|(_, (w, g))| w != g)
                .unwrap();
            diffs.push(format!(
                "{}: token {n}:\n  rust: {w}\n  ayu:  {g}",
                path.display()
            ));
        }
    }
    diffs
}

/// Every Ayu file in the repository lexes the same in Ayu as in Rust.
#[test]
fn lexer_agrees_on_the_repository() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in [
        "src",
        "examples",
        "tour",
        "bench/programs",
        "tests",
        "selfhost",
    ] {
        ayu_files(&root.join(dir), &mut files);
    }
    files.sort();
    assert!(files.len() > 50, "{}", files.len());
    let diffs = differences(&files);
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

/// Literals, layout and errors at their edges.
#[test]
fn lexer_agrees_on_edge_cases() {
    let cases = [
        // numbers
        "1_000 0 9223372036854775807 9223372036854775808 5.to_string() 1.5 1_0.2_5 6.02e23 1e9 2E-3 1e+5 3e 4e+",
        "1e308 1e309 0.0001e312 1e-400 00012.5e305 0.0",
        // characters
        "'a' '鮎' '🐟' '\\n' '\\t' '\\r' '\\0' '\\\\' '\\'' '\\\"' '\\u{1F41F}' '\\u{+41}'",
        "'\\u{D800}'",
        "'\\u{110000}'",
        "'\\u{}'",
        "'\\u{1234567}'",
        "'\\u{41'",
        "'\\q'",
        "''",
        "'ab'",
        "'a",
        // strings
        "\"tab\\there\" \"quote\\\" back\\\\slash \\$ \\0 \\r\" \"鮎 🐟\"",
        "\"a${b}c${ \"d${e}f\" }g\" \"${}\" \"x${(1 + 2)}\"",
        "\"unterminated",
        "\"line\nbreak\"",
        "\"\\x\"",
        // `\u{...}` in strings, at each UTF-8 length
        "\"a\\u{41}\\u{7F}\\u{80}\\u{7FF}\\u{800}\\u{FFFF}\\u{10000}\\u{10FFFF}\\u{1F41F}z\" \"${x}\\u{e9}\"",
        "\"\\u{D800}\"",
        "\"\\u{}\"",
        "\"\\u{12\"",
        "\"\\u{1234567}\"",
        // statements, brackets and continued lines
        "let x = f(\n  1,\n  2\n)\nlet y = [\n1\n]\nx\n  |> g\n  .h()\n  . i\nreturn\nbreak\ncontinue\n_\n?hole\nr?\n",
        "a.b..c..=d -> => == != <= >= && || |> ! = < > + - * / % @ ? ; :",
        "x // comment\n// whole line\ny",
        "a\r\nb\tc\u{000C}d",
        "{ \"${ { x } }\" }",
        "a # b",
        "é",
        "",
    ];
    let dir = std::env::temp_dir().join(format!("ayu-selfhost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = cases
        .iter()
        .enumerate()
        .map(|(i, src)| {
            let path = dir.join(format!("case{i}.ayu"));
            std::fs::write(&path, src).unwrap();
            path
        })
        .collect();
    let diffs = differences(&files);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}
