//! The parts of the compiler written in Ayu (`selfhost/`) against the Rust
//! ones they stand for: the same input must give the same output.

mod deep;
mod tree;

use ayu::lexer::{Tok, lex};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use tree::{dump_program, escape};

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
            Tok::MarkupOpen(n) => format!("tag_open {n}"),
            Tok::AttrName(n) => format!("attr {n}"),
            Tok::MarkupClose(n) => format!("tag_close {n}"),
            Tok::Text(s) => format!("text {}", escape(s)),
            Tok::TagEnd => "tag_end".into(),
            Tok::SelfClose => "self_close".into(),
            Tok::HoleOpen => "hole_open".into(),
            Tok::HoleClose => "hole_close".into(),
            Tok::MarkupIf => "markup if".into(),
            Tok::MarkupFor => "markup for".into(),
            Tok::MarkupMatch => "markup match".into(),
            Tok::BodyOpen => "body_open".into(),
            Tok::BodyClose => "body_close".into(),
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

/// Runs the program in `selfhost/<dir>` with `args`, then `files`: its
/// output for each file, in order.
fn run_selfhost(dir: &str, args: &[&str], files: &[PathBuf]) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(root)
        .args(["run", &format!("selfhost/{dir}"), "--"])
        .args(args)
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

/// Compares the program in `selfhost/<dir>` with `rust` (the Rust
/// compiler's output in the same format) over `files`; returns the first
/// difference in each file that has one.
fn differences(dir: &str, rust: fn(&str) -> String, files: &[PathBuf]) -> Vec<String> {
    differences_with(dir, &[], rust, files)
}

/// `differences`, with `args` before the files.
fn differences_with(
    dir: &str,
    args: &[&str],
    rust: fn(&str) -> String,
    files: &[PathBuf],
) -> Vec<String> {
    differences_at(
        dir,
        args,
        |path| rust(&std::fs::read_to_string(path).unwrap()),
        files,
    )
}

/// `differences_with`, where `rust` reads the file itself (and what it
/// imports).
fn differences_at(
    dir: &str,
    args: &[&str],
    rust: impl Fn(&Path) -> String,
    files: &[PathBuf],
) -> Vec<String> {
    let ours = run_selfhost(dir, args, files);
    assert_eq!(ours.len(), files.len());
    let mut diffs = Vec::new();
    for (path, got) in files.iter().zip(&ours) {
        let want = rust(path);
        if *got != want {
            let (n, (w, g)) = want
                .lines()
                .chain(std::iter::repeat("(end)"))
                .zip(got.lines().chain(std::iter::repeat("(end)")))
                .enumerate()
                .find(|(_, (w, g))| w != g)
                .unwrap();
            diffs.push(format!(
                "{}: line {n}:\n  rust: {w}\n  ayu:  {g}",
                path.display()
            ));
        }
    }
    diffs
}

/// Every Ayu file in the repository.
fn repository_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in [
        "src",
        "examples",
        "tour",
        "bench/programs",
        "bench/json/langs/ayu",
        "tests",
        "selfhost",
    ] {
        ayu_files(&root.join(dir), &mut files);
    }
    files.sort();
    assert!(files.len() > 50, "{}", files.len());
    files
}

/// Writes `cases` to files of their own, runs `f` over them, and removes
/// them.
fn with_case_files<R>(name: &str, cases: &[&str], f: impl FnOnce(&[PathBuf]) -> R) -> R {
    let dir = std::env::temp_dir().join(format!("ayu-selfhost-{name}-{}", std::process::id()));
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
    let out = f(&files);
    std::fs::remove_dir_all(&dir).unwrap();
    out
}

/// `selfhost/typeck` reserves the names of the builtins the compiler has.
#[test]
fn builtin_names_agree() {
    let src = std::fs::read_to_string("selfhost/typeck/declare.ayu").unwrap();
    let list = src
        .split("fn builtin_fns() -> List[String] = [")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("builtin_fns in declare.ayu");
    // One per line, or several with `,` between them.
    let mut names: Vec<&str> = list
        .split([',', '\n'])
        .map(|n| n.trim().trim_matches('"'))
        .filter(|n| !n.is_empty())
        .collect();
    names.sort();
    assert_eq!(names, ayu::typeck::builtin_names());
}

/// Every Ayu file in the repository lexes the same in Ayu as in Rust.
#[test]
fn lexer_agrees_on_the_repository() {
    let files = repository_files();
    let diffs = differences("lexer", rust_tokens, &files);
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

/// Literals, layout and errors at their edges.
#[test]
fn lexer_agrees_on_edge_cases() {
    let cases = [
        // numbers
        "1_000 0 9223372036854775807 9223372036854775808 5.to_string() 1.5 1_0.2_5 6.02e23 1e9 2E-3 1e+5 3e 4e+",
        "1e308 1e309 0.0001e312 1e-400 00012.5e305 0.0",
        // a line that starts with `&&`, `||`, `|>` or `.name` goes on; `|` or `&` alone does not
        "a\n  // c\n  .b\n  // d\n  // e\n  |> f\n// g\nh\n  // i",
        "a\n  && b\n  || c\n  |> d\n  .e\n|x\n&y\n  &&\n||",
        "match x { a | b => 1 }",
        // template literals: `t` right before `"`, else a name
        "t\"a ${b} c\" t\"\" t \"x\" t+1 at\"y\" t\"\\${x}\"",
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
        // JavaScript's names, in a file that has its values
        "import \"std/js\"\na.toString({ xAxis: 1, X_AXIS  : 2 })",
        "import \"./v/x.mjs\"\na.b.innerHTML",
        "import \"std/js\"\nlet xAxis = 1",
        "import \"std/html\"\na.toString()",
        "a.b..c..=d -> => == != <= >= && || |> ! = < > + - * / % @ ? ; :",
        "x // comment\n// whole line\ny",
        "a\r\nb\tc\u{000C}d",
        "{ \"${ { x } }\" }",
        "a # b",
        "é",
        "",
        // markup: where it starts, tags, text, holes and controls
        "x = <p class=\"a ${b} c\" id=${d} hidden>Hi &amp; &#233;&nbsp;, ${n}!</p>\na <b\nreturn <br />",
        "f(<ul>\n  $for x in xs key x.id {\n    <li>${x}</li>\n  }\n</ul>, 1)",
        "<div>\n  $if a { <i>a</i> } else if b {\n    b\n  } else { c }\n  $match m {\n    Some(p) => <a href=\"${p}\">x</a>\n    None => {}\n  }\n</div>",
        "<p>fn f() { 1 } costs $5, $ifx $form ${\"}\"} <!-- a <b> --></p>",
        "<pre>\n  kept  \n</pre><textarea> \n x</textarea><script>if (a < b) { }</script>",
        "<p>\n  é 🐟 &nbsp;\n  </p>",
        // markup: errors
        "<ul><li>a</ul>",
        "<p><input></p>",
        "<Card></Card>",
        "x = <main>\n  <Counter />\n  <Row ${r} mark=\"-\" to_it=${a} />\n  <ui.Card a=\"b ${c}\"/><my_ui.Card/>\n</main>",
        "<Card a</Card>",
        "<Card>a</Card>",
        "<my_ui.Card>a <p>b</p></my_ui.Card>",
        "<ui.Card>a</ui.Car>",
        "<ui.Card>a</Card>",
        "<Card class-name=\"a\"/>",
        "<Card A=\"a\"/>",
        "<cArd/>",
        "<ui.card/>",
        "<Card ${a",
        "<p className=\"x\">a</p>",
        "<p>&copy;</p>",
        "<p>a & b</p>",
        "<p>a < b</p>",
        "<p>a</p",
        "<p class=1>a</p>",
        "<p $>a</p>",
        "<p>a",
        "<div>$if a { <p>a</div> }</div>",
        "<div>$if a { a } else x</div>",
        "<div>$if a { a",
        "<p>a <!-- b</p>",
        "<p>&#55296;</p>",
        "<p>&#+65;&#;</p>",
    ];
    let diffs = with_case_files("lexer", &cases, |files| {
        differences("lexer", rust_tokens, files)
    });
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

// ------------------------------------------------------------------ parser

/// What the Rust parser gives for `src`, in the format of
/// `selfhost/parser/dump.ayu`: one item a line, or the error.
fn rust_tree(src: &str) -> String {
    let program = match lex(src).and_then(|tokens| ayu::parser::parse(tokens, src)) {
        Ok(program) => program,
        Err(e) => return format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message),
    };
    dump_program(&program)
}

/// What the Rust compiler gives the type checker for `src`: the program
/// with the prelude, in the format of `rust_tree`; or the error.
fn rust_prepared(src: &str) -> String {
    let mut program = match lex(src).and_then(|tokens| ayu::parser::parse(tokens, src)) {
        Ok(program) => program,
        Err(e) => return format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message),
    };
    if let Err(e) = ayu::prepare(&mut program) {
        return format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message);
    }
    dump_program(&program)
}

/// The declarations the Rust type checker collects from the program at
/// `path` and the packages it imports, as `typeck::declarations` prints
/// them; or the error, without its file (the Ayu spans do not have one yet).
fn rust_declared(path: &Path) -> String {
    let mut program = match ayu::package::load(path, &mut Vec::new()) {
        Ok(program) => program,
        Err(e) => return format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message),
    };
    match ayu::prepare(&mut program).and_then(|()| ayu::typeck::declarations(&program)) {
        Ok(text) => text,
        Err(e) => format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message),
    }
}

/// Every Ayu file in the repository that `selfhost/parser` reads parses
/// to the same tree in Ayu as in Rust.
#[test]
fn parser_agrees_on_the_repository() {
    let files = repository_files();
    let diffs = differences("parser", rust_tree, &files);
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

/// Each construct, and each error, at its edges.
#[test]
fn parser_agrees_on_edge_cases() {
    let cases = [
        // `x += v` and the others
        "fn g() {\n  x += 1\n}",
        "fn g() {\n  x -= 1 - 2\n}",
        "fn g() {\n  x *= a + b |> f\n}",
        "fn g() {\n  x /=\n    2\n}",
        "fn g() {\n  x %= if a { 1 } else { 2 }\n}",
        "fn g() {\n  x+=1\n}",
        "fn g() {\n  x + = 1\n}",
        "fn g() {\n  x +=\n}",
        "fn g() {\n  match a { 1 => x += 1, _ => x -= 1 }\n}",
        "fn g() {\n  let y = x += 1\n}",
        "fn g() {\n  f(x += 1)\n}",
        "fn g() {\n  if x += 1 { }\n}",
        "fn g() {\n  p.x += 1\n}",
        "fn g() {\n  p.x = 1\n}",
        "fn g() {\n  xs[0] += 1\n}",
        "fn g() {\n  xs.at(0) += 1\n}",
        "fn g() {\n  1 += 1\n}",
        "fn g() {\n  x += { x = 5; 1 }\n}",
        "fn g() {\n  x += { let y = 1; x -= y; y }\n}",
        "fn g() {\n  x += { let x = 5; x }\n}",
        "fn g() {\n  x += { var x = 5; x }\n}",
        "fn g() {\n  x += y += 1\n}",
        "fn g() {\n  x\n  += 1\n}",
        "fn g() {\n  X += 1\n}",
        "fn g() {\n  let x += 1\n}",
        "fn g() {\n  x === 1\n}",
        "fn g() {\n  x ==+ 1\n}",
        // `xs[i]`, and assignments to a part of a variable
        "fn g() {\n  xs[0]\n}",
        "fn g() {\n  xs[0][1]\n}",
        "fn g() {\n  f(x)[0]\n}",
        "fn g() {\n  f(x) [0]\n}",
        "fn g() {\n  xs [0]\n}",
        "fn g() {\n  \"abc\"[0]\n}",
        "fn g() {\n  \"a${b}c\"[0]\n}",
        "fn g() {\n  [1, 2][0]\n}",
        "fn g() {\n  t.0[1]\n}",
        "fn g() {\n  t.0.1[1]\n}",
        "fn g() {\n  1[0]\n}",
        "fn g() {\n  x?[0]\n}",
        "fn g() {\n  xs[0]?\n}",
        "fn g() {\n  xs[0].len()\n}",
        "fn g() {\n  xs[0](1)\n}",
        "fn g() {\n  None[0]\n}",
        "fn g() {\n  P { x: 1 }[0]\n}",
        "fn g() {\n  (a, b)[0]\n}",
        "fn g() {\n  xs[a |> f]\n}",
        "fn g() {\n  xs[\n  0\n]\n}",
        "fn g() {\n  for x in xs[0] { }\n}",
        "fn g() {\n  if xs[0] { }\n}",
        "fn g() {\n  match xs[P { x: 1 }] { _ => 1 }\n}",
        "fn g() {\n  [xs[0], ys[1]]\n}",
        "fn g() {\n  -xs[0] + 1\n}",
        "fn g() {\n  true[0]\n}",
        "fn g() {\n  xs[0..2]\n}",
        "fn g() {\n  p.x = 1 + 2\n}",
        "fn g() {\n  p.x += a + b |> f\n}",
        "fn g() {\n  p.a.b.c = 1\n}",
        "fn g() {\n  p.0 = 1\n}",
        "fn g() {\n  p.0.1 -= 1\n}",
        "fn g() {\n  xs[0] = 1\n}",
        "fn g() {\n  xs[i] += 1\n}",
        "fn g() {\n  xs[i + 1] += f()\n}",
        "fn g() {\n  xs[-1] = 2\n}",
        "fn g() {\n  xs[i][j] = 1\n}",
        "fn g() {\n  xs[i][g(j)] = 1\n}",
        "fn g() {\n  xs[p.i].b[2].c *= 3\n}",
        "fn g() {\n  m.rows[i].n = m.rows[j].n\n}",
        "fn g() {\n  xs [0] = 1\n}",
        "fn g() {\n  xs[0]\n  [1] = 2\n}",
        "fn g() {\n  xs[] = 1\n}",
        "fn g() {\n  xs[1, 2] = 1\n}",
        "fn g() {\n  xs[0 = 1\n}",
        "fn g() {\n  xs[0] =\n    3\n}",
        "fn g() {\n  (p.x) = 1\n}",
        "fn g() {\n  (p).x = 1\n}",
        "fn g() {\n  f().x = 1\n}",
        "fn g() {\n  xs[0].f() = 1\n}",
        "fn g() {\n  xs[0]? = 1\n}",
        "fn g() {\n  -p.x = 1\n}",
        "fn g() {\n  p.x = { p = q; 1 }\n}",
        "fn g() {\n  p.x = { p.y = 2; 1 }\n}",
        "fn g() {\n  xs[0] = { xs[f([1])].b += 1; 2 }\n}",
        "fn g() {\n  p.x = { let p = 5; p }\n}",
        "fn g() {\n  p.x = { q.p = 5; 1 }\n}",
        "fn g() {\n  xs[0] = q.xs\n}",
        "fn g() {\n  p.x = p.y = 1\n}",
        "fn g() {\n  let y = p.x = 1\n}",
        "fn g() {\n  f(p.x = 1)\n}",
        "fn g() {\n  f(xs[0] = 1)\n}",
        "fn g() {\n  if p.x = 1 { }\n}",
        "fn g() {\n  if p.x += 1 { }\n}",
        "fn g() {\n  match a { 1 => p.x = 1, _ => xs[0] -= 1 }\n}",
        "fn g() {\n  p.x == 1\n}",
        "fn g() {\n  X[0] = 1\n}",
        "fn g() {\n  xs[if a { P { x: 1 } } else { b }] = 1\n}",
        // databases, tables and rows (std/db)
        "import \"std/db\"\n@table(\"t\")\nstruct S derives Table, Row {\n  @column(\"a \\\"b\\\" $c\")\n  x: Int\n  y: Int\n}",
        "import \"std/db\"\nstruct S derives Row {\n  @column(\"a\", of: 1)\n  x: Int\n}",
        "import \"std/db\"\nstruct S derives Row {\n  @column(a)\n  x: Int\n}",
        "import \"std/db\"\nstruct S derives Row {\n  @column(name: \"a\")\n  x: Int\n}",
        "import \"std/db\"\nstruct S derives Row {\n  @column(\"\")\n  x: Int\n}",
        "import \"std/db\"\nstruct S derives Row {\n  @column(\"a\")\n  @column(\"b\")\n  x: Int\n}",
        "import \"std/db\"\nstruct S derives Row {\n  @column(\"y\")\n  x: Int\n  y: Int\n}",
        "import \"std/db\"\n@column(\"a\")\nstruct S derives Row { x: Int }",
        "import \"std/db\"\n@column(\"a\")\nstruct S { x: Int }",
        "import \"std/db\"\nstruct S derives Json {\n  @column(\"a\")\n  x: Int\n}",
        "import \"std/db\"\n@column(\"a\")\nfn f() {}",
        "import \"std/db\"\nenum E {\n  @column(\"a\")\n  A\n}",
        "import \"std/db\"\nenum E derives Row {\n  @column(\"a\")\n  A\n}",
        "import \"std/db\"\n@database(\"b\")\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"b_2\")\npub struct B derives Database {}",
        "import \"std/db\"\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"b\")\nstruct B {}",
        "import \"std/db\"\n@database(\"B\")\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"2b\")\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"b-c\")\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"\")\nstruct B derives Database {}",
        "import \"std/db\"\n@database(b)\nstruct B derives Database {}",
        "import \"std/db\"\n@database(name: \"b\")\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"b\", x: 1)\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"b\")\n@database(\"c\")\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"b\")\nstruct B derives Database { x: Int }",
        "import \"std/db\"\n@database(\"b\")\nstruct B[T] derives Database {}",
        "import \"std/db\"\nenum B derives Database { C }",
        "import \"std/db\"\n@database(\"b\")\nenum B { C }",
        "import \"std/db\"\nstruct B {\n  @database(\"b\")\n  x: Int\n}",
        "import \"std/db\"\n@database(\"b\")\nfn f() {}",
        "import \"std/db\"\n@database(\"b\")\nstruct B derives Database, Database {}",
        "@database(\"b\")\nstruct B derives Database {}",
        "import \"std/db\"\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\")\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\")\nstruct S { x: Int }",
        "import \"std/db\"\nstruct S {\n  @table(\"a\")\n  x: Int\n}",
        "import \"std/db\"\n@table(\"a\")\nfn f() {}",
        "import \"std/db\"\n@table(\"a\")\nenum E { A }",
        "import \"std/db\"\n@table(\"b.a\", in: X)\nstruct S derives Table, Row { x: Int, y: Option[Int] }",
        "import \"std/db\"\n@table(\"a\\\"b$c\", in: X)\npub struct S derives Table { private x: Int }",
        "import \"std/db\"\n@table(\"a\", in: \"x\")\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\", in: Array[Int])\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\", in)\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(in: X)\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a.\")\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a.b.c\")\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"\", in: X)\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\", name: \"b\")\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\", other: 1)\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\")\n@table(\"b\")\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\",)\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\"\nstruct S derives Table { x: Int }",
        "import \"std/db\"\n@table(\"a\")\nstruct S[T] derives Table { x: T }",
        "import \"std/db\"\nstruct S[T] derives Row { x: T }",
        "import \"std/db\"\nstruct S derives Row { x: Int, y: String }",
        "import \"std/db\"\nstruct S derives Row {}",
        "import \"std/db\"\nenum E derives Row { A }",
        "import \"std/db\"\nenum E derives Table { A }",
        "import \"std/db\"\nenum E {\n  @table(\"a\")\n  A\n}",
        "import \"std/db\"\n@json(in: X)\nstruct S { x: Int }",
        // names: the case is the kind, and reserved words are none
        "fn myFunc() = 1",
        "struct My_Point { x: Int }",
        "fn f(_unused: Int, x2: Int, HTTPServer: Int) = 1",
        "fn f(test: Int) = test",
        "struct S { impl: Int }",
        "fn f() {\n  let import = 1\n}",
        "fn f() = x.trait",
        // `select`, `where`, `in`, `with` and `else`: names after a `.` or `fn` of the same line
        "impl Q {\n  fn select(self) = 1\n  fn where(self, n: Int where n > 0) -> Int where result > 0 = 1\n}",
        "fn f(q: Q) = q.select(1)\n  .where(2)\n  . where(3)",
        "fn f(q: Q) = q.\n  where(1)",
        "fn\nselect() = 1",
        "fn f(q: Q) = select(1)",
        "impl Q {\n  fn in(self, xs: Array[Int]) = 1\n}",
        "fn f(q: Q, xs: Array[Int]) {\n  for x in xs { q.in(xs) }\n}",
        "fn f(q: Q) = q.\n  in(1)",
        "fn f(q: Q) = in(1)",
        "fn f(c: C, ys: Array[Int]) {\n  for x in c.id.in(ys) { }\n}",
        "fn f(xs: Array[Int]) {\n  for x in xs.\n  in {}\n}",
        "impl Q {\n  fn with(self, q: Q) -> Q with Db = q.with(self)\n}",
        "fn f(g: fn(Int) -> Int with Db) -> Int with Db = pg.with(g).select(1)",
        "fn f(q: Q) = q.\n  with(1)",
        "fn f(q: Q) = with(1)",
        "impl Q {\n  fn else(self, n: Int) = if n > 1 { n } else { q.else(1) }\n}",
        "fn f(q: Q) = if q.else(1) { q\n  .else(2) } else { 3 }",
        "fn f(q: Q) = q.\n  else(1)",
        "fn f(q: Q) = else(1)",
        "fn f(a: Bool, q: Q) {\n  if a { q.\n  } else { 1 }\n}",
        "fn f(q: Q) = q.school()",
        // select: `let` takes a pattern, `_` is the default arm
        "fn f() = select {\n  let (a, b) = c.recv() => a + b\n  let _ = d.recv() => 0\n  _ => 1\n}",
        "fn f() = select { x = c.recv() => x }",
        "fn f() = select { c.recv() => 1, else => 2 }",
        "fn f() = select { let v = cancelled() => 1 }",
        "fn f() = select { let v = c.closed() => 1 }",
        // assignment: a statement, in a block or after an arm's `=>`
        "fn f(o: Option[Int]) {\n  var t = 0\n  t = t + 1\n  match o { Some(n) => t = t + n, None => {} }\n}",
        "fn f() { var t = 0\n  g(t = 1) }",
        "fn f() { var t = 0\n  if t = 1 { } }",
        "fn f() { var t = 0\n  while t = 1 { } }",
        "fn f() { var t = 0\n  let u = t = 1 }",
        // separators: a line end in `( )` and `[ ]`, a trailing `,`, never `,,`
        "fn f[T, U,](\n  a: T\n  b: U,\n) -> (T, U) = (\n  a\n  b\n)\nfn g() = [\n  1\n  2,\n]\nfn h(x: (Int, Int)) = match x { (a\n b) => a, }",
        "fn f() = [1,, 2]",
        "fn f() = g(1,, 2)",
        "fn f(o: Option[Int]) = match o { Some(n) => n,, None => 0 }",
        "struct P { x: Int,, y: Int }",
        "fn f(a: Int; b: Int) = a",
        "fn f() = (1\n- 2)",
        // insides hidden from other packages
        "pub opaque struct Admin { id: Int }\nopaque enum Role { Owner }\npub opaque linear struct Tx { id: Int }",
        "pub struct User { name: String, private hash: Int, @json(rename = \"p\") private private: Int }",
        "struct P { private: Int }\nopaque fn f() = 1",
        "fn f(xs: Array[Int]) -> Int\n  requires xs.len() > 0\n  cost n * log(n) where n = xs.len()\n  ensures result > 0\n= 1\nfn g(n: Int) -> Int cost n = n\nfn h() -> Int {\n  var cost = 1\n  cost = cost + 1\n  cost\n}",
        "fn f(xs: Array[Int]) -> Int\n  cost 1 where n = xs.len(), m = xs.len()\n= 1",
        "fn f(xs: Array[Int]) -> Int cost n where = 1",
        "test \"t\" for x: Int, xs: Array[(Int, String)] with Stdio { print(x) }\ntest \"u\" for s: String {}",
        // capability variables of structs
        "struct Routes[T, e] { hs: Array[fn(T) -> T with e] }\nimpl[T, e] Routes[T, e] { fn get[f](self, h: fn(T) -> T with e) -> Routes[T, e] = self }\nfn r(x: Routes[Int, Net, Db], y: Routes[Int], z: Routes[Int, e]) = 1",
        "struct A[e, f] { x: Int }",
        "struct A[T: Show] { x: T }",
        "struct A[e] = B omit(x)",
        "bench \"b\" for x: Int {}",
        "test \"t\" for x {}",
        // a test's cases
        "test \"t\" with Db {\n  each case {\n    let (a, b) = (1, 2)\n    run case(P { a })\n    g(b)\n  }\n  case \"one\" (p: P) { assert(p.a == 1) }\n\n  case \"two\" for x: Int, y: String { h(x) }\n}\ntest \"u\" {\n  case \"only\" {}\n}",
        "fn f() {\n  run case(1)\n}",
        "fn f(run: Int, case: Int, each: Int) = run + case + each",
        "test \"t\" {\n  each case { g() }\n  case \"a\" {}\n}",
        "test \"t\" {\n  each case {\n    run case()\n    run case()\n  }\n  case \"a\" {}\n}",
        "test \"t\" {\n  case \"a\" {}\n  case \"a\" {}\n}",
        "test \"t\" {\n  case \"a\" {}\n  each case { run case() }\n}",
        "test \"t\" {\n  each case { run case() }\n}",
        "test \"t\" {\n  case \"a\" {}\n  g()\n}",
        "test \"t\" for x: Int {\n  case \"a\" {}\n}",
        "test \"t\" for x: Int, {}",
        // an operator on the right of `|>`
        "fn f() = 3 |> double == 6",
        "fn f() = (3 |> double) == 6 && 1 + 2 |> g",
        // hints for mistakes other languages make natural
        "fn f() { g(xs[0]) }",
        "fn f() {\n  x += 1\n}",
        "fn f() {\n  p.x = 2\n}",
        "fn f() = g(0xff)",
        "fn f(x: Int) -> Int requires x > 0 with Stdio { x }",
        "fn f() {\n  if p == P { x: 1 } { 1 }\n}",
        "fn f() = match P { x: 1 } { _ => 1 }",
        "struct lower_struct { x: Int }",
        "struct S { MyField: Int, HTTPServer2x: Int }",
        "enum E { A, snake_variant }\nfn f(x: int) = x",
        // comparisons do not chain
        "fn f() = a < b < c",
        "fn f() = a == b != false",
        "fn f() = a < b == c < d && (a == b) == c",
        "pub opaque struct R[T] {\n  bit: Int\n  total: Int, limit: Int\n} where 0 <= bit && bit < 8\n  && f(total, [limit && 1]) && total >= 0\nstruct S { a: Int } where a > 0 || a < -1 && a != 3\nstruct T { a: Int } where (a > 0 || a < -1) && a |> g\nstruct U { a: Int } where a > 0 &&",
        "struct Q { a: Int } where\nstruct W { a: Int } where a &&& b",
        "fn f(x: Int) -> Int\n  requires x > 0\n  same as g\n  ensures result > 0\n= x\nfn h(x: Int) -> Int with Stdio same as g = x\nfn same(as: Int) -> Int = as",
        "fn f(x: Int) -> Int same as\n= x",
        "fn f(x: Int) -> Int same as G = x",
        // capabilities of the program's own
        "pub capability AllTenants\ncapability Audit\nfn f() with AllTenants, Audit, e = ()",
        "import \"lib\"\nfn f() with lib.AllTenants = ()",
        "capability lower",
        "pub capability",
        // markup, read into calls of std/html
        "import \"std/html\"\nfn f(xs: Array[Item], d: String) = <main class=\"todo ${d}\" hidden>\n  <h1>To do (${xs.len()})</h1>\n  <input value=${d} oninput=${fn(s) { Typed(s) }} />\n  <button onclick=${Add} disabled=${d == \"\"}>Add &amp; go</button>\n  $for t in xs key t.id {\n    <li>${t.text}</li>\n  }\n  $for (a, b) in pairs { <i>${a}</i> }\n</main>",
        "import \"std/html\" as h\nfn f(m: Option[Int], n: Int) -> Int {\n  let x = <nav>\n    $match m {\n      Some(p) if p > 0 => <a href=\"${p}.html\">${p}</a>\n      Some(_) => { zero }\n      None => {}\n    }\n    $if n < 0 { a } else if n == 0 { <b>z</b> } else { ${n} }\n    $if P { a } { x }\n  </nav>\n  return <br />\n}",
        "import \"std/html\"\nfn f(d: String) = <form>\n  <input value=${d} oninput=${Typed} />\n  <input value=${d} name=\"n\" oninput=${fn(s: String) -> Msg { Typed(s) }} />\n  <textarea>${d}</textarea>\n  <select>$for x in xs { <option value=${x}>${x}</option> }</select>${d}\n</form>",
        "fn f() = <p>a</p>",
        "import \"std/html\"\nfn f() = <p onclick>a</p>",
        "import \"std/html\"\nfn f() = <p><Counter /><Row ${r} mark=\"-\" a=${b}/>${x}</p>",
        "import \"std/html\"\nfn f() = <Counter />",
        "import \"std/html\"\nfn f() = <p>$match m { A => <Counter />, B => <i>b</i> }</p>",
        "import \"std/html\"\nfn f() = <p><html.Row /></p>",
        "import \"std/html\"\nfn f() = <p><ui.Row /></p>",
        "import \"std/html\"\nfn f() = <p><Row a /></p>",
        "import \"std/html\"\nfn f() = <p><Row a=${b} ${r} /></p>",
        "import \"std/html\"\nfn f() = <p><Row ${a} ${r} /></p>",
        "import \"std/html\"\nfn f() = <p><Row ${a b} /></p>",
        "import \"std/html\"\nfn f() = <p><Row",
        "import \"std/html\"\nfn f() = <p onclick=\"x\">a</p>",
        "import \"std/html\"\nfn f() = <p>${a</p>",
        "import \"std/html\"\nfn f() = <p>$if { a }</p>",
        "import \"std/html\"\nfn f() = <p>$for in xs { a }</p>",
        "import \"std/html\"\nfn f() = <p>$for x xs { a }</p>",
        "import \"std/html\"\nfn f() = <p>$match m { A => a }</p>",
        "import \"std/html\"\nfn f() = <p>$match m { A => <i>a</i> B => {} }</p>",
        "import \"std/html\"\nfn f() = <p>a",
        "import \"std/html\"\nfn f() = <p",
        "import \"std/html\"\nfn html() = 1\nfn g(html: Int) = <p>${html}</p>",
        // expressions
        "fn f() = t\"select ${a} and ${t\"b ${c}\"}\" + t\"\" + t\"d\" + t(t)",
        "fn f() = t\"a ${b\"",
        "fn f() = a |> g(1) |> h |> Some |> (fn(x) { x })(2)",
        "fn f() = 1..n + 1..=m",
        "fn f() = -a * !b + c % d / e - f == g != h < i <= j > k >= l && m || n",
        "fn f() = a - b * c - d",
        "fn f() = spawn g(1)",
        "fn f() = spawn x.g()",
        "fn f() = t.0.1.x.m(1)(2)?.y?",
        "fn f() = x.1e5",
        "fn f() = x 1_000.5",
        "fn f() = (1, 'a', \"s\", 2.5, true, false, ())",
        "fn f() = ((1), (2,), (1, 2, 3, 4, 5, 6, 7))",
        "fn f() = [1, [2, 3], []]",
        "fn f() = P { x, y: 1, z: Q { w } }",
        "fn f() = P {\n  x: 1\n  y\n}",
        "fn f() = P { x 1 }",
        "fn f() = if P { x } { 1 } else if a { 2 } else { P { x } }",
        "fn f() = if a { 1 }\nelse { 2 }",
        "fn f() = match x { P { a } => 1 }",
        "fn f() = match P { x } { _ => 1 }",
        "fn f() = match x {\n  Some(y) if y > 1 => y,\n  -3 => 0\n  (a, (b, c)) => a\n  \"s\" => 1, 'c' => 2, true => 3, _ => 4\n}",
        "fn f() = match x { 1 => 2 3 }",
        "fn f() = match x {\n  \"a\" | \"b\" => 1\n  Some(1) |\n  None if c => 2\n  _ => 3\n}",
        "fn f() = match x { Some(y) | None => 1 }",
        "fn f() = match x { A | => 1 }",
        "fn f() = match x { - a => 1 }",
        "fn f() = match x { 1 + 2 => 1 }",
        // struct patterns
        "fn f() = match x { P { a, b: Some(c), d: Q { e: _ } } => 1, Some(P {}) => 2 }",
        "fn f() {\n  let P { a, b: (c, d) } = x\n  for Q {\n    e\n    f: _\n  } in xs { e }\n}",
        "import \"db\"\nfn f(db.Row { id, value: v }: db.Row, P { a }: P) = fn(Q { b }: Q) { b }",
        "fn f() = match x { P { a, .. } => 1 }",
        "fn f() = match x { P { .. } => 1 }",
        "fn f() = match x { P { a b } => 1 }",
        "fn f() = match x { P { 1 } => 1 }",
        "fn f() = match x { P { a: } => 1 }",
        "import \"db\"\nfn f() = match x { P { db } => 1 }",
        "import \"db\"\nfn f() = match x { P { db: d } => d }",
        "fn f() = match x { P[Int] { a } => 1 }",
        "fn f() = while i < n invariant i >= 0\n  decreases n - i\n{ i = i + 1 }",
        "fn f() = while P { x } {}",
        "fn f() { for (a, _) in P { x } { continue }; break }",
        "fn f() = for x on xs {}",
        "fn f() { return }\nfn g() { return 1 }\nfn h() = match x { _ => return, }",
        "fn f() = ?todo + ?_x",
        "fn f() = select {\n  let v = a.recv() => v\n  b.recv() => 1, c.closed() => 2\n  _ => 3\n}",
        "fn f() = select { _ => 1, _ => 2 }",
        "fn f() = select { v = c.closed() => 1 }",
        "fn f() = select {\n  let v = a.recv() => v\n  cancelled() => 0\n  _ => 3\n}",
        "fn f() = select { cancelled() => 1, cancelled() => 2 }",
        "fn f() = select { v = cancelled() => 1 }",
        "fn f() = select { cancelled(1) => 1 }",
        "fn f() = school(deadline: Duration.ms(5 * n)) { spawn g() }",
        "fn f() = school(deadline: S { a: 1 }.a) { 1 }",
        "fn f() = school(budget: 5) { 1 }",
        "fn f() = school() { 1 }",
        "fn f() = school(deadline 5) { 1 }",
        "fn f() = school(deadline: 5 { 1 }",
        "fn f() = school(5) { 1 }",
        "fn f() = school(deadline: 5) { 1 }",
        "fn f() = school(deadline: 5, 6) { 1 }",
        "fn f() = school(deadline: 5, deadline: 6) { 1 }",
        "fn f(x: Int, *, low: Int, high: Int) = g(x, low: 1, high: h(a: 2)) + x.m(b: 3) + C(d: 4) |> k(e: 5)",
        "fn f(*, a: Int) = spawn g(1, b: 2)",
        "fn f(
  a: Int,
  *,
  b: Int,
) = 1",
        "fn f(a: Int, *) = 1",
        "fn f(p: P) = match p { Work(how: h, n: _) => h, Pair(a: Some(x), b: [y]) => x, Rest => 0 }",
        "fn f(p: P) = match p { Work(how:) => 1 }",
        "fn f(p: P) = match p { Work(how: h,) => 1 }",
        "@experimental(markup)\nimport \"std/html\"\nfn f() = <p>x</p>",
        "@experimental(markup, other,)\n\n@experimental(third)\nfn f() = 1",
        "@experimental()\nfn f() = 1",
        "@experimental(markup)\n@allow(unused)\nfn f() = 1",
        "fn g() = 1\n@experimental(markup)\nfn f() = 1",
        "fn f(a: Int, *,) = 1",
        "fn f(*, a: Int, *, b: Int) = 1",
        "fn f(*, (a, b): (Int, Int)) = 1",
        "fn f(* a: Int) = 1",
        "fn f() = g(a: )",
        "impl P { fn f(self, *, a: Int) = 1 }",
        "fn f() = select { c.send(1) => 1 }",
        "fn f() = school { let t = spawn g() }",
        "fn f() = \"a${b}c${ \"d${e}\" }${f.g(1)}\"",
        "fn f() = \"${a b}\"",
        "fn f() = fn(a, b: Int) -> Int { a } |> fn() { 1 }",
        "fn f() = fn(x: fn(Int) -> Int with Stdio, e, y: Int) {}",
        // blocks and statements
        "fn f() {\n  let x = 1\n  var y: Int = 2; let _ = 3\n  let (a, (b, c)) = t\n  a\n}",
        "fn f() { let (a, b) = t; }",
        "fn f() { let (a, b) = t a }",
        "fn f() { x = y = 1 }",
        "fn f() { 1 2 }",
        "fn f() { let 1 = 2 }",
        "fn f() { let x }",
        "fn f() {",
        // functions
        "pub fn f[T: Show + Eq, U, e](x: T where x > 0, y: fn(T) -> U with e) -> U where result > x\n  with Stdio, e\n  requires x < 10\n  ensures result != x\n= y(x)",
        "fn f() -> Int\n  requires a\n{\n  1\n}",
        "fn f[A, A]() = 1",
        "fn f[a, a]() = 1",
        "fn f[a, b, c, d, e, g, h, i]() = 1",
        "fn f[T: ]() = 1",
        "fn f(self) = 1",
        "fn f(x) = 1",
        "fn f() with Stdio requires a with Net = 1",
        "fn f() -> (A, B, C) = 1\nfn g() -> (Int) = 1\nfn h() -> () = ()\nfn k(x: Map[String, List[(Int, Bool)]]) = x",
        "fn f() -> (A, B, C, D, E, F, G) = 1",
        "fn f(x: fn() with A, B, y: Int) = 1",
        "fn f(x: Int) -> lower = 1",
        "test \"adds\" { assert(1 + 1 == 2) }\ntest \"io\" with Stdio, Fs { print(\"\\\"q\\\"\") }",
        "test adds {}",
        "bench \"sum\" with Spawn { let xs = [1, 2]\n measure { xs.len() } }",
        "bench sum {}",
        "fn f(measure: Bool) -> Int { if measure { 1 } else { 2 } }",
        "fn f(measure: Int) -> Int { let x = measure\n { 1 } }",
        "@allow(unused_variable, shadowing)\n@allow(x)\nfn f() = 1",
        "@deny(x) fn f() = 1",
        "@allow(1) fn f() = 1",
        // types
        "pub struct P[A, B] derives Eq, Ord, Show {\n  x: A, y: List[B]\n  z: fn(A) -> B\n}\nstruct E {}\nstruct Q derives Show { s: String }",
        "struct P { x: Int y: Int }",
        "struct P { X: Int }",
        "struct P { x Int }",
        "struct P[A, A] { x: A }",
        "struct P[a] { x: a }",
        "struct p { x: Int }",
        "struct P",
        "struct P { x: Int",
        "struct P derives { x: Int }",
        "struct P derives Clone { x: Int }",
        "struct P derives Json { x: Int }",
        "import \"std/json\" as j\nstruct E derives Json {}\nstruct P[A] derives Eq, Json { x: A, json: Option[List[A]] }",
        "import \"std/json\"\nenum C derives Json { Red, Green }\nenum One derives Json { Only }",
        "import \"std/json\"\nenum S[T] derives Json { Dot, Circle(Float), Maybe(Option[T]), Rect(Float, T), Label(text: String, size: Option[Int]), Half(Int, name: String) }",
        "struct P derives Eq, Show, Eq { x: Int }",
        "import \"std/html\" as h\nstruct B[T] derives With, Eq { a: T, c: h.Cmd, p: (Int, String), f: fn(T) -> Int }\nstruct E derives With {}",
        "enum N derives Eq, With { A }",
        "struct J[T, e] derives With, Show { n: T, run: fn(T) -> T with e }\nstruct H[e] derives Eq, With { n: Int }",
        "pub enum T[A] derives Eq, Ord, Show {\n  Leaf, Node(left: T[A], A, right: T[A])\n  Pair((A, A))\n}\nenum One derives Eq, Ord { Only(Int) }\nenum Unit derives Ord, Show { U }\nenum Empty derives Eq {}",
        "enum E { A(x: Int,), B() }",
        "enum E { A B }",
        "enum E { a }",
        "enum E { A(Int }",
        "enum E { A(x Int) }",
        "struct P derives Show { q: String }\nenum Q derives Show { A(Int, String) }",
        // derived structs
        "import \"lib\"\nstruct A = B omit(x, y) derives Eq, Show\npub struct C[T] = lib.D[T, List[Int]] pick(a) partial\nstruct E = F partial;\nstruct G = H pick(z) partial derives Ord",
        "import \"std/json\"\n@json(strict)\npub opaque linear struct A = B omit(id) derives Json",
        "fn f(omit: Int, pick: Int, partial: Int) = omit + pick + partial",
        "struct A = B",
        "struct A = B\nfn f() = 1",
        "struct A = B omit()",
        "struct A = B omit x",
        "struct A = B omit(x, y, x)",
        "struct A = B pick(x) omit(y)",
        "struct A = B partial partial",
        "struct A = B partial omit(x)",
        "struct A = B pick(x) derives Eq x",
        "struct A = B pick(x) { y: Int }",
        "struct A = b pick(x)",
        "struct A = B[Int pick(x)",
        "struct A = B[] pick(x)",
        "struct A[T] = pick(x)",
        "struct A = B pick(x) derives Clone",
        "struct A = B pick(x) derives Eq, Eq",
        "struct A = B pick(x) derives Json",
        "@json(strict) struct A = B pick(x)",
        "@allow(x) struct A = B pick(x)",
        // derived structs of several parts, and renames
        "import \"lib\"\nstruct A = B pick(x, y) + C pick(y as z) + lib.D[Int] partial derives Show\nstruct E = F + G\npub struct H[T] = I[T] omit(a) + J pick(b as c, d)",
        "struct A = B +\n  C pick(x)",
        "struct A = B pick(\n  x as y,\n  z\n) + C",
        "struct A = B pick(x)\n  + C",
        "struct A = B + C partial",
        "struct A = B partial + C",
        "struct A = B +",
        "struct A = B + pick(x)",
        "struct A = B + C foo",
        "struct A = B pick(x) + C pick(y) z",
        "struct A = B pick(x) + C partial derives Eq x",
        "struct A = B omit(x as y)",
        "struct A = B pick(x as x)",
        "struct A = B pick(x as)",
        "struct A = B pick(x as Y)",
        "struct A = B pick(x as y, x)",
        "struct A = B pick(x y)",
        "fn f(as: Int) -> Int = as",
        // traits and impls
        "pub trait Show {\n  fn to_string(self) -> String\n  fn show(self) -> String = self.to_string()\n  fn make(x: Int) -> Self; fn both(self, other: Self) -> Bool { true }\n}\ntrait Empty {}",
        "trait Show { fn f[T](self) -> T }",
        "trait Show { fn f(self) -> Int 1 }",
        "trait Show { f(self) }",
        "trait show {}",
        "trait Show",
        "impl[T: Show, U] Show for Box[T, U] {\n  fn to_string(self) -> String = \"box\"\n  pub fn new(x: T, y: Self) -> Self where result == y = Box(x)\n  fn id(self, f: fn(Self) -> List[Self]) -> Self { self }\n}\nimpl Point { fn origin() -> Point = Point { x: 0 }, fn norm(self) -> Int = 0 }\nimpl Empty {}",
        "import \"a\"\nimpl a.Show for a.Box { fn f(self: Int) = 1 }",
        "impl Point { fn f(x: Int, self) = 1 }",
        "impl Point { fn f(self, self) = 1 }",
        "impl[e] Point {}",
        "impl Box[T] for Point {}",
        "impl Show for () {}",
        "impl () {}",
        "impl fn() -> Int {}",
        "impl Point { let x = 1 }",
        "impl Point { fn f() = 1",
        "impl",
        "@allow(x) struct P {}",
        "@allow(x) impl P {}",
        "@allow(x) trait T {}",
        // attributes
        "@json(strict)\nstruct T derives Json {\n  id: Int\n  @json(name: \"created_at\")\n  created: String\n}",
        "enum S derives Json {\n  @json(name: \"in_progress\", n: 1, x: 1.5, y: true, z: false)\n  InProgress\n  Done\n}",
        "pub struct P derives Json { @json(a) x: Int, @json(b) y: Int }",
        "@json(strict) pub enum E derives Eq, Json { A }",
        "@allow(unused_variable)\npub fn f() = 1",
        "@allow(x) test \"t\" {}",
        "struct P {}\nimpl P {\n  @allow(x)\n  fn f(self) = 1\n}",
        "trait T {\n  @allow(x)\n  fn f(self) -> Int\n}",
        "@foo(x) fn f() = 1",
        "@Foo(x) fn f() = 1",
        "@ fn f() = 1",
        "@json fn f() = 1",
        "@json() struct P derives Json {}",
        "@json(1) struct P derives Json {}",
        "@json(a,) struct P derives Json {}",
        "@json(a b) struct P derives Json {}",
        "@json(a: x) struct P derives Json {}",
        "@json(a: -1) struct P derives Json {}",
        "@json(a: \"x${1}\") struct P derives Json {}",
        "@json(a, b, a) struct P derives Json {}",
        "@json(a: 1, a) struct P derives Json {}",
        "@allow(a: 1) fn f() = 1",
        "@allow(a, a) fn f() = 1",
        "@json(strict) fn f() = 1",
        "@json(strict) struct P { x: Int }",
        "struct P { @json(name: \"a\") x: Int }",
        "enum E derives Eq { @json(name: \"a\") A }",
        "@allow(x) enum E { A }",
        "struct P derives Json { @allow(x) x: Int }",
        "enum E derives Json { @allow(x) A }",
        "@json(strict) impl P {}",
        "@json(strict) trait T {}",
        "struct P {}\nimpl P {\n  @json(x)\n  fn f(self) = 1\n}",
        "trait T {\n  @json(x)\n  fn f(self) -> Int\n}",
        "@json(x) struct P derives Json { @json(name: 1) x: Int\n  @json(y) }",
        "@json(x) @json(y) struct P derives Json {}",
        "@allow(x) struct P derives Json { @json(a, a) x: Int }",
        "import \"std/json\"\n@json(strict)\nstruct T derives Json {\n  id: Int\n  @json(name: \"created_at\")\n  created: String\n  @json(name: \"a \\\"b\\\" \\\\ $c \\${d}\")\n  odd: Option[Int]\n}",
        "import \"std/json\"\n@json(strict) struct E derives Json {}\nstruct P[A] derives Json { @json(name: \"\") x: A }",
        "import \"std/json\"\nenum S derives Eq, Json {\n  @json(name: \"in_progress\")\n  InProgress\n  Done\n}",
        "import \"std/json\"\nenum S derives Json {\n  @json(name: \"dot \\\"d\\\"\")\n  Dot\n  @json(name: \"circle\")\n  Circle(Float)\n  @json(name: \"$\")\n  Rect(Float, Float)\n  @json(name: \"l\")\n  Label(text: String)\n}",
        "import \"std/json\"\n@json(strict)\n@json(strict)\nstruct P derives Json { x: Int }",
        "import \"std/json\"\nstruct P derives Json {\n  @json(name: \"a\")\n  @json(name: \"b\")\n  x: Int\n}",
        "import \"std/json\"\n@json(name: \"p\") struct P derives Json { x: Int }",
        "import \"std/json\"\n@json(strict: true) struct P derives Json { x: Int }",
        "import \"std/json\"\n@json(strict) enum E derives Json { A }",
        "import \"std/json\"\n@json(name: \"e\") enum E derives Json { A }",
        "import \"std/json\"\nstruct P derives Json { @json(strict) x: Int }",
        "import \"std/json\"\nstruct P derives Json { @json(name) x: Int }",
        "import \"std/json\"\nstruct P derives Json { @json(name: 1) x: Int }",
        "import \"std/json\"\nstruct P derives Json { @json(name: \"a\\tb\") x: Int }",
        "import \"std/json\"\nenum E derives Json { @json(strict) A }",
        "import \"std/json\"\nenum E derives Json { @json(name: true) A }",
        "import \"std/json\"\nstruct P derives Json { @json(name: \"y\") x: Int, y: Int }",
        "import \"std/json\"\nstruct P derives Json { y: Int, @json(name: \"y\") x: Int }",
        "import \"std/json\"\nstruct P derives Json { @json(name: \"z\") x: Int, @json(name: \"z\") y: Int }",
        "import \"std/json\"\nenum E derives Json { @json(name: \"B\") A, B }",
        "import \"std/json\"\nenum E derives Json { B(Int), @json(name: \"B\") A }",
        "import \"std/json\"\n@json(omit_none)\nstruct P derives Json { id: Int, note: Option[String], @json(name: \"n\") count: Option[Int] }",
        "import \"std/json\"\n@json(strict)\nstruct P derives Json {\n  @json(omit_none)\n  a: Option[Int]\n  b: Option[Int]\n  @json(omit_none, name: \"c d\")\n  c: Option[List[Int]]\n}",
        "import \"std/json\"\n@json(strict, omit_none) struct P derives Json { a: Int }",
        "import \"std/json\"\n@json(omit_none: true) struct P derives Json { a: Int }",
        "import \"std/json\"\nstruct P derives Json { @json(omit_none: 1) a: Option[Int] }",
        "import \"std/json\"\nstruct P derives Json { @json(omit_none) a: Int }",
        "import \"std/json\"\nstruct P derives Json { @json(omit_none) @json(omit_none) a: Option[Int] }",
        "import \"std/json\"\n@json(omit_none) enum E derives Json { A }",
        "import \"std/json\"\nenum E derives Json { @json(omit_none) A(Option[Int]) }",
        "import \"std/json\"\n@json(omit) struct P derives Json { a: Int }",
        "import \"std/json\"\nstruct P derives Json { @json(omit) a: Int }",
        "import \"std/json\"\n@json(names: \"camelCase\", omit_none)\nstruct A derives Json { created_at: String, v2_api_url: Option[Int], @json(name: \"ID\") user_id: Int, _x__y_: Int, x: Int }",
        "import \"std/json\"\n@json(names: \"PascalCase\") struct B derives Json { created_at: Int, x9y: Int }\n@json(names: \"kebab-case\") struct C derives Json { created_at: Int, x9y: Int }\n@json(names: \"SCREAMING_SNAKE_CASE\", strict) struct D derives Json { created_at: Int }\n@json(names: \"snake_case\") struct E derives Json { created_at: Int, _: Int }",
        "import \"std/json\"\n@json(names: \"snake_case\")\nenum E derives Json { InProgress, HTTPServer, Sha256Sum, @json(name: \"DONE\") Done, X }",
        "import \"std/json\"\n@json(names: \"kebab-case\") enum F derives Json { InFlight(Int), ABTest }\n@json(names: \"camelCase\") enum G derives Json { GoingOn, ABTest2, HTTPServer2Go }\n@json(names: \"SCREAMING_SNAKE_CASE\") enum H derives Json { StillOn, Ok2 }\n@json(names: \"PascalCase\") enum I derives Json { Still_On, A1b }",
        "import \"std/json\"\n@json(names: \"camel\") struct P derives Json { a: Int }",
        "import \"std/json\"\n@json(names: 1) struct P derives Json { a: Int }",
        "import \"std/json\"\n@json(names) enum E derives Json { A }",
        "import \"std/json\"\n@json(names: \"camelCase\") @json(names: \"snake_case\") struct P derives Json { a: Int }",
        "import \"std/json\"\nstruct P derives Json { @json(names: \"camelCase\") a: Int }",
        "import \"std/json\"\nenum E derives Json { @json(names: \"camelCase\") A }",
        "import \"std/json\"\n@json(names: \"camelCase\") struct P derives Json { a_b: Int, a__b: Int }",
        "import \"std/json\"\n@json(names: \"camelCase\") struct P derives Json { a_b: Int, @json(name: \"aB\") c: Int }",
        "import \"std/json\"\n@json(names: \"snake_case\") enum E derives Json { AB, Ab }",
        "import \"std/json\"\n@json(names: \"snake_case\", strict) enum E derives Json { A }",
        "import \"std/json\"\n@json(names: \"snake_case\", x) struct P derives Json { a: Int }",
        // (two with one name in Ayu are the type checker's to report)
        "struct P { a: Int, a: Bool }",
        "enum E { A, A }",
        "import \"std/json\"\nstruct P derives Json { a: Int, a: Bool }",
        "import \"std/json\"\nenum E derives Eq, Json { A, A(Int) }",
        "@json(x) pub fn f() = 1",
        "@json(x) import \"a\"",
        "@allow(x)",
        "pub impl P {}",
        "pub let x = 1",
        // imports and packages
        "import \"a/b\"\nimport \"c\" as d\nfn f(x: b.T) -> d.U[b.V] = b.g(d.h, b.K(1), d.S { x })\nfn g[T: b.Show]() = match x { b.K(y) => y, d.L => 1 }",
        "import \"a\"\nfn f() = a.1",
        "import \"a\"\nfn f() = match x { a.b => 1 }",
        "import \"a\"\nfn f(a: Int) = 1",
        "import \"a\"\nfn f() { let a = 1 }",
        "import \"a\"\nimport \"b/a\"",
        "import \"\"",
        "import \"/a\"",
        "import \"a//b\"",
        "import \"a/../b\"",
        "import \"a\\\\b\"",
        "import \"Abc\"",
        "import \"9a\"",
        "import a",
        "fn f() = 1\nimport \"a\"",
        // the top level
        "let x = 1",
        "",
        "\n\n// only comments\n",
        "fn f() = 1 fn g() = 2",
        "fn f() = \"\\t\\n\\\\ é 🐟\"",
        "fn f() = x\n  |> g\n  .h()",
        "fn f() = )",
        "fn f() = '\\n'\nfn g() = 1 'x'",
        "fn f() = 1 '\\''",
        "fn f() = 1 ?h",
        "fn f() = 1 \"s\\\"\"",
        "fn f() = 1 fn",
        "fn f() = 1 _",
        // generic traits
        "trait Hole[P, Q] { fn hole(self) -> P\n fn both(self) -> (P, Q) = (self.hole(), self.hole()) }",
        "impl[T: Show + lib.Eq[T]] Hole[List[T], Int] for Box[T] { fn hole(self) -> List[T] = Nil }",
        "fn f[H: Hole[Part] + Show, P, K: lib.Hole[fn(P) -> P]](x: H) = 1",
        "impl lib.Template[lib.Part] for Sql {}",
        "trait Hole[P, P] {}",
        "trait Hole[] {}",
        "trait Hole[p] {}",
        "fn f[H: Hole[]](x: H) = 1",
        "fn f[H: Hole[Int](x: H) = 1",
        // JavaScript's files, names, objects and elements
        "import \"./v/chart.js\"\nimport \"../a-b.mjs\" as ab\nfn f() = chart.Chart.new(ab, { type: \"bar\", \"a-b\": [1, [2]], match: {}, on: fn(s, e) { s }, chart })",
        "import \"./v/chart.js\"\nstruct S { c: Option[chart.Chart] }\nfn f(self_: js.Value, c: chart.Chart) -> chart.Chart { let d: chart.Chart = c }",
        "import \"./v/chart.js\"\nfn f(c: chart.chart) = c",
        "import \"./v/a-b.css\"\nimport \"../c.css\"\nfn f() = 1",
        "import \"./v/a.css\" as a",
        "import \"/v/a.css\"",
        "import \"https://x/a.css\"",
        "import \"./v/a-b.js\"",
        "import \"/v/a.js\"",
        "import \"https://x/a.js\"",
        "import \"./a.js\"\nimport \"./b/a.js\"",
        "import \"./a.js\" as aB",
        "import \"std/js\"\nfn f(a: js.Value) = a.type.match(1).innerHTML.0",
        "import \"std/js\"\nfn fooBar() = 1",
        "import \"std/js\"\nstruct S { fooBar: Int }",
        "import \"std/js\"\nfn f() = g(fooBar: 1)",
        "import \"std/js\"\nfn f() = js.of({ a: 1, a: 2 })",
        "import \"std/js\"\nfn f() = js.of({ a: 1, type })",
        "import \"std/js\"\nfn f() = js.of({ a: 1 b: 2 })",
        "import \"std/js\"\nfn f() = js.of({\n  a: 1\n\n  b: { c: 2 }\n})",
        "fn f() = g({ a: 1 })",
        "import \"std/html\"\nimport \"std/js\"\nfn f() = <p ayu:unmount=${c} id=\"a\" ayu:mount=${a}></p>",
        "import \"std/html\"\nimport \"std/js\"\nfn f() = <p ayu:mount=${a} ayu:mount=${b}></p>",
        "import \"std/html\"\nimport \"std/js\"\nfn f() = <p ayu:update=${a}></p>",
        "import \"std/html\"\nimport \"std/js\"\nfn f() = <p ayu:mount=\"a\"></p>",
        "import \"std/html\"\nfn f() = <p ayu:mount=${a}></p>",
        // newtypes
        "newtype UserId = Int derives Eq, Show\nfn f(u: UserId) -> Int = u.0",
        "pub opaque newtype Token = String\n@json(name: \"t\") newtype N = Int",
        "pub newtype P = (Int, List[String])",
        "newtype P[T] = Int\npub newtype Ids[T, U] = Array[(T, U)] derives Eq",
        "newtype P[] = Int",
        "newtype P Int",
        "newtype J = Int derives Eq, Json",
        "newtype = Int",
    ];
    let diffs = with_case_files("parser", &cases, |files| {
        differences("parser", rust_tree, files)
    });
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

/// Source as deep as the parser's limits allow, and one level deeper: both
/// parsers stop at the same place with the same error, and the one in Ayu,
/// run as WebAssembly, does not run out of stack below the limits.
#[test]
fn parser_agrees_on_deep_nesting() {
    let mut cases = Vec::new();
    for (_, make, deepest) in deep::CASES {
        cases.push(make(*deepest));
        cases.push(make(deepest + 1));
    }
    // A list literal is one level however long: both parsers take 10,000
    // elements, and refuse an element too tall among them.
    let items: Vec<String> = (0..10_000).map(|i| i.to_string()).collect();
    cases.push(format!("fn f() -> Int = [{}].len()\n", items.join(", ")));
    cases.push(format!(
        "fn f(x: Int) -> Int = [{}, x{}].len()\n",
        items.join(", "),
        " + 1".repeat(256)
    ));
    // The Rust parser and `rust_tree` recurse as deep as the source nests:
    // more than a test thread's stack holds in a debug build.
    let diffs = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let cases: Vec<&str> = cases.iter().map(String::as_str).collect();
            with_case_files("deep", &cases, |files| {
                differences("parser", rust_tree, files)
            })
        })
        .unwrap()
        .join()
        .unwrap();
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

// ------------------------------------------------------------- type checker

/// Every Ayu file in the repository, with the prelude added, is the same
/// program in Ayu as in Rust.
#[test]
fn prelude_agrees_on_the_repository() {
    let files = repository_files();
    let diffs = differences_with("typeck", &["prepare"], rust_prepared, &files);
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

/// Programs that define names the prelude has, and tests by one name.
#[test]
fn prelude_agrees_on_edge_cases() {
    let cases = [
        "fn main() {}",
        // a type of the prelude's name: the prelude's is renamed, with its
        // constructors, methods and what mentions it
        "enum Range { Empty, Span(Int, Int) }\nfn main() = for i in 0..3 {}",
        "enum List[T] { Nil, Cons(T, List[T]) }\nfn f(xs: List[Int]) = xs",
        "struct Map { x: Int }",
        "struct Map { x: Int }\nfn f(m: Map, r: Range) = match (m, r) { (Map { x }, Range { start, end: _ }) => x + start }",
        "enum Option2 { Cons }",
        "struct Tuple2 { a: Int }",
        // a function of the prelude's name: the prelude's is renamed
        "fn args() -> Int = 1",
        "fn list_len(x: Int) -> Int = x",
        "fn string_split() = 1",
        "fn map_insert() = 1",
        "struct Range { x: Int }\nfn float_to_string(x: Range) = 1",
        // a trait of the prelude's name: the prelude's is left out, and so
        // is what refers to it, until nothing more is
        "trait Show { fn to_string(self) -> String }",
        "trait Eq { fn eq(self, other: Self) -> Bool }",
        "struct Cons { x: Int }",
        // tests
        "test \"a\" {}\ntest \"b\" {}\ntest \"a\" {}",
        "test \"a\\\"b\" {}\ntest \"a\\\"b\" {}",
        "bench \"a\" { measure { 1 } }\ntest \"a\" {}\nbench \"a\" { measure { 2 } }",
        // errors before the prelude
        "fn f( = 1",
    ];
    let diffs = with_case_files("typeck", &cases, |files| {
        differences_with("typeck", &["prepare"], rust_prepared, files)
    });
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

/// Every Ayu file in the repository, with the packages it imports, has the
/// same declarations in Ayu as in Rust.
#[test]
fn declarations_agree_on_the_repository() {
    let files = repository_files();
    let diffs = differences_at("typeck", &["declare"], rust_declared, &files);
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

/// Declarations that the repository does not have: each error, and the
/// types and signatures that are rare in it.
#[test]
fn declarations_agree_on_edge_cases() {
    let cases = [
        // The levels of `Log`.
        "fn a() with Log[Debug] {}\nfn b(f: fn() with Log[Error]) with Log[Warn], Log[Info] {}",
        "fn a() with Log[Loud] {}",
        "fn a() with Stdio[Warn] {}",
        // types
        "struct P[A, B] { a: A, b: List[B], f: fn(A, Int) -> B with Stdio, Net, g: fn() }",
        // a struct's capability variable
        "struct R[T, e] { hs: Array[fn(T) -> T with e, Net] }\nimpl[T, e] R[T, e] { fn get(self, h: fn(T) -> T with e) -> R[T, e] = self }\nfn r[e]() -> R[Int, e] = R { hs: [] }\nfn a(x: R[Int], y: R[Int, Net, Db], z: R[String, Stdio]) = 1",
        "struct R[e] { x: Int }\nfn f(r: R[Array[Int]]) = 1",
        "struct R[e] { x: Int }\nfn f(r: R[Nope]) = 1",
        // a type after a comma in a fn type's `with` list
        "fn f(p: (fn() -> Int with Stdio, Int)) = 1",
        "fn f(p: ((fn() -> Int with Stdio), Int)) = 1",
        "enum E[T] { A, B(T, (Int, T)), C(x: Option[T], y: Result[Int, String]) }",
        "struct P { a: Float, b: Char, c: Bool, d: String, e: (), f: Bytes, g: Array[Int], h: Task[Int], i: Chan[Int], j: Listener, k: Conn }",
        "struct P { a: (Int, Bool, String, Char, Float, Int) }",
        "struct P { a: Float[Int], b: String[Bool] }",
        "struct P { a: Int[Bool] }",
        "struct P { a: Bool[Int] }",
        "struct P[T] { a: T[Int] }",
        "struct P { a: Q }",
        "import \"lib\"\nstruct P { a: lib.Q }",
        "struct P { a: Option }",
        "struct P { a: Option[Int, Int] }",
        "struct P { a: Int, a: Bool }",
        "struct P { a: Int, b: Nope, a: Bool }",
        "struct P {}\nstruct P {}",
        "struct P {}\nenum P { A }",
        "struct Int {}",
        "struct Float {}",
        "enum Option { A }",
        "enum Result { A }",
        "struct Task {}",
        "struct Bytes {}",
        "enum E {}",
        "enum E { None }",
        "enum E { Ok }",
        "enum E { A }\nenum F { A }",
        "enum E { A, A }",
        "enum E { A(Nope) }",
        "struct P { f: fn() with Nope }",
        "struct P { f: fn() with stdio }",
        // functions
        "fn f[T, U](x: T, g: fn(T) -> U) -> List[U] = Nil",
        "fn f[T, e](g: fn(T) with e) with Stdio, e = 1",
        "fn f[e, e2](g: fn() with e, h: fn() with e2) with e, e2 = 1",
        "fn f[T: Eq + Ord, U: Show](x: T, y: U) = 1",
        "fn f() with Stdio, Stdio = 1",
        "fn f[e](g: fn() with e) with e, e = 1",
        "fn f() with Nope = 1",
        "fn f() with nope = 1",
        "fn f[T: Nope](x: T) = 1",
        "import \"lib\"\nfn f[T: lib.Nope](x: T) = 1",
        "fn f() = 1\nfn f() = 2",
        "fn print() = 1",
        "fn close() = 1",
        "fn failed() = 1",
        "fn arg_count() = 1",
        "fn fs_take() = 1",
        "fn fs_list() = 1",
        "fn assert() = 1",
        "fn chan() = 1",
        "fn f(x: Nope) = 1",
        "fn f() -> Nope = 1",
        "test \"a\" {}\ntest \"b\" with Stdio {}",
        // traits and impls
        "trait T { fn f(self) -> Int\n fn g(self, x: Self) -> Self = self }\nstruct P {}\nimpl T for P { fn f(self) -> Int = 1 }",
        "trait T {}\ntrait T {}",
        "trait T { fn f(self)\n fn f(self) }",
        "trait T { fn f(self) -> Nope }",
        "trait T { fn f(self) }\nstruct P {}\nimpl T for P {}",
        "trait T { fn f(self) }\nstruct P {}\nimpl T for P { fn f(self) = 1 }\nimpl T for P { fn f(self) = 1 }",
        "trait T { fn f(self) }\nstruct P {}\nimpl T for P { fn g(self) = 1 }",
        "trait T { fn f(self) -> Int }\nstruct P {}\nimpl T for P { fn f(self) -> Bool = true }",
        "trait T { fn f(self, x: Self, y: Int) -> Self with Stdio }\nstruct P {}\nimpl T for P { fn f(self, x: P, y: Int) -> P with Net = self }",
        "trait T { fn f(x: Self) }\nstruct P {}\nimpl T for P { fn f(x: Int) = 1 }",
        "trait T { fn f(self) with Stdio, Net }\nstruct P {}\nimpl T for P { fn f(self) with Net = 1 }",
        "trait T { fn f(self, *, by: Int) }\nstruct P {}\nimpl T for P { fn f(self, by: Int) = 1 }",
        "trait T { fn f(self, x: Int) }\nstruct P {}\nimpl T for P { fn f(self, *, x: Int) = 1 }",
        "trait T { fn f(self, *, by: Int) }\nstruct P {}\nimpl T for P { fn f(self, *, times: Int) = 1 }",
        "trait T { fn f(self, *, by: Int) }\nstruct P {}\nimpl T for P { fn f(self, *, by: Int) = 1 }",
        "trait T { fn f(self) }\nimpl T for Nope { fn f(self) = 1 }",
        "impl Nope for Int { fn f(self) = 1 }",
        "import \"lib\"\nimpl lib.Nope for Int { fn f(self) = 1 }",
        "impl[A: Nope] Show for List[A] { fn to_string(self) -> String = \"\" }",
        "impl[A] Show for A { fn to_string(self) -> String = \"\" }",
        "impl Show for fn() { fn to_string(self) -> String = \"\" }",
        "struct P {}\nimpl P { fn f(self) = 1\n fn f(self) = 2 }",
        "struct P {}\nimpl P { fn f(self) = 1 }\nimpl P { fn f(self) = 2 }",
        "impl Int { fn twice(self) -> Int = self * 2 }\nimpl Bool { fn flip(self) -> Bool = !self }",
        "impl Int { fn to_string(self) -> String = \"\" }",
        "struct P[T] {}\nimpl[T: Show] Show for P[T] { fn to_string(self) -> String = \"\" }\nimpl[T] P[T] { fn new() -> P[T] = P {} }",
        "struct P derives Eq, Ord, Show { x: Int }\nenum E[T] derives Eq, Show { A, B(T) }",
        // derived structs
        "struct U derives Show { id: Int, private name: String, note: Option[String] }\nstruct N = U omit(id) derives Eq, Show\nstruct P = U partial\nstruct Q = N pick(note, name) partial derives Show",
        "struct Pg[T] { items: List[T], total: Int, c: fn(T) -> T with Stdio }\nstruct P2[T] = Pg[T] pick(items, total) derives Eq\nstruct P3 = Pg[Option[Int]] omit(total) partial\nstruct P4[A, B] = Pg[(A, B)] partial",
        "struct A = B pick(x) derives Show\nstruct B = C omit(y)\nstruct C { x: Int, y: Int }",
        "import \"std/json\"\n@json(names: \"camelCase\")\nstruct U derives Json { user_id: Int, @json(name: \"e\") e_mail: String }\nstruct N = U omit(user_id) derives Json\n@json(strict) struct M = U pick(e_mail) derives FromJson",
        "struct A = B pick(x)",
        "enum E { X }\nstruct A = E pick(x)",
        "struct A = Int pick(x)",
        "struct A = List[Int] partial",
        "struct U { a: Int }\nstruct A = U pick(b)",
        "struct U { a: Int }\nstruct A = U omit(a, b)",
        "struct U { a: Int }\nstruct A = U omit(a)",
        "struct E {}\nstruct A = E partial",
        "struct U[T] { a: T }\nstruct A = U pick(a)",
        "struct U { a: Int }\nstruct A = U[Int] pick(a)",
        "struct A = A pick(x)",
        "struct A = B pick(x)\nstruct B = A pick(x)",
        "struct A = B pick(x)\nstruct B = C pick(x)\nstruct C = B pick(x)",
        "struct U { a: Int }\nstruct A = U pick(a)\nstruct A { b: Int }",
        "struct U { a: Nope }\nstruct A = U pick(a)",
        "struct U { a: Int }\nstruct A = U pick(a)\nimpl A { fn from(x: Int) -> A = A { a: x } }",
        "struct U { s: Secret[String] }\nstruct A = U partial derives Show",
        // derived structs of several parts, and renames
        "struct O { id: Int, total: Int, note: Option[String] }\nstruct U { id: Int, email: String }\nstruct L = O pick(id, total) + U pick(id as user_id, email) derives Eq, Show\nstruct R = O omit(note) + U pick(email) partial derives Show\nstruct T = O pick(id) + O pick(id as again) + U pick(email as mail)",
        "import \"std/json\"\n@json(names: \"camelCase\")\nstruct U derives Json { user_id: Int, @json(name: \"e\", omit_none) e_mail: Option[String], @json(name: \"n\") nick: String }\nstruct O { id: Int }\n@json(names: \"camelCase\")\nstruct N = O + U pick(e_mail as contact_mail, user_id, nick as nick_name) derives Json",
        "struct Pg[T] { items: List[T], total: Int }\nstruct U { id: Int }\nstruct R[T] = Pg[T] pick(items) + U pick(id as user_id) derives Eq\nstruct S = Pg[String] + U pick(id) partial",
        "struct A = B pick(x) + C pick(y)\nstruct B = C pick(x)\nstruct C { x: Int, y: Int }",
        "struct O { id: Int }\nstruct U { id: Int }\nstruct L = O + U",
        "struct O { id: Int }\nstruct U { id: Int, name: String }\nstruct L = O pick(id) + U pick(name, id)",
        "struct U { id: Int, name: Int }\nstruct L = U pick(id as name, name)",
        "struct O { id: Int }\nstruct U { id: Int }\nstruct L = O + U pick(id as uid) + O pick(id as uid)",
        "struct O { id: Int }\nstruct U { id: Int }\nstruct L = O + U omit(id)",
        "struct O { id: Int }\nstruct L = O + Nope",
        "struct O { id: Int }\nenum E { X }\nstruct L = O + E",
        "struct O { id: Int }\nstruct U { id: Int }\nstruct L = O + U pick(nope as x)",
        "struct O { id: Int }\nstruct P[T] { x: T }\nstruct L = O + P",
        "struct O { id: Int }\nstruct A = O + B pick(x)\nstruct B = A pick(id)",
        "struct O { id: Int }\nstruct A = O pick(id) + A pick(id as x)",
        "struct O { id: Int }\nstruct U { uid: Int }\nstruct L = O + U\nimpl L { fn from(o: O) -> L = L { id: o.id, uid: 0 } }",
        "struct P {}\nimpl Eq for P { fn eq(self, other: P) -> Bool = true }\nimpl Ord for P { fn compare(self, other: P) -> Int = 0 }",
        // capabilities of the program's own
        "pub capability AllTenants\ncapability Audit\nfn f(g: fn() with Audit) with AllTenants, Audit, Stdio = g()",
        "capability Net",
        "capability A\ncapability A",
        "fn f() with lib.Nope = ()",
        // logs: the built-in capability `Log`, and the builtin beneath
        "capability Audit\nfn f(m: LogMessage) with Log, Audit = log_info(m)",
        "capability Log",
        "fn log_write() = ()",
        // a default does not replace the type's own method of its name
        "trait T { fn g(self) -> Int = 1 }\nstruct P {}\nimpl P { fn g(self) -> Int = 2 }\nimpl T for P {}",
        // generic traits: one type implements one more than once
        "struct Part {}\nstruct Html {}\ntrait Hole[P] { fn hole(self) -> P\n fn twice(self) -> List[P] = [self.hole()] }\nimpl Hole[Part] for Int { fn hole(self) -> Part = Part {} }\nimpl Hole[Html] for Int { fn hole(self) -> Html = Html {} }\nimpl[T] Hole[List[T]] for List[T] { fn hole(self) -> List[T] = self\n fn twice(self) -> List[List[T]] = [self] }\nfn f[H: Hole[Part] + Show, P, K: Hole[P]](x: H, y: K) -> P = y.hole()",
        "trait Make[P] { fn make(parts: List[P]) -> Self }\nstruct Sql {}\nimpl Make[Int] for Sql { fn make(parts: List[Int]) -> Sql = Sql {} }\nimpl Make[String] for Sql { fn make(parts: List[String]) -> Sql = Sql {} }",
        "trait Hole[P] { fn hole(self) -> P }\nimpl Hole[Int] for Bool { fn hole(self) -> Int = 1 }\nimpl Hole[Int] for Bool { fn hole(self) -> Int = 2 }",
        "trait Hole[P] { fn hole(self) -> P }\nimpl[T] Hole[T] for List[T] { fn hole(self) -> T = self.head() }\nimpl[U] Hole[U] for List[U] { fn hole(self) -> U = self.head() }",
        "trait Hole[P] { fn hole(self) -> P }\nimpl Hole for Bool { fn hole(self) -> Int = 1 }",
        "trait Hole[P] { fn hole(self) -> P }\nimpl Hole[Int, Int] for Bool { fn hole(self) -> Int = 1 }",
        "trait Hole[P] { fn hole(self) -> P }\nimpl Hole[Nope] for Bool { fn hole(self) -> Int = 1 }",
        "trait Hole[P] { fn hole(self) -> P }\nimpl Hole[Int] for Bool { fn hole(self) -> Bool = true }",
        "trait Hole[P] { fn hole(self) -> P }\nimpl Hole[Int] for Bool {}",
        "trait Hole[P] { fn hole(self) -> P }\nfn f[H: Hole](x: H) = 1",
        "trait Hole[P] { fn hole(self) -> P }\nfn f[H: Hole[Nope]](x: H) = 1",
        "fn f[T: Show[Int]](x: T) = 1",
        "trait A[P] { fn f(self) -> P }\ntrait B[P] { fn f(self) -> P }\nimpl A[Int] for Bool { fn f(self) -> Int = 1 }\nimpl B[Int] for Bool { fn f(self) -> Int = 1 }",
        "trait A[P] { fn f(self) -> P }\nimpl Bool { fn f(self) -> Int = 1 }\nimpl A[Int] for Bool { fn f(self) -> Int = 1 }",
        // A function the program writes in place of one a `derives` would;
        // a trait's methods are not given way.
        "struct S derives With { a: Int, b: Int }\nimpl S { fn with_a(self, n: String) -> S = self }",
        "struct S derives With { a: Int, b: Int }\nfn f(s: S) -> S = s.with(b: s.a, a: s.b)",
        "struct S derives With { a: Int }\nfn f(s: S) -> S = s.with(b: 1)",
        "struct S derives With { a: Int }\nfn f(s: S) -> S = s.with_a(1)",
        "struct J[T, e] derives With { n: T, run: fn(T) -> T with e }\nfn f[e](j: J[Int, e]) -> J[Int, e] = j.with(n: 2)",
        "struct J[T, e] derives With { n: T, run: fn(T) -> T with e }\nfn f(j: J[Int], g: fn(Int) -> Int with Net) -> J[Int] = j.with(run: g)",
        "struct S derives With { a: Int }\nfn f(s: S) -> S = s.with(a: \"x\")",
        "struct S { a: Int }\nfn f(s: S) -> S = s.with(a: 1)",
        "fn f(n: Int) -> Int = n.with(a: 1)",
        "fn f() -> Int = with(a: 1)",
        "import \"std/db\"\n@table(\"orders\")\nstruct O derives Table, Row { id: Int }\nimpl O { fn table() -> Int = 7 }",
        "import \"std/db\"\nstruct B derives Row { id: Int }\nimpl B { fn as(n: Int) -> Int = n }",
        "struct S derives Show { a: Int }\nimpl Show for S { fn to_string(self) -> String = \"s\" }",
        "struct S { a: Int }\nimpl S { fn f(self) -> Int = 1 }\nimpl S { fn f(self) -> Int = 2 }",
    ];
    let diffs = with_case_files("declare", &cases, |files| {
        differences_at("typeck", &["declare"], rust_declared, files)
    });
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

/// Programs with packages of their own: what the loader reads and renames,
/// and each error it gives.
#[test]
fn declarations_agree_with_packages() {
    let root = std::env::temp_dir().join(format!("ayu-selfhost-packages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    // two files, a private type, a trait, an impl, a test, and an import of
    // its own
    write(
        "shapes/a.ayu",
        "import \"util\"\npub struct Point { x: Int, y: Int }\nstruct Secret { s: Int }\npub trait Shape { fn area(self) -> Int }\nimpl Shape for Point { fn area(self) -> Int = util.twice(self.x) }\ntest \"inside\" {}\n",
    );
    write(
        "shapes/b.ayu",
        "pub enum Kind { Round, Square(Point) }\nfn helper(s: Secret) -> Int = s.s\nimpl Point { fn sum(self) -> Int = self.x + self.y }\n",
    );
    write("util/util.ayu", "pub fn twice(x: Int) -> Int = x * 2\n");
    // derived structs: private fields, an opaque struct, a private type in a
    // public field, and derived structs of the package's own
    write(
        "acct/acct.ayu",
        "pub enum Plan { Free, Pro }\nstruct Token { t: Int }\npub struct Account derives Show { id: Int, plan: Plan, private hash: String, token: Token, f: fn() with Audit }\npub capability Audit\npub opaque struct Admin { id: Int }\nstruct Hidden { x: Int }\npub struct View = Account omit(hash) derives Show\npub struct Mine[T] = Account pick(id, hash) partial\n",
    );
    // tables, one private, and a row picked from them
    write(
        "tables/tables.ayu",
        "import \"std/db\"\npub struct Main {}\n@database(\"crm\")\npub struct Crm derives Database {}\n@table(\"orders\")\npub struct Order derives Table, Row { id: Int, total: Int }\n@table(\"hidden\")\nstruct Hidden derives Table { x: Int }\npub struct Line = Order + Hidden derives Row\npub struct Plain { x: Int }\n",
    );
    write("deep/inner/inner.ayu", "pub fn here() -> Int = 1\n");
    write("cyc_a/a.ayu", "import \"cyc_b\"\npub fn fa() -> Int = 1\n");
    write("cyc_b/b.ayu", "import \"cyc_a\"\npub fn fb() -> Int = 1\n");
    write("empty/readme.txt", "");
    write("broken/broken.ayu", "pub fn f( = 1\n");
    write(
        "dir_main/one.ayu",
        "pub fn main() with Stdio { print(two()) }\n",
    );
    write(
        "dir_main/two.ayu",
        "import \"util\"\nfn two() -> Int = util.twice(1)\n",
    );
    let cases = [
        "import \"shapes\"\nimport \"util\"\nstruct Point { z: Int }\nstruct Sq { side: Int }\nimpl shapes.Shape for Sq { fn area(self) -> Int = self.side }\npub fn main() -> Int = shapes.Point { x: 1, y: 2 }.sum() + util.twice(1)",
        "import \"shapes\" as s\nfn f(p: s.Point, k: s.Kind) -> Int = 1",
        "import \"shapes\"\nfn f(x: shapes.Secret) = 1",
        "import \"shapes\"\nfn f[T: shapes.Nope](x: T) = 1",
        "import \"deep/inner\"\npub fn main() -> Int = inner.here()",
        "import \"cyc_a\"\npub fn main() = 1",
        "import \"nope\"",
        "import \"empty\"",
        "import \"broken\"",
        "import \"std/nothing\"",
        "import \"github.com/x\"",
        "import \"github.com/someone/ayu-thing/sub\"",
        "import \"std/json\"\nstruct Todo derives Json { title: String, done: Bool }",
        "import \"std/browser\"\nimport \"std/html\"\nfn view(n: Int) -> html.Html[Int] = html.text(\"${n}\")\npub fn main() -> browser.App[Int] with Dom = browser.page_app(0, view, fn(n, _) { n })",
        "import \"util\"\nimport \"util\"\nfn twice() = 1",
        "import \"acct\"\nenum Plan { Mine }\nstruct Token { u: Int }\nstruct Card = acct.Account pick(id, plan, token, f) derives Show\nstruct Small = acct.View pick(plan) partial\nstruct Two = acct.Mine[Int] pick(id)",
        "import \"acct\"\nstruct C = acct.Account pick(id, hash)",
        "import \"acct\"\nstruct C = acct.Account omit(id)",
        "import \"acct\"\nstruct C = acct.Account partial",
        "import \"acct\"\nstruct C = acct.Account omit(hash, nope)",
        "import \"acct\"\nstruct C = acct.Admin pick(id)",
        "import \"acct\"\nstruct C = acct.Hidden pick(x)",
        "import \"acct\"\nstruct C = acct.Plan pick(x)",
        "import \"acct\"\nstruct C = acct.Nope pick(x)",
        "import \"acct\"\nstruct C = Account pick(id)",
        "import \"acct\"\nstruct Token { u: Int }\nstruct Row = acct.Account pick(id as account_id, token) + acct.View pick(plan) + Token derives Show",
        "import \"acct\"\nstruct C = acct.View pick(id) + acct.Account pick(hash as h)",
        "import \"acct\"\nstruct C = acct.View pick(id) + acct.Account omit(id)",
        "import \"acct\"\nstruct C = acct.View pick(id as x) + acct.Admin",
        // tables, and rows picked from them in this package and in another
        "import \"std/db\"\nimport \"tables\"\nstruct B {}\n@table(\"s.a\", in: B)\nstruct A derives Table, Row { id: Int, n: Option[String] }\n@table(\"c\", in: tables.Main)\nstruct C derives Table { id: Int }\nstruct L = A pick(id) + tables.Order pick(total as t) derives Row\nstruct M = L pick(t) derives Row\nstruct P = tables.Order partial\nstruct Q = A + P pick(total) + C pick(id as c) derives Row\nstruct V = tables.Line pick(total) derives Row\nstruct W = tables.Plain pick(x) + A pick(id) derives Row",
        "import \"tables\"\nstruct L = tables.Order pick(id) derives Row",
        "import \"std/db\"\nimport \"tables\"\n@table(\"c\", in: tables.Nope)\nstruct C derives Table { id: Int }",
        "import \"std/db\"\nimport \"tables\"\n@database(\"b\")\nstruct B derives Database {}\n@table(\"a\", in: B)\nstruct A derives Table { id: Int }\n@table(\"c\", in: tables.Crm)\nstruct C derives Table { id: Int }",
        "import \"std/db\"\nimport \"tables\"\n@database(\"crm\")\nstruct B derives Database {}",
        "import \"std/db\"\n@database(\"b\")\nstruct B derives Database {}\n@database(\"c\")\nstruct C derives Database {}\n@database(\"b\")\nstruct D derives Database {}",
        "import \"std/db\"\n@table(\"a\")\nstruct A derives Table {\n  @column(\"a_id\")\n  id: Int\n  @column(\"n\")\n  name: String\n}\nstruct B = A pick(id, name as other) derives Row\nstruct C = A omit(id)",
        "import \"std/db\"\nstruct A derives Row {\n  @column(\"b\")\n  id: Int\n}\nstruct D { b: Int }\nstruct B = A + D derives Row",
    ];
    let mut files: Vec<PathBuf> = cases
        .iter()
        .enumerate()
        .map(|(i, src)| {
            let path = root.join(format!("case{i}.ayu"));
            std::fs::write(&path, src).unwrap();
            path
        })
        .collect();
    // a program below the project root imports from the root
    write(
        "app/main.ayu",
        "import \"util\"\npub fn main() -> Int = util.twice(2)\n",
    );
    files.push(root.join("app/main.ayu"));
    files.push(root.join("dir_main"));
    files.push(root.join("missing.ayu"));
    let diffs = differences_at("typeck", &["declare"], rust_declared, &files);
    std::fs::remove_dir_all(&root).unwrap();
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
}

// ------------------------------------------------------------------ bodies

/// The bodies of the main package's functions as the Rust type checker
/// checks them (`typeck::bodies`), or the error that comes before them.
fn rust_bodies(path: &Path, stage: &str) -> String {
    // (On the stack the `ayu` command gives it.)
    ayu::on_compiler_stack(|| {
        let mut program = match ayu::package::load(path, &mut Vec::new()) {
            Ok(program) => program,
            Err(e) => return format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message),
        };
        let typed = ayu::prepare(&mut program).and_then(|()| {
            ayu::lower_cases(&mut program)?;
            ayu::lower_for_tests(&mut program);
            match stage {
                "instances" => ayu::typeck::instances(&program),
                "linked" => ayu::typeck::linked(&program),
                "built" => ayu::typeck::built(&program),
                "counted" => ayu::typeck::counted(&program),
                "regioned" => ayu::typeck::regioned(&program),
                "ranges" => ayu::typeck::ranges(&program),
                _ => ayu::typeck::bodies(&program, stage == "all_bodies"),
            }
        });
        match typed {
            Ok(text) => text,
            Err(e) => format!("error {}:{}: {}\n", e.span.line, e.span.col, e.message),
        }
    })
}

/// Compares the bodies of every function that `selfhost/typeck` checks, and
/// gives the differences, how many functions agree, and what the others
/// (`todo`) wait for.
fn compare_bodies(files: &[PathBuf], stage: &str) -> (Vec<String>, usize, BTreeMap<String, usize>) {
    let ours = run_selfhost("typeck", &[stage], files);
    assert_eq!(ours.len(), files.len());
    let (mut diffs, mut same, mut waiting) = (Vec::new(), 0, BTreeMap::new());
    for (path, got) in files.iter().zip(&ours) {
        let want = rust_bodies(path, stage);
        if want.lines().count() != got.lines().count() {
            diffs.push(format!("{}: not as many functions", path.display()));
            continue;
        }
        for (w, g) in want.lines().zip(got.lines()) {
            let head = g.split(' ').take(2).collect::<Vec<_>>().join(" ");
            if let Some(what) = g.strip_prefix(&format!("{head} todo ")) {
                if !w.starts_with(&format!("{head} ")) {
                    diffs.push(format!("{}:\n  rust: {w}\n  ayu:  {g}", path.display()));
                }
                *waiting.entry(what.to_string()).or_insert(0) += 1;
            } else if w == g {
                same += 1;
            } else {
                diffs.push(format!("{}:\n  rust: {w}\n  ayu:  {g}", path.display()));
            }
        }
    }
    (diffs, same, waiting)
}

/// A program whose test mocks a function: compared as the Rust compiler
/// lowers it for its tests, the target's body is the guard, and the real one
/// an instance of its own.
const MOCKED: &str = r#"
fn charge(key: String, yen: Int) -> Result[(), String] with Net = Ok(())

fn pay(id: Int) -> Int with Net = match charge("o", id) {
  Ok(_) => 1,
  Err(_) => 2,
}

struct Client { base: String }

impl Client {
  fn send(self, n: Int) -> Int with Net = n + 1
}

test "t" with Net, Test {
  mock(charge, fn(key, yen) {
    let _ = charge(key, yen)
    Err("x")
  })
  mock(Client.send, fn(c, n) { c.send(n) * 2 })
  assert_eq(pay(7), 2)
  assert_eq((Client { base: "" }).send(1), 4)
}
"#;

/// A program that imports every standard package.
fn every_package() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/std");
    let mut packages: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    packages.sort();
    let imports: Vec<String> = packages
        .iter()
        .map(|p| format!("import \"std/{p}\"\n"))
        .collect();
    imports.concat()
}

/// What `stage` (`instances`, `linked`, `built`, `counted` or `ranges`) prints of `files`, compared: the
/// functions each program comes to run, in whichever order, and their bodies
/// (in `instances` those of the generic ones).
fn compare_instances(
    files: &[PathBuf],
    stage: &str,
) -> (Vec<String>, usize, BTreeMap<String, usize>) {
    let ours = match stage {
        "counted" => run_selfhost("perceus", &[], files),
        "regioned" => run_selfhost("perceus", &["--regions"], files),
        "ranges" => run_selfhost("range", &[], files),
        _ => run_selfhost("typeck", &[stage], files),
    };
    assert_eq!(ours.len(), files.len());
    let (mut diffs, mut same, mut waiting) = (Vec::new(), 0, BTreeMap::new());
    let by_name = |text: &str| -> BTreeMap<String, String> {
        let part = |l: &str| {
            l.split_once('\t')
                .map(|(n, b)| (n.to_string(), b.to_string()))
        };
        text.lines()
            .map(|l| part(l).unwrap_or_else(|| (l.to_string(), String::new())))
            .collect()
    };
    for (path, got) in files.iter().zip(&ours) {
        if let Some(what) = got.strip_prefix("todo ") {
            *waiting.entry(what.trim().to_string()).or_insert(0) += 1;
            continue;
        }
        let want = rust_bodies(path, stage);
        let want = by_name(&want);
        let got = by_name(got);
        for (name, w) in &want {
            match got.get(name) {
                Some(g) if g == w => same += usize::from(!w.is_empty()),
                g => diffs.push(format!(
                    "{}:\n  rust: {name} {w}\n  ayu:  {}",
                    path.display(),
                    g.map_or("none".to_string(), |g| format!("{name} {g}"))
                )),
            }
        }
        for name in got.keys().filter(|n| !want.contains_key(*n)) {
            diffs.push(format!("{}:\n  rust: none\n  ayu:  {name}", path.display()));
        }
    }
    (diffs, same, waiting)
}

/// The generic functions that the repository's programs and the standard
/// packages call, with the types they are called with. The number only
/// grows.
#[test]
fn bodies_agree_on_instances() {
    let check = || {
        // A generic function calling itself with ever larger types is an
        // error, not a checker that never ends.
        let grows = "fn g[T](x: T) -> Int = g([x])\nfn f() -> Int = g(1)\n";
        with_case_files("instances", &[&every_package(), grows], |files| {
            let all = [&repository_files()[..], files].concat();
            compare_instances(&all, "instances")
        })
    };
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, waiting) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
    println!("{same} instances agree; waiting: {waiting:#?}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(same >= 15000, "only {same} instances agree");
}

/// Types that hold a `PII` or a `Secret` in different places, and a function
/// that takes none.
macro_rules! personal_types {
    () => {
        "struct Customer { id: Int, email: PII[String] }
struct Order { at: Int, by: Array[Option[Customer]] }
enum Event { Opened(Int), Signed(who: Customer), Key(Secret[String]) }
struct Plain { id: Int, names: Array[String], next: Option[Plain] }
struct Tree[T] { value: T, below: Array[Tree[T]] }
struct Grows[T] { value: T, more: Option[Grows[Array[T]]] }
struct Late { next: Option[Late], email: PII[String] }
fn leave[T: PIIFree](x: T) {}
"
    };
}

/// Every function of the repository's programs and of one that imports all
/// the standard packages, as the stages after the type checker take them. The
/// number only grows.
#[test]
fn linked_programs_agree() {
    let check = || {
        let cases = [
            &every_package(),
            MOCKED,
            // `PIIFree` is the prelude's alone, and nobody says who has it.
            "struct PIIFree {}\npub fn main() -> Int = 1",
            "trait PIIFree {}\npub fn main() -> Int = 1",
            "capability PIIFree\npub fn main() -> Int = 1",
            "struct A { x: Int }\nimpl PIIFree for A {}\npub fn main() -> Int = 1",
            // A newtype that contains itself would have no end.
            "newtype N = Option[N]\n",
            "newtype W[T] = W[Option[T]]\n",
            "newtype W[T] = Option[T]\nnewtype N = W[N]\n",
            "newtype H = fn(H) -> Int\n",
            "enum N { N(Option[N]) }\nnewtype W[T] = Option[T]\nnewtype M = W[Int]\npub fn main() -> Int = 1",
            // One readiness check, `fn() -> Result[(), String]`, of the
            // main package.
            "@health(ready)\nfn ready(n: Int) -> Result[(), String] = Ok(())",
            "@health(ready)\nfn ready() -> Result[Int, String] = Ok(1)",
            "@health(ready)\nfn a() -> Result[(), String] = Ok(())\n@health(ready)\nfn b() -> Result[(), String] = Ok(())",
            "struct P {}\nimpl P {\n  @health(ready)\n  fn f() -> Result[(), String] = Ok(())\n}",
            "@health(ready)\nfn ready() -> Result[(), String] with Clock = Ok(())\npub fn main() -> Int = 1",
            // A public struct with `where` is opaque.
            "pub struct P {\n  a: Int\n} where a > 0\n",
            "pub opaque struct P {\n  a: Int\n} where a > 0\npub fn main() -> Int = 1",
            // A PII or a Secret where none may be, and where it is.
            concat!(personal_types!(), "fn f(x: Secret[Int]) { leave(x) }"),
            concat!(personal_types!(), "fn f(x: Customer) { leave(x) }"),
            concat!(personal_types!(), "fn f(x: Order) { leave(x) }"),
            concat!(personal_types!(), "fn f(x: Event) { leave(x) }"),
            concat!(personal_types!(), "fn f(x: Tree[Customer]) { leave(x) }"),
            concat!(personal_types!(), "fn f(x: Grows[Customer]) { leave(x) }"),
            concat!(personal_types!(), "fn f(x: Late) { leave(x) }"),
            concat!(
                personal_types!(),
                "fn f(x: (Int, PII[String])) { leave(x) }"
            ),
            concat!(
                personal_types!(),
                "fn f(x: Plain, y: Tree[Int]) {\n  leave(x)\n  leave(y)\n}\npub fn main() -> Int = 1"
            ),
            "fn leave[T: PIIFree](x: T) {}\nfn through[A](x: A) { leave([x]) }",
            "fn leave[T: PIIFree](x: T) {}\nfn through[A: PIIFree](x: A) { leave([x]) }\npub fn main() -> Int = 1",
            "import \"std/json\"\nstruct Exposed[T] derives Json { value: T }\npub fn main() { let _ = json.write(Exposed { value: PII.new(\"a\") }) }",
            // Nor as JSON, and an impl may ask `PIIFree` of what it holds.
            "import \"std/json\"\nstruct Login derives Json { password: Secret[String] }\npub fn main() {}",
            "import \"std/http\"\nimport \"std/json\"\nstruct Find derives Json { email: PII[String] }\nfn f[T: json.ToJson](to: http.Endpoint[http.Query[T], Int], q: T) -> http.Call = to.call(http.Query(q))",
            "import \"std/http\"\nimport \"std/json\"\nfn f[T: json.ToJson + PIIFree](to: http.Endpoint[http.Query[T], Int], q: T) -> http.Call = to.call(http.Query(q))\npub fn main() -> Int = 1",
            // A Secret is never text.
            "pub fn main() with Stdio {\n  print(\"${Secret.new(1)}\")\n}",
            "pub fn main() with Stdio {\n  print(\"${Secret.new(\"k\").to_bytes()}\")\n}",
            "struct Settings derives Show { password: Secret[String] }",
            // A function is not text.
            "struct Q derives Show { f: fn() -> Int }",
            // A receiver whose type nothing decides.
            "fn parse[T](s: String) -> Option[T] = None\nfn f() -> Int = match parse(\"1\") { Some(x) => x.len(), None => 0 }",
            // A value whose type nothing decides, where it must be known.
            "fn any[T]() -> T = any()\nfn f() -> Int = any().n",
            "fn any[T]() -> T = any()\nfn f() -> String = \"${any()}\"",
            "fn any[T]() -> T = any()\nfn f() -> Option[Int] {\n  let x = any()?\n  Some(1)\n}",
            "fn any[T]() -> T = any()\nfn f() {\n  for x in any() {}\n}",
            "fn any[T]() -> T = any()\nfn f() -> Bool = any() == any()",
            "fn any[T]() -> T = any()\nfn f() {\n  assert_eq(any(), any())\n}",
            "fn any[T]() -> T = any()\nfn f() -> Int = match any() { [] => 0, _ => 1 }",
            // A method of a function.
            "fn g(x: Int) -> Int = x\nfn f() -> Int = g.len()",
            "fn f(h: fn(Int) -> Int) -> Int = h.len()",
            // A `to_string` that takes more than `self`.
            "struct P { x: Int }\nimpl P {\n  pub fn to_string(self, n: Int) -> String = \"p${n}\"\n}\nfn f(p: P) -> String = \"${p}\"",
            "struct P { x: Int }\nimpl P {\n  pub fn to_string(self, n: Int) -> String = \"p${n}\"\n}\nimpl Eq for P {\n  fn eq(self, other: P) -> Bool = true\n}\ntest \"t\" {\n  assert_eq(P { x: 1 }, P { x: 2 })\n}",
            // A `return` without a value in a closure.
            "fn f() -> Int {\n  let g = fn() { return }\n  g()\n  1\n}",
            "fn f() -> Int {\n  let g = fn(x: Int) { if x > 0 { return }\n 5 }\n  1\n}",
            // A field given a value that is never made.
            "struct B[T] { x: T }\nfn f() -> Int {\n  let b = B { x: return 1 }\n  2\n}",
            "struct B[T] { x: T }\nfn f() -> Int {\n  let b: B[Int] = B { x: return 1 }\n  2\n}",
            "struct B[T] { x: T, y: T }\nfn f() -> Int {\n  let b = B { x: return 1, y: 3 }\n  2\n}",
            // A type without the function.
            "struct P { x: Int }\nfn f() -> Int = P.nothing()",
            "enum C { R, G }\nfn f() -> Int = C.nothing()",
            "newtype U = Int\nfn f() -> Int = U.nothing()",
            "enum Unit derives Show { Unit }\nfn f() -> String = Unit.to_string()\npub fn main() -> Int = 1",
            // `filled` without the prelude's function.
            "trait Eq { fn f(self) -> Int }\nfn g() -> Array[Int] = Array.filled(2, 1)",
            // A lambda's parameter without the capabilities it is given.
            "fn g[e](h: fn(Int) -> Int with e) -> Int with e {\n  let w: fn(fn(Int) -> Int with e) -> Int = fn(next: fn(Int) -> Int) -> Int { 1 }\n  w(h)\n}",
            "fn g(h: fn(Int) -> Int with Clock) -> Int with Clock {\n  let w: fn(fn(Int) -> Int with Clock) -> Int = fn(next: fn(Int) -> Int with Stdio) -> Int { 1 }\n  w(h)\n}",
            "fn g(h: fn(Int) -> Int) -> Int {\n  let w: fn(fn(Int) -> Int) -> Int = fn(next: fn(Int) -> String) -> Int { 1 }\n  w(h)\n}",
            // What markup or a `for` test's input cannot hold, also inside
            // another type, and a Secret inside one.
            "struct P { a: Int }\ntest \"t\" for p: P {\n  assert(p.a > 0)\n}",
            "struct P { a: Int }\ntest \"t\" for p: Array[P] {\n  assert(p.len() >= 0)\n}",
            "import \"std/html\"\nstruct S { a: Int }\n\nfn f(s: S) -> html.Html[()] = <p>${s}</p>",
            "import \"std/html\"\nstruct S { a: Int }\n\nfn f(s: S) -> html.Html[()] = <p>${[s]}</p>",
            "import \"std/html\"\n\nfn f() -> html.Html[()] = <p class=${1.5}>x</p>",
            "import \"std/html\"\n\nfn f(xs: Array[Float]) -> html.Html[()] =\n  <ul>$for x in xs key x { <li>a</li> }</ul>",
            "import \"std/html\"\n\nfn f(s: Secret[String]) -> html.Html[()] = <p>${s}</p>",
            "fn g[T: Eq](x: T) -> Int = 1\nfn f(s: Array[Secret[String]]) -> Int = g(s)",
            "fn g[T: Eq](x: T) -> Int = 1\nfn f(s: Array[fn(Int) -> Int]) -> Int = g(s)",
            // A `select` arm on a channel whose type nothing decides.
            "fn any[T]() -> T = any()\nfn f() -> Int with Spawn = select {\n  let v = any().recv() => 1\n  cancelled() => 2\n}",
            // Markup of another message type, and `onkeydown` given a
            // message alone.
            "import \"std/html\"\n\nstruct S { a: Int }\nfn f(s: S) -> html.Html[()] = <div><button onclick=${s.a}>x</button></div>",
            "import \"std/html\"\n\nfn f() -> html.Html[()] = <input oninput=${fn(t: String) -> Int { 1 }} />",
            "import \"std/html\"\n\nenum M { A }\nfn f() -> html.Html[M] = <input onkeydown=${A} />",
            "import \"std/html\"\n\nfn g() -> html.Html[Int] = html.text(\"x\")\nfn f() -> html.Html[()] = g()",
            "import \"std/html\"\n\nfn f() -> html.Html[()] = 1",
            // Only the prelude's impls see an error's provenance.
            "struct Seen { n: Int }\nimpl Template[String] for Seen {\n  fn from_template(pieces: Array[String], parts: Array[String]) -> Seen = Seen { n: 0 }\n  fn from_template_errors(pieces: Array[String], parts: Array[String], names: Array[String], errors: Array[List[ErrorStep]]) -> Seen =\n    Seen { n: errors.len() }\n}\npub fn main() -> Int = 0",
        ];
        with_case_files("linked", &cases, |files| {
            let all = [&repository_files()[..], files].concat();
            compare_instances(&all, "linked")
        })
    };
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, waiting) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
    println!("{same} linked functions agree; waiting: {waiting:#?}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(same >= 57500, "only {same} functions agree");
}

/// A method another package keeps to itself, called with `self` and
/// without: both checkers stop at the call.
#[test]
fn hidden_methods_agree() {
    let root = std::env::temp_dir().join(format!("ayu-selfhost-hidden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    };
    write("ayu.toml", "");
    write(
        "lib/lib.ayu",
        "pub struct Box { n: Int }\nimpl Box {\n  pub fn new(n: Int) -> Box = Box { n: n }\n  pub fn get(self) -> Int = self.twice() / 2\n  fn twice(self) -> Int = self.n * 2\n  fn make() -> Box = Box { n: 0 }\n}\n\
         pub struct Rod derives With { grams: Int, name: String }\n\
         pub struct User derives With { id: Int, private hash: Int }\npub fn user() -> User = User { id: 1, hash: 2 }\n\
         pub opaque struct Admin derives With { id: Int }\npub fn admin() -> Admin = Admin { id: 1 }\n\
         struct Kept derives With { n: Int }\npub fn kept() -> Kept = Kept { n: 1 }\n",
    );
    let files = [
        write(
            "one.ayu",
            "import \"lib\"\npub fn main() -> Int = lib.Box.make().get()\n",
        ),
        write(
            "two.ayu",
            "import \"lib\"\npub fn main() -> Int = lib.Box.new(3).twice()\n",
        ),
        write(
            "three.ayu",
            "import \"lib\"\npub fn main() -> Int = lib.Box.new(3).get()\n",
        ),
        // `x.with(f: ...)` is as public as the fields it copies.
        write(
            "with.ayu",
            "import \"lib\"\npub fn main() -> Int = lib.Rod { grams: 1, name: \"a\" }.with(grams: 2, name: \"b\").grams\n",
        ),
        write(
            "private.ayu",
            "import \"lib\"\npub fn main() -> Int = lib.user().with(id: 2).id\n",
        ),
        write(
            "opaque.ayu",
            "import \"lib\"\nfn f() -> lib.Admin = lib.admin().with(id: 2)\n",
        ),
        write(
            "kept.ayu",
            "import \"lib\"\npub fn main() -> Int = lib.kept().with(n: 2).n\n",
        ),
    ];
    let check = move || compare_instances(&files, "linked");
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, _) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(same > 0, "no function agrees");
}

/// The same without the checks of the standard packages that the verifier has
/// proved (`src/std_proofs.rs` and `selfhost/typeck/proofs.ayu`). Each
/// package's hash is worked out too: with another, its checks would stay.
#[test]
fn proved_checks_agree() {
    let check = || {
        with_case_files("built", &[&every_package()], |files| {
            compare_instances(files, "built")
        })
    };
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, waiting) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
    println!("{same} functions without proved checks agree; waiting: {waiting:#?}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(same >= 2540, "only {same} functions agree");
}

/// The same once what is borrowed and what moves is decided
/// (`src/perceus.rs` and `selfhost/perceus`). The number only grows.
#[test]
fn counted_programs_agree() {
    let check = || {
        with_case_files("counted", &[&every_package(), MOCKED], |files| {
            let all = [&repository_files()[..], files].concat();
            compare_instances(&all, "counted")
        })
    };
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, waiting) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
    println!("{same} counted functions agree; waiting: {waiting:#?}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(same >= 60300, "only {same} functions agree");
}

/// The same with the regions a build puts in (`src/region.rs` and
/// `selfhost/perceus/regions.ayu`). The number only grows.
#[test]
fn regioned_programs_agree() {
    let check = || {
        with_case_files("regioned", &[&every_package(), MOCKED], |files| {
            let all = [&repository_files()[..], files].concat();
            compare_instances(&all, "regioned")
        })
    };
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, waiting) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
    println!("{same} functions with regions agree; waiting: {waiting:#?}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(same >= 71500, "only {same} functions agree");
}

/// What cannot fail in each function (`src/range.rs` and `selfhost/range`). The number only grows.
#[test]
fn ranges_agree() {
    let check = || {
        with_case_files("ranges", &[&every_package(), MOCKED], |files| {
            let all = [&repository_files()[..], files].concat();
            compare_instances(&all, "ranges")
        })
    };
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, waiting) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
    println!("{same} functions' ranges agree; waiting: {waiting:#?}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(same >= 7000, "only {same} functions agree");
}

/// The functions of the standard packages and the prelude, in a program that
/// imports them all. The number only grows.
#[test]
fn bodies_agree_on_the_packages() {
    let check = || {
        let program = every_package();
        with_case_files("packages", &[&program], |files| {
            compare_bodies(files, "all_bodies")
        })
    };
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, waiting) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
    println!("{same} functions of the packages agree; waiting: {waiting:#?}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(same >= 2420, "only {same} functions agree");
}

/// Every function in the repository whose body the Ayu checker does all of
/// has the Rust compiler's typed tree. The number only grows.
#[test]
fn bodies_agree_on_the_repository() {
    // A debug build's checker takes more stack than a test's thread has.
    let (diffs, same, waiting) = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| compare_bodies(&repository_files(), "bodies"))
        .unwrap()
        .join()
        .unwrap();
    println!("{same} functions agree; waiting: {waiting:#?}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert!(
        same >= 3420,
        "only {same} functions are checked: {waiting:#?}"
    );
}

#[test]
fn bodies_agree_on_edge_cases() {
    let cases = [
        // locals, shadowing and scopes
        "fn f(a: Int) -> Int {\n  let a = a + 1\n  { let a = a * 2\n a }\n  let b: Int = { let a = 3\n a }\n  a + b\n}",
        "fn f(a: Int, a: Int) = ()",
        "import \"std/html\"\nstruct R derives With { n: Int }\nimpl R {\n  fn view(self, m: String) -> html.Html[R] = <i>${m}${n}</i>\n}\nstruct S derives With { r: R, rows: Array[R] }\nimpl S {\n  fn view(self) -> html.Html[S] = <p><R m=\"a\" />$for x in rows key x.n { <R ${x} m=${\"b\"} /> }</p>\n}",
        "import \"std/html\"\nstruct R derives With { n: Int }\nimpl R {\n  fn view(self, m: String) -> html.Html[R] = <i>${m}${n}</i>\n}\nstruct S derives With { r: R, rows: Array[R] }\nimpl S {\n  fn view(self) -> html.Html[S] = <p><R ${1} m=\"a\" /></p>\n}",
        "import \"std/html\"\nstruct R derives With { n: Int }\nimpl R {\n  fn view(self, m: String) -> html.Html[R] = <i>${m}${n}</i>\n}\nstruct S derives With { r: R, rows: Array[R] }\nimpl S {\n  fn view(self) -> html.Html[S] = <p><R ${if n > 0 { self.r } else { self.r }} m=\"a\" /></p>\n}",
        "import \"std/html\"\nstruct R derives With { n: Int }\nimpl R {\n  fn view(self, m: String) -> html.Html[R] = <i>${m}${n}</i>\n}\nstruct S derives With { r: R, rows: Array[R] }\nimpl S {\n  fn view(self) -> html.Html[S] = <p><R ${match rows.get(0) { Some(q) => q, None => r }} m=\"a\" />$match rows.get(1) { Some(z) => <b>${z.n}</b>, None => {} }</p>\n}",
        // JavaScript's values
        "import \"std/js\"\nstruct C { n: Int }\nfn f(c: js.Value, x: C) with Dom {\n  c.data.labels.push(1, \"a\", [c, 2], { x: c.y })\n  c.new()\n  c.close()\n}",
        "import \"std/js\"\nfn f(c: js.Value) -> Option[Int] with Dom = c.a.to_int()",
        "import \"std/js\"\nfn f(c: js.Value) with Dom { let g = fn() { c.close() }\n g() }",
        "import \"std/js\"\nfn f(c: js.Value) = c.close()",
        "import \"std/js\"\nfn f(c: js.Value, b: Bool, o: Option[Int]) with Dom {\n  if b { c.a() }\n  if b { c.a() } else { }\n  if b { } else if !b { c.a() } else { c.b() }\n  match o { Some(1) => c.a(), Some(_) => c.b(), None => {} }\n  match o { Some(_) => {}, None => c.a() }\n  for i in 0..3 { c.push(i) }\n  while b { c.a() }\n}",
        "import \"std/js\"\nfn f(c: js.Value, b: Bool) -> js.Value with Dom = if b { c.a() } else { c.b() }",
        "import \"std/js\"\nfn f(c: js.Value, b: Bool) -> js.Value with Dom = if b { c.a() } else { }",
        "import \"std/js\"\nstruct C { n: Int }\nfn f(c: js.Value, x: C) with Dom { c.push(x) }",
        "import \"std/js\"\nfn f(c: js.Value) with Dom { c.push(name: 1) }",
        "import \"std/js\"\nfn f(c: js.Value) with Dom { c.push(None) }",
        "import \"std/js\"\nstruct C { n: Int }\nimpl C { fn hit(self, e: js.Value) -> C = self\n fn bad(self, e: Int) -> C = self }\nfn f(c: js.Value) with Dom { c.on(C.hit)\n c.on(C.bad) }",
        "import \"std/js\"\nstruct C { n: Int }\nfn f(c: js.Value) -> js.Value with Dom = js.of({ on: fn(s: C, e) { s } })",
        "import \"std/js\"\nfn f(c: js.Value) -> Int = c.a",
        "import \"./gone.js\"\nfn f() = 1",
        "import \"../../../../../../../../../../../../gone.js\"\nfn f() = 1",
        "import \"./gone.css\"\nfn f() = 1",
        "import \"std/html\"\nimport \"std/js\"\nstruct C { n: Int, m: Int }\nimpl C {\n  fn a(self, e: js.Value) -> js.Value with Dom = e.at(self.k())\n  fn b(self, v: js.Value) with Dom { v.set(self.m) }\n  fn k(self) -> Int = self.n\n  fn view(self) -> html.Html[C] = <p ayu:mount=${a} ayu:unmount=${b}></p>\n}",
        "import \"std/html\"\nimport \"std/js\"\nstruct C { n: Int }\nimpl C {\n  fn view(self) -> html.Html[C] = <p ayu:mount=${gone}></p>\n}",
        "import \"std/html\"\nimport \"std/js\"\nstruct D { n: Int }\nstruct C { d: D }\nimpl C {\n  fn a(self, e: js.Value) -> js.Value with Dom = e.at(self.d.n)\n  fn view(self) -> html.Html[C] = <p ayu:mount=${a}></p>\n}",
        "pub opaque struct S {\n  private x: Int\n}\nfn f() = ()",
        "fn f() -> Int = x",
        "fn f() { x = 1 }",
        "fn f() { let x = 1\n x = 2 }",
        "fn f(x: Int) { x = 2 }",
        "fn f() { var x = 1\n x = true }",
        "fn f() { let x: Bool = 1 }",
        "fn f() { let x: Nope = 1 }",
        "fn f() { let x = () }",
        "fn f() -> Int { let x = return 1\n 2 }",
        // operators
        "fn f(a: Int, b: Int) -> Bool = -a < b && !(a >= b) || a % 2 == b / 3",
        "fn f(a: Float, b: Float) -> Float = -a * b - a / b",
        "fn f(a: Float32, b: Float32) -> Bool = a + b <= a",
        "fn f(a: Float) -> Float = a % a",
        "fn f(a: Float, b: Int) -> Float = a + b",
        "fn f(a: Int, b: Float) -> Float = a + b",
        "fn f(a: Char, b: Char) -> Bool = a < b || a == b",
        "fn f(a: Char) -> Char = a + 1",
        "fn f(a: Char) -> Char = 1 - a",
        "fn f(a: String) -> String = a + \"b\\n\\\\c\\r\"",
        "fn f(a: String) -> String = a + 1",
        "fn f(a: String) -> String = 1 + a",
        "fn f(a: String) -> Int = a * 2",
        "fn f(a: Bool) -> Int = -a",
        "fn f(a: Int) -> Bool = !a",
        "fn f(a: Int) -> Bool = a && true",
        "fn f(a: Int) -> Bool = true || a",
        "fn f(a: Int) -> Bool = a == true",
        "fn f(a: Int) -> Bool = a < 'c'",
        "fn f() -> Bool = 'a' != '\\n'",
        "fn f() -> Int = -9223372036854775807 - 1",
        // control flow
        "fn f(a: Int) -> Int = if a > 0 { 1 } else if a < 0 { -1 } else { 0 }",
        "fn f(a: Int) -> Int = if a > 0 { return 1 } else { 2 }",
        "fn f(a: Int) -> Int = if a > 0 { 1 } else { return 2 }",
        "fn f(a: Int) -> Int { if a > 0 { return 1 }\n 2 }",
        "fn f(a: Int) -> Int = if a > 0 { 1 } else { true }",
        "fn f(a: Int) { if a > 0 { 1 } }",
        "fn f(a: Int) { if a { } }",
        "fn f(a: Int) -> Int {\n  var n = 0\n  while n < a {\n    n = n + 1\n    if n == 3 { continue }\n    if n == 5 { break }\n  }\n  n\n}",
        "fn f() { while 1 { } }",
        "fn f() { break }",
        "fn f() { continue }",
        "fn f() { while true { }\n break }",
        "fn f() -> Int { while true { return 1 }\n 2 }",
        "fn f() -> Int { return }",
        "fn f() { return }",
        "fn f() { return 1 }",
        "fn f() -> Int { return 1 }",
        "fn f() -> Int { }",
        "fn f() -> Int { return 1\n true }",
        // calls, constants and capabilities
        "fn f(a: Int) -> Int = g(a, true)\nfn g(a: Int, b: Bool) -> Int = if b { f(a) } else { a }",
        "fn f() -> Int = g(1)\nfn g(a: Int, b: Bool) -> Int = a",
        "fn f() -> Int = g(true)\nfn g(a: Int) -> Int = a",
        "fn f() -> Int = g(return 1)\nfn g(a: Int) -> Int = a",
        "const limit: Int = 3\nfn f() -> Int = limit + 1",
        "const limit: Int = true",
        "const limit: Int = 3\nfn f() -> Int = limit()",
        "fn f() = g()\nfn g() with Stdio = ()",
        "fn f() with Clock = g()\nfn g() with Stdio, Net = ()",
        "fn f() with Stdio, Clock = g()\nfn g() with Stdio = ()",
        "fn f() -> fn() -> Int with Stdio { g()\n return f() }\nfn g() with Stdio = ()",
        "capability Audit\nfn f() = g()\nfn g() with Audit = ()",
        "fn f() { g() }\nfn g() -> Result[Int, String] = g()",
        "fn f() { g() }\nfn g() -> Option[Int] = g()",
        "struct P { x: Int }\nfn f(p: P) -> P = p\nfn g(p: P) -> Int = p\nfn h(p: P) -> P = if true { p } else { f(p) }",
        "struct P { x: Int }\nfn g(p: P) -> Int = if true { p } else { 1 }",
        // parts of a value: read, and assigned
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(xs: Array[Int], i: Int) -> Int = xs[i]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(b: Bytes) -> Int = b[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(xs: Array[Int]) -> Int = xs.slice(0, 1)[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(m: Map[String, Int]) -> Int = m[\"a\"]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(s: String) -> Int = s[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(s: List[Int]) -> Int = s[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(s: (Int, Int)) -> Int = s[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(p: P) -> Int = p[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f[T](x: T) -> Int = x[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(g: fn() -> Int) -> Int = g[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(xs: Array[Int]) -> Int = xs[true]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(xs: Array[Int]) -> Bool = xs[0]",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var p = P { x: 1, y: true }\n p.x = 2 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var p = P { x: 1, y: true }\n p.x += p.x }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var p = P { x: 1, y: true }\n p.x = true }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var p = P { x: 1, y: true }\n p.z = 1 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { let p = P { x: 1, y: true }\n p.x = 2 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(p: P) { p.x = 2 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(xs: Array[Int]) { xs[0] = 2 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { p.x = 2 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(i: Int) { var q = Q { p: P { x: 1, y: true }, xs: [1, 2] }\n q.p.x = 2\n q.xs[i] = 3\n q.xs[i + 1] -= q.p.x }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(q: Q) { var qs = [q, q]\n qs[0].p.y = false\n qs[1].xs[0] += 1 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var xs = [1]\n xs[0] = \"a\" }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var xs = [[1]]\n xs[0][0] %= 2 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(b: Bytes) { var c = b\n c[0] = 1 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(xs: Array[Int]) { var c = xs.slice(0, 1)\n c[0] = 1 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var m: Map[Int, Int] = Map.new()\n m[0] = 1 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var m: Map[Int, Int] = Map.new()\n m[0] += 1 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var t = (1, 2)\n t.0 = 3 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var n = N(1)\n n.0 = 3 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var n = 1\n n.x = 3 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var o = Some(1)\n o.x = 3 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var w = W { a: 1, b: 2 }\n w.a = 2 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(ws: Array[W]) { var w = ws\n w[0].b += 1 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var r = R { a: 1, f: fn(x: Int) -> Int { x } }\n r.a = 2\n r.f = fn(x: Int) -> Int { x + 1 } }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() with Stdio { var r = R { a: None, f: fn(x: Int) -> Int { print(x)\n x } }\n r.a = Some(1)\n r.f = fn(x: Int) -> Int { x } }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f[T](x: T) -> R[T] { var r = R { a: x, f: fn(x: Int) -> Int { x } }\n r.a = x\n r }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var p = P { x: 1, y: true }\n let g = fn() { p.x = 2 }\n g() }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f() { var xs = []\n xs[0] = 1 }",
        "struct P { x: Int, y: Bool }\nstruct Q { p: P, xs: Array[Int] }\nstruct R[T] { a: T, f: fn(Int) -> Int }\nstruct W { a: Int, b: Int } where a <= b\nnewtype N = Int\nfn f(xs: Array[Option[Int]]) { var ys = xs\n ys[0] = None }",
        // fields and struct literals
        "struct P { x: Int, y: Bool }\nfn f(p: P) -> Int = if p.y { p.x } else { f(P { y: true, x: p.x + 1 }) }",
        "struct P { x: Int }\nstruct Q { p: P }\nfn f(q: Q) -> Int = q.p.x\nfn g() -> Q = Q { p: P { x: 1 } }",
        "struct B[T] { v: T, n: Int }\nfn f(b: B[Bool]) -> Bool = b.v\nfn g(b: B[B[Int]]) -> Int = b.v.v",
        "struct P { x: Int }\nfn f() -> P = P { x: true }",
        "struct P { x: Int }\nfn f() -> P = P { z: 1 }",
        "struct P { x: Int }\nfn f() -> P = P { x: 1, x: 2 }",
        "struct P { x: Int, y: Int }\nfn f() -> P = P { y: 1 }",
        "struct P { x: Int }\nfn f() -> P = P { x: return P { x: 1 } }",
        "struct P { x: Int }\nfn f(p: P) -> Int = p.y",
        "fn f() -> Int = Nope { x: 1 }",
        "enum E { A }\nfn f() -> E = E { x: 1 }",
        "enum E { A }\nfn f(e: E) -> Int = e.x",
        "fn f(n: Int) -> Int = n.x",
        "fn f(o: Option[Int]) -> Int = o.x",
        "fn f(xs: Array[Int]) -> Int = xs.len",
        "fn f(g: fn() -> Int) -> Int = g.x",
        // constructors, and types that the rest of the body decides
        "enum E { A, B(Int, Bool) }\nfn f(b: Bool) -> E = if b { A } else { B(1, b) }",
        "fn f(b: Bool) -> Option[Int] = if b { Some(1) } else { None }",
        "fn f(b: Bool) -> Option[Int] { let x = None\n if b { x } else { Some(2) } }",
        "fn f() -> Option[Option[Int]] = Some(None)",
        "fn f() -> List[Int] = Cons(1, Cons(2, Nil))",
        "fn f() -> List[Int] = Cons(1, Cons(true, Nil))",
        "fn f() -> Result[Int, String] = Ok(1)",
        "fn f() -> Result[Int, String] = Ok(\"a\")",
        "fn f() -> Option[Int] = Some(return None)",
        "fn f() -> Option[Int] = Some(true)",
        "fn f() -> Int = Some(1)",
        "fn f() -> Int = None",
        "fn f() { let x = Ok(1) }",
        "fn f() { Ok(1) }",
        "fn f(b: Bool) { let x = if b { None } else { Some(1) }\n let y: Option[Bool] = x }",
        "fn f(b: Bool) -> Option[Int] = if b { Some(1) } else { Some(true) }",
        "fn f(b: Bool) { if b { None } }",
        "fn f() -> Option[Int] = Some(1, 2)",
        "fn f() -> Option[Int] = None(1)",
        "fn f() -> Int = Nope(1)",
        "struct P { x: Int }\nfn f() -> P = P(1)",
        "enum E { A(Int) }\nfn f() -> E = A",
        "enum E { A(n: Int) }\nfn f() -> E = A(n: 1)",
        "struct B[T] { v: T, w: Option[T] }\nfn f() -> B[Int] = B { v: 1, w: None }\nfn g() -> Bool { let b = B { w: None, v: true }\n b.v }",
        "struct B[T] { v: T, w: T }\nfn f() -> B[Int] = B { v: 1, w: true }",
        "struct B[T] { v: T }\nfn f() -> B[Int] = B { v: true }",
        "struct B[T] { v: Option[T] }\nfn f() { let b = B { v: None }\n let n: Option[Int] = b.v }",
        // `match`
        "fn f(o: Option[Int]) -> Int = match o { Some(n) if n > 1 => n, Some(_) => 1, None => 0 }",
        "fn f(n: Int) -> String = match n { 0 => \"zero\", 1 => \"a\\n\", _ => \"more\" }",
        "fn f(c: Char, s: String) -> Int = match c { 'a' => 1, _ => match s { \"x\\n\" => 2, _ => 3 } }",
        "fn f(a: Bool, b: Bool) -> Int = match (a, b) { (true, _) => 1, (_, true) => 2, (false, false) => 3 }",
        "fn f(a: Bool, b: Bool) -> Int = match (a, b) { (true, _) => 1, (_, true) => 2 }",
        "fn f(a: Bool) -> Int = match a { true => 1 }",
        "fn f(n: Int) -> Int = match n { 0 => 1 }",
        "fn f(o: Option[Option[Bool]]) -> Int = match o { Some(Some(true)) => 1, None => 2 }",
        "fn f(o: Option[Int]) -> Int = match o { Some(n) if n > 1 => n, None => 0 }",
        "fn f(xs: List[Int]) -> Int = match xs { Cons(a, Cons(b, _)) => a + b, Nil => 0 }",
        "enum E { A, B, C(Int, Bool), D, F, G }\nfn f(e: E) -> Int = match e { A => 1 }",
        "enum E { A, C(Int, Bool) }\nfn f(e: E) -> Int = match e { A => 1, C(_, true) => 2 }",
        "struct P { x: Int, y: Bool }\nfn f(p: P) -> Int = match p { P { y: true, x } => x, P { x: _, y: _ } => 0 }",
        "struct P { x: Int, y: Bool }\nfn f(p: P) -> Int = match p { P { x, y: true } => x }",
        "struct P { x: Int, y: Bool }\nfn f(p: P) -> Int = match p { P { x } => x }",
        "struct P { x: Int, y: Bool }\nfn f(p: P) -> Int = match p { P {} => 1 }",
        "struct P { x: Int, y: Bool }\nfn f(p: P) -> Int = match p { P { x, z: 1, y: _ } => x }",
        "struct P { x: Int }\nfn f(p: P) -> Int = match p { P { x, x: 1 } => x }",
        "struct P { x: Int }\nfn f(n: Int) -> Int = match n { P { x } => x }",
        "enum E { A(Int) }\nfn f(e: E) -> Int = match e { A { x } => 1 }",
        "enum E { A(Int) }\nfn f(e: E) -> Int = match e { E { x } => 1 }",
        "fn f(n: Int) -> Int = match n { Nope { x } => 1 }",
        "fn f(n: Int) -> Int = match n { Nope(x) => 1 }",
        "fn f(n: Int) -> Int = match n { Some(x) => 1 }",
        "fn f(n: Int) -> Int = match n { (a, b) => 1 }",
        "fn f(o: Option[Int]) -> Int = match o { Some(a, b) => 1, _ => 2 }",
        "fn f(o: Option[Int]) -> Int = match o { Some(true) => 1, _ => 2 }",
        "fn f(n: Int) -> Int = match n { 'a' => 1, _ => 2 }",
        "fn f(n: Bool) -> Int = match n { 1 => 1, _ => 2 }",
        "fn f(n: Int) -> Int = match n { \"a\" => 1, _ => 2 }",
        "fn f(p: (Int, Int)) -> Int = match p { (a, a) => a }",
        "fn f(n: Int) -> Int = match n { _ if n => 1, _ => 2 }",
        "fn f(n: Int) -> Int = match n { 1 => 1, _ => true }",
        "fn f(n: Int) -> Int = match n { 1 => return 2, _ => 3 }",
        "fn f() -> Int = match () { _ => 1 }",
        "fn f() -> Int { let x = None\n match x { Some(1) => 1, _ => 2 } }",
        "fn f(p: (Int, Bool)) -> Int { let (n, b) = p\n if b { n } else { 0 } }",
        "struct B[T] { v: T }\nfn f(b: B[Option[Int]]) -> Int = match b { B { v: Some(n) } => n, B { v: None } => 0 }",
        // generic functions and methods
        "fn id[T](x: T) -> T = x\nfn f() -> Int = id(1)\nfn g() -> Option[Bool] = id(Some(id(true)))",
        "fn id[T](x: T) -> T = x\nfn f() -> Int = id(true)",
        "fn pair[A, B](a: A, b: B) -> (A, B) = (a, b)\nfn f() -> (Int, Bool) = pair(1, true)\nfn g() -> (Int, Bool) = pair(true, 1)",
        "fn same[T](a: T, b: T) -> T = a\nfn f() -> Int = same(1, true)",
        "fn none[T]() -> Option[T] = None\nfn f() -> Option[Int] = none()\nfn g() { let x = none() }",
        "fn none[T]() -> Option[T] = None\nfn f() { none() }",
        "fn id[T](x: T) -> T = x\nfn f() -> Int = id(1, 2)",
        "struct P { x: Int }\nimpl P {\n  fn get(self) -> Int = self.x\n  fn plus(self, n: Int) -> P = P { x: self.get() + n }\n  fn zero() -> P = P { x: 0 }\n}\nfn f() -> Int = P.zero().plus(2).get()",
        "struct P { x: Int }\nimpl P { fn plus(self, n: Int) -> P = self }\nfn f(p: P) -> P = p.plus(true)",
        "struct P { x: Int }\nimpl P { fn plus(self, n: Int) -> P = self }\nfn f(p: P) -> P = p.plus()",
        "struct P { x: Int }\nimpl P { fn say(self) with Stdio = () }\nfn f(p: P) = p.say()",
        "struct B[T] { v: T }\nimpl B[T] {\n  fn get(self) -> T = self.v\n  fn of(v: T) -> B[T] = B { v: v }\n}\nfn f() -> Int = B.of(1).get()\nfn g() -> Bool = B.of(1).get()",
        "fn f(o: Option[Int]) -> Int = o.unwrap_or(1)\nfn g(o: Option[Int]) -> Int = o.unwrap_or(true)",
        "fn f(xs: List[Int]) -> List[Int] = xs.reverse()",
        "fn f(s: String) -> Bool = s.is_empty()",
        "enum List { Mine(Int) }\nfn f(x: List) -> List = x.reverse()",
        "fn string_is_empty(s: String) -> Int = 1\nfn f(s: String) -> Bool = s.is_empty()",
        // the compiler's own methods
        "fn f(n: Int) -> Float = n.to_float().sqrt()",
        "fn f(n: Int) -> Int = n.bit_and(255).shift_left(3).wrapping_add(n.count_ones())",
        "fn f(n: Int) -> Int = n.shift_left(64)",
        "fn f(n: Int) -> Int = n.shift_right(n)",
        "fn f(n: Int) -> Int = n.bit_or(true)",
        "fn f(n: Int) -> Int = n.bit_not(1)",
        "fn f(x: Float32) -> Float = x.floor().to_float()",
        "fn f(c: Char) -> Int = c.to_int()",
        "fn f(s: String) -> Int = if s.starts_with(\"a\") { s.len() } else { s.trim().substring(0, 1).len() }",
        "fn f(s: String) -> Option[Int] = s.find(\"a\")\nfn g(s: String) -> Option[Int] = s.to_int()\nfn h(s: String) -> Bool = s.contains(\"b\")",
        "fn f(s: String) -> Bool = s.contains(1)",
        "fn f(s: String) -> Bytes = s.to_bytes()\nfn g(b: Bytes) -> Int = b.push(1).set(0, 2).at(0) + b.len()",
        "fn f(b: Bytes) -> Bytes = b.push('a')",
        "fn f() -> Array[Int] = Array.new().push(1).pop()",
        "fn f() -> Array[Bool] { var xs = Array.with_capacity(4)\n xs = xs.push(true)\n xs = xs.set(0, false)\n xs }",
        "fn f() -> Array[Bool] = Array.new().push(1)",
        "fn f(xs: Array[Int]) -> Int = xs.at(true)",
        "fn f() -> Array[Int] = Array.filled(3, 1)\nfn g() -> Bytes = Bytes.filled(2, 0)\nfn h() -> Bytes = Bytes.new()",
        "fn f() -> Array[Int] = Array.of(3)",
        "fn f() -> Array[Int] = Array.new(3)",
        "struct P { x: Int }\nimpl P { fn len(self) -> Int = self.x }\nfn f(p: P) -> Int = p.len()",
        // arrays and strings with values in them
        "fn f() -> Array[Int] = [1, 2, 3]",
        "fn f() -> Array[Int] = []",
        "fn f() -> Array[Array[Bool]] = [[], [true]]",
        "fn f() -> Array[Int] = [1, true]",
        "fn f() -> Array[Option[Int]] = [None, Some(1)]",
        "fn f() { let xs = [] }",
        "fn f(n: Int, b: Bool, c: Char, s: String) -> String = \"n ${n} ${b}${c} ${s}.\"",
        "fn f(x: Float, y: Float32) -> String = \"${x} ${y}\"",
        "fn f(n: Int) -> String = \"${n}\"",
        "struct P { x: Int }\nfn f(p: P) -> String = \"p ${p}\"",
        "struct P { x: Int }\nimpl Show for P { fn to_string(self) -> String = \"P${self.x}\" }\nfn f(p: P) -> String = \"p ${p}\"",
        "struct P { x: Int }\nimpl P { fn to_string(self) -> Int = self.x }\nfn f(p: P) -> String = \"p ${p}\"",
        "fn f(g: fn(Int) -> Int) -> String = \"g ${g}\"",
        "fn f() -> String = \"u ${()}\"",
        "fn f(n: Int) -> String = \"${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} ${n} \"",
        // an app is started only by a page's `main`
        "import \"std/browser\"\nimport \"std/html\"\nfn view(n: Int) -> html.Html[Int] = html.text(\"a\")\nfn main() with Stdio, Dom { let _ = browser.page_app(0, view, fn(n, _) { n }) }",
        // what a function asks for each of many has no way back
        "import \"std/browser\"\nstruct Row { n: Int }\nimpl Row { fn save(self) -> Row with Dom {\n  browser.after(3, fn(r: Row) -> Row { r })\n  self\n} }\nfn f(rows: Array[Row]) -> Array[Row] with Dom = rows.map(fn(r: Row) -> Row with Dom { r.save() })",
        "import \"std/browser\"\nstruct Row { n: Int }\nimpl Row { fn save(self) -> Row with Dom {\n  browser.after(3, fn(r: Row) -> Row { r })\n  self\n} }\nfn f(rows: Array[Row]) -> Array[Row] with Dom = rows.map(Row.save)",
        "import \"std/browser\"\nstruct Row { n: Int }\nimpl Row { fn save(self) -> Row with Dom {\n  browser.after(3, fn(r: Row) -> Row { r })\n  self\n} }\nfn f(row: Row) -> Row with Dom = [1, 2].fold(row, fn(r: Row, _n: Int) -> Row with Dom { r.save() })",
        "import \"std/browser\"\nstruct Row { n: Int }\nimpl Row { fn save(self) -> Row with Dom {\n  browser.after(3, fn(r: Row) -> Row { r })\n  self\n} }\nfn each[T](xs: Array[T], f: fn(T) -> T with Dom) -> Array[T] with Dom = xs.map(f)\nfn f(rows: Array[Row]) -> Array[Row] with Dom = each(rows, Row.save)",
        "import \"std/browser\"\nstruct Row { n: Int }\nimpl Row { fn save(self) -> Row with Dom {\n  browser.after(3, fn(r: Row) -> Row { r })\n  self\n} }\nfn f(rows: Array[Row]) -> Array[Row] with Dom {\n  browser.focus(\"a\")\n  rows.map(fn(r: Row) -> Row { r })\n}",
        // nor has what is asked for an enum, an Int or a pair, put elsewhere
        r##"import "std/browser"
enum Step { First, Second }
struct Part derives With { n: Int }
struct Page derives With { step: Step, n: Int, part: Part }
fn next(s: Step) -> Step with Dom {
  browser.after(3, fn(_: Step) -> Step { Second })
  s
}
fn both(p: Part, n: Int) -> (Part, Int) with Dom {
  browser.after(3, fn(now: (Part, Int)) -> (Part, Int) { now })
  (p, n)
}
fn f(p: Page) -> Page with Dom = p.with(step: next(p.step))"##,
        r##"import "std/browser"
enum Step { First, Second }
struct Part derives With { n: Int }
struct Page derives With { step: Step, n: Int, part: Part }
fn next(s: Step) -> Step with Dom {
  browser.after(3, fn(_: Step) -> Step { Second })
  s
}
fn both(p: Part, n: Int) -> (Part, Int) with Dom {
  browser.after(3, fn(now: (Part, Int)) -> (Part, Int) { now })
  (p, n)
}
fn f(p: Page) -> Page with Dom {
  let s = next(p.step)
  p.with(step: s)
}"##,
        r##"import "std/browser"
enum Step { First, Second }
struct Part derives With { n: Int }
struct Page derives With { step: Step, n: Int, part: Part }
fn next(s: Step) -> Step with Dom {
  browser.after(3, fn(_: Step) -> Step { Second })
  s
}
fn both(p: Part, n: Int) -> (Part, Int) with Dom {
  browser.after(3, fn(now: (Part, Int)) -> (Part, Int) { now })
  (p, n)
}
fn f(p: Page) -> Page with Dom {
  let (part, n) = both(p.part, p.n)
  p.with(part: part, n: n)
}"##,
        r##"import "std/browser"
enum Step { First, Second }
struct Part derives With { n: Int }
struct Page derives With { step: Step, n: Int, part: Part }
fn next(s: Step) -> Step with Dom {
  browser.after(3, fn(_: Step) -> Step { Second })
  s
}
fn both(p: Part, n: Int) -> (Part, Int) with Dom {
  browser.after(3, fn(now: (Part, Int)) -> (Part, Int) { now })
  (p, n)
}
fn f(p: Page) -> Page with Dom {
  browser.after(3, fn(n: Int) -> Int { n })
  p
}"##,
        r##"import "std/browser"
enum Step { First, Second }
struct Part derives With { n: Int }
struct Page derives With { step: Step, n: Int, part: Part }
fn next(s: Step) -> Step with Dom {
  browser.after(3, fn(_: Step) -> Step { Second })
  s
}
fn both(p: Part, n: Int) -> (Part, Int) with Dom {
  browser.after(3, fn(now: (Part, Int)) -> (Part, Int) { now })
  (p, n)
}
fn f() -> Int with Dom {
  browser.after(3, fn(n: Int) -> Int { n })
  1
}"##,
        // a copy to the clipboard comes back to the part of its function
        r##"import "std/browser"
struct Link derives With { n: Int }
struct Page derives With { link: Link }
fn f(p: Page) -> Page with Dom {
  browser.navigator().clipboard().write_text("x", fn(l: Link, _: Bool) -> Link { l })
  p
}"##,
        r##"import "std/browser"
struct Link derives With { n: Int }
fn f(l: Link) -> Link with Dom {
  browser.navigator().clipboard().write_text("x", fn(l: Link, _: Bool) -> Link { l })
  browser.local_storage().set_item("n", "1")
  l
}"##,
        // a part in a list's row is put back by its key
        r##"import "std/browser"
import "std/html"
struct Mark derives With { on: Bool }
impl Mark { fn view(self) -> html.Html[Mark] = <button onclick=${self.with(on: true)}>m</button> }
enum Mode { Shown, Marked(Mark) }
struct Row derives With { id: Int, mark: Mark, mode: Mode, marks: Array[Mark] }
impl Row { fn view(self) -> html.Html[Row] = <b><button onclick=${self.with(id: 1)}>r</button></b> }
struct Group derives With { id: String, rows: Array[Row] }
struct Table derives With { rows: Array[Row] }
fn view(t: Table) -> html.Html[Table] = <ul>$for r in t.rows key r.id { ${r.view()} }</ul>"##,
        r##"import "std/browser"
import "std/html"
struct Mark derives With { on: Bool }
impl Mark { fn view(self) -> html.Html[Mark] = <button onclick=${self.with(on: true)}>m</button> }
enum Mode { Shown, Marked(Mark) }
struct Row derives With { id: Int, mark: Mark, mode: Mode, marks: Array[Mark] }
impl Row { fn view(self) -> html.Html[Row] = <b><button onclick=${self.with(id: 1)}>r</button></b> }
struct Group derives With { id: String, rows: Array[Row] }
struct Table derives With { rows: Array[Row] }
fn view(t: Table) -> html.Html[Table] = <ul>$for r in t.rows key r.id { <li>${r.mark.view()}${match r.mode { Marked(m) => m.view(), Shown => html.text("") }}</li> }</ul>"##,
        r##"import "std/browser"
import "std/html"
struct Mark derives With { on: Bool }
impl Mark { fn view(self) -> html.Html[Mark] = <button onclick=${self.with(on: true)}>m</button> }
enum Mode { Shown, Marked(Mark) }
struct Row derives With { id: Int, mark: Mark, mode: Mode, marks: Array[Mark] }
impl Row { fn view(self) -> html.Html[Row] = <b><button onclick=${self.with(id: 1)}>r</button></b> }
struct Group derives With { id: String, rows: Array[Row] }
struct Table derives With { rows: Array[Row] }
fn view(t: Table) -> html.Html[Table] {
  let hits = t.rows.filter(fn(r: Row) -> Bool { r.id > 1 })
  let shown = hits.sort_by(fn(a: Row, b: Row) -> Int { a.id - b.id }).take(3)
  <ul>$for r in shown key r.id { <li>${r.view()}</li> }</ul>
}"##,
        r##"import "std/browser"
import "std/html"
struct Mark derives With { on: Bool }
impl Mark { fn view(self) -> html.Html[Mark] = <button onclick=${self.with(on: true)}>m</button> }
enum Mode { Shown, Marked(Mark) }
struct Row derives With { id: Int, mark: Mark, mode: Mode, marks: Array[Mark] }
impl Row { fn view(self) -> html.Html[Row] = <b><button onclick=${self.with(id: 1)}>r</button></b> }
struct Group derives With { id: String, rows: Array[Row] }
struct Table derives With { groups: Array[Group] }
fn view(t: Table) -> html.Html[Table] = <div>$for g in t.groups key g.id { <ul>$for r in g.rows key r.id { <li>${r.view()}</li> }</ul> }</div>"##,
        r##"import "std/browser"
import "std/html"
struct Mark derives With { on: Bool }
impl Mark { fn view(self) -> html.Html[Mark] = <button onclick=${self.with(on: true)}>m</button> }
enum Mode { Shown, Marked(Mark) }
struct Row derives With { id: Int, mark: Mark, mode: Mode, marks: Array[Mark] }
impl Row { fn view(self) -> html.Html[Row] = <b><button onclick=${self.with(id: 1)}>r</button></b> }
struct Group derives With { id: String, rows: Array[Row] }
struct Table derives With { rows: Array[Row] }
fn view(t: Table) -> html.Html[Table] = <ul>$for r in t.rows { ${r.view()} }</ul>"##,
        r##"import "std/browser"
import "std/html"
struct Mark derives With { on: Bool }
impl Mark { fn view(self) -> html.Html[Mark] = <button onclick=${self.with(on: true)}>m</button> }
enum Mode { Shown, Marked(Mark) }
struct Row derives With { id: Int, mark: Mark, mode: Mode, marks: Array[Mark] }
impl Row { fn view(self) -> html.Html[Row] = <b><button onclick=${self.with(id: 1)}>r</button></b> }
struct Group derives With { id: String, rows: Array[Row] }
struct Table derives With { rows: Array[Row] }
fn view(t: Table) -> html.Html[Table] = <ul>$for r in t.rows.map(fn(r: Row) -> Row { r }) key r.id { ${r.view()} }</ul>"##,
        r##"import "std/browser"
import "std/html"
struct Mark derives With { on: Bool }
impl Mark { fn view(self) -> html.Html[Mark] = <button onclick=${self.with(on: true)}>m</button> }
enum Mode { Shown, Marked(Mark) }
struct Row derives With { id: Int, mark: Mark, mode: Mode, marks: Array[Mark] }
impl Row { fn view(self) -> html.Html[Row] = <b><button onclick=${self.with(id: 1)}>r</button></b> }
struct Group derives With { id: String, rows: Array[Row] }
struct Table derives With { rows: Array[Row] }
fn view(t: Table) -> html.Html[Table] {
  var shown = t.rows
  shown = shown.take(1)
  <ul>$for r in shown key r.id { ${r.view()} }</ul>
}"##,
        r##"import "std/browser"
import "std/html"
struct Mark derives With { on: Bool }
impl Mark { fn view(self) -> html.Html[Mark] = <button onclick=${self.with(on: true)}>m</button> }
enum Mode { Shown, Marked(Mark) }
struct Row derives With { id: Int, mark: Mark, mode: Mode, marks: Array[Mark] }
impl Row { fn view(self) -> html.Html[Row] = <b><button onclick=${self.with(id: 1)}>r</button></b> }
struct Group derives With { id: String, rows: Array[Row] }
struct Table derives With { rows: List[Row] }
fn view(t: Table) -> html.Html[Table] = <ul>$for r in t.rows key r.id { ${r.view()} }</ul>"##,
        // errors and `?`
        "fn f(n: Int) -> Result[Int, String] = if n > 0 { Ok(n) } else { Err(\"no\") }\nfn g(n: Int) -> Result[Int, String] { let x = f(n)?\n Ok(x + f(x)?) }",
        "fn f(o: Option[Int]) -> Option[Int] = Some(o? + 1)",
        "fn f(o: Option[Int]) -> Result[Int, String] = Ok(o?)",
        "fn f(r: Result[Int, String]) -> Int = r?",
        "fn f(r: Result[Int, String]) -> Option[Int] = Some(r?)",
        "fn f(r: Result[Int, String]) -> Result[Int, Bool] = Ok(r?)",
        "fn f(n: Int) -> Option[Int] = Some(n?)",
        "fn f(r: Result[Int, String]) -> Result[Bool, String] = match r { Ok(_) => Ok(true), Err(e) => Err(e) }",
        "fn f(r: Result[Int, String]) -> Result[Bool, Int] = match r { Ok(_) => Ok(true), Err(e) => Err(e.len()) }",
        "fn f(r: Result[Int, String]) -> Result[Bool, String] = match r { Ok(_) => Ok(true), Err(_) => Err(\"x\") }",
        "fn f(r: Result[Int, String]) -> Result[Bool, String] {\n  let e = match r { Ok(_) => return Ok(true), Err(e) => e }\n  let e2 = e\n  Err(e2)\n}",
        "fn f(r: Result[Int, String], b: Bool) -> Result[Bool, String] {\n  match r {\n    Ok(_) => Ok(b),\n    Err(e) => { let x = if b { e } else { { e } }\n var y = e\n if b { Err(x) } else { Err(y) } },\n  }\n}",
        "fn f(r: Result[Int, String], b: Bool) -> Result[Bool, String] {\n  match r {\n    Ok(_) => Ok(b),\n    Err(e) => { let x = if b { e } else { \"n\" }\n Err(x) },\n  }\n}",
        "fn f(r: Result[Int, Bool]) -> Int = match r { Ok(n) => n, Err(true) => 1 }",
        "fn f(r: Result[Int, Bool]) -> Int = match r { Ok(n) => n }",
        "fn f(r: Result[Result[Int, Bool], Bool]) -> Int = match r { Ok(Ok(n)) => n, Err(_) => 1, Ok(Err(false)) => 2 }",
        "fn f() -> Result[(), String] { Err(\"a\")?\n Ok(()) }",
        // trait bounds
        "fn show[T: Show](x: T) -> String = x.to_string()\nfn f(n: Int) -> String = show(n) + show(Some(n))",
        "struct P { x: Int }\nfn show[T: Show](x: T) -> String = x.to_string()\nfn f(p: P) -> String = show(p)",
        "struct P { x: Int }\nimpl Show for P { fn to_string(self) -> String = \"P\" }\nfn show[T: Show](x: T) -> String = x.to_string()\nfn f(p: P) -> String = show(p)",
        "struct P { x: Int }\nfn f(p: P) -> Bool = [p].contains(p)",
        "fn f(xs: List[Int]) -> Bool = xs.contains(2)",
        "fn f(o: Option[Int]) -> String = \"${o} ${Some(true)}\"",
        "trait Size { fn size(self) -> Int\n fn twice(self) -> Int = self.size() * 2 }\nimpl Size for Int { fn size(self) -> Int = self }\nfn f(n: Int) -> Int = n.twice() + n.size()",
        "trait Size { fn size(self) -> Int }\nfn both[A: Size, B: Size + Show](a: A, b: B) -> Int = a.size() + b.size()\nimpl Size for Int { fn size(self) -> Int = self }\nstruct P { x: Int }\nimpl Size for P { fn size(self) -> Int = self.x }\nfn f(p: P) -> Int = both(1, p)",
        "trait Size { fn size(self) -> Int }\nfn s[A: Size](a: A) -> Int = a.size()\nfn f() -> Int = s(())\nfn g(h: fn(Int) -> Int) -> Int = s(h)",
        "trait Show2 { fn show2(self) -> Int }\nfn s[A: Show2](a: A) -> Int = a.show2()\nfn f() -> Int = s(None)",
        "fn free[T: PIIFree](x: T) -> Int = 1\nfn f() -> Int = free(1)",
        "trait Show { fn to_string(self) -> Int }\nfn s[T: Show](x: T) -> Int = x.to_string()\nfn f() -> Int = s(1)",
        // `for`, assertions and operators by traits
        "fn f() -> Int { var n = 0\n for i in 0..10 { n = n + i }\n n }",
        "fn f(r: Range) -> Int { var n = 0\n for i in r { if i == 3 { continue }\n if i > 5 { break }\n n = n + i }\n n }",
        "fn f(xs: List[Int]) -> Int { var n = 0\n for x in xs { n = n + x }\n n }",
        "fn f(xs: Array[(Int, Bool)]) -> Int { var n = 0\n for (a, b) in xs { if b { n = n + a } }\n n }",
        "fn f(b: Bytes) -> Int { var n = 0\n for _ in b { n = n + 1 }\n n }",
        "fn f(m: Map[String, Int]) -> Int { var n = 0\n for (_, v) in m { n = n + v }\n n }",
        "fn f(xs: Slice[Int]) -> Int { var n = 0\n for x in xs { n = n + x }\n n }",
        "fn f(n: Int) { for x in n { } }",
        "fn f(xs: List[Option[Int]]) { for Some(x) in xs { } }",
        "fn f(xs: List[Int]) { for x in xs { x } }",
        "fn f(xs: List[Int]) { for x in xs { x = 1 } }",
        "fn f(xs: List[List[Int]]) -> Int { for x in xs { for y in x { return y } }\n 0 }",
        "struct P { x: Int, y: Int }\nfn f(xs: List[P]) -> Int { var n = 0\n for P { x, y: _ } in xs { n = n + x }\n n }",
        "enum List { Mine(Int) }\nfn f(x: List) { for y in x { } }",
        "fn f(a: Int) { assert(a > 0)\n assert(a) }",
        "fn f(a: Int) { assert(a > 0)\n assert_eq(a, 1) }",
        "fn f(a: Int) { assert_eq(a, true) }",
        "fn f(a: Option[Int]) { assert_eq(a, None)\n assert_eq([1], [2]) }",
        "fn f(a: Float32) { assert_eq(a, a) }",
        "struct P { x: Int }\nfn f(p: P) { assert_eq(p, p) }",
        "struct P derives Eq { x: Int }\nfn f(p: P) { assert_eq(p, P { x: 1 }) }",
        "struct P derives Eq { x: Int }\nfn f(p: P) -> Bool = p == p || p != p",
        "struct P { x: Int }\nfn f(p: P) -> Bool = p != p",
        "fn f(g: fn(Int) -> Int) -> Bool = g == g",
        "fn f(a: String, b: String) -> Bool = a < b\nfn g(a: Bool) -> Bool = a <= a",
        "fn f(a: (), b: ()) -> Bool = a == b",
        "struct V { x: Int }\nimpl Add for V { fn add(self, other: V) -> V = V { x: self.x + other.x } }\nfn f(a: V) -> V = a + a\nfn g(a: V) -> V = a - a\nfn h(a: V) -> V = a + 1",
        // the caller's capability variable beside the callee's
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn each[S, e](xs: Array[Int], row: fn(Int) -> N[S, e]) -> Array[N[S, e]] = xs.map(fn(t: Int) -> N[S, e] { row(t) })",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](n: N[Int, e]) -> N[Int, e] = pick(n, plain)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](n: N[Int, e]) -> N[Int, e] with Fs = pick(n, save)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](n: N[Int, e]) -> Box[N[Int, e]] = Box { it: n, f: plain }",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](n: N[Int, e]) -> Int with e = apply(n, fn(m: N[Int, e]) -> Int { (m.does)(1) })",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](a: N[Int, e], b: N[Int, e]) -> Array[N[Int, e]] = [same(a, b, plain)].map(fn(m: N[Int, e]) -> N[Int, e] { m })",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](n: N[Int, e]) -> Int with e = apply(n, fn(m: N[Int, e]) -> Int { save(m.key) })",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](n: N[Int, e]) -> Int = apply(n, fn(m: N[Int, e]) -> Int { (m.does)(1) })",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](n: N[Int, e]) -> N[Int, e] with e = pick(n, save)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](n: N[Int, e]) -> Box[N[Int, e]] = Box { it: n, f: save }",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](a: fn(Int) -> Int, b: fn(Int) -> Int with e) -> fn(Int) -> Int = same(a, b, plain)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](a: fn(Int) -> Int with e, b: fn(Int) -> Int with Fs) -> fn(Int) -> Int with e = same(a, b, plain)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](a: N[Int, e], b: N[Int, Fs]) -> N[Int, e] = same(a, b, plain)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nfn f[e](a: N[Int, e]) -> N[Int] = pick(a, plain)",
        // a function's own capability variable, left out of a type or kept in it
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[S, e](a: N[S, e]) -> N[S] = a",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> N[Int] = id(a)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> N[Int] = a.me()",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> N[Int, Fs] = a",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, Fs]) -> N[Int, e] = a",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[d, e](a: N[Int, d]) -> N[Int, e] = a",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> Keep = Keep { n: a }",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e], b: N[Int]) -> N[Int] { var x = b\n  x = a\n  x }",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e], b: N[Int]) -> N[Int] = if a.key > 0 { b } else { a }",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e], b: N[Int]) -> N[Int] = match a.key { 0 => b, _ => a }",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e], b: N[Int]) -> Array[N[Int]] = [b, a]",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e], b: Array[N[Int]]) -> Array[N[Int]] = b.push(a)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> Option[N[Int]] = Some(a)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> fn() -> N[Int] = fn() -> N[Int] { a }",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: fn(N[Int]) -> Int, b: N[Int, e]) -> Int = a(b)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: fn() -> N[Int, e]) -> fn() -> N[Int] = a",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> Int = a.run(1)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> N[Int, e] = id(a).me()",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e]) -> Int with e = a.me().run(1)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[e](a: N[Int, e], b: N[Int, e]) -> Array[N[Int, e]] = [a, b].push(if a.key > 0 { a } else { b })",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f[S, e](a: N[S, e], s: S) -> S with e = a.run(s)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn g[e](a: N[Int, e]) -> N[Int, e] = a\nfn f[e](a: N[Int, e]) -> N[Int, e] = g(g(a))",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn g[d, e](a: N[Int, d], b: N[Int, e]) -> N[Int, e] = b\nfn f[d, e](a: N[Int, d], b: N[Int, e]) -> N[Int, d] = g(b, a)",
        "struct N[S, e] { key: Int, does: fn(S) -> S with e }\nfn save(n: Int) -> Int with Fs = n\nfn plain(n: Int) -> Int = n\nfn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)\nfn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  x }\nfn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)\n  if f(2) == 2 { a } else { b } }\nstruct Box[T, q] { it: T, f: fn(Int) -> Int with q }\nimpl[S, e] N[S, e] {\n  fn me(self) -> N[S, e] = self\n  fn run(self, s: S) -> S with e = (self.does)(s)\n}\nstruct Keep { n: N[Int] }\nfn id[T](x: T) -> T = x\nfn f() -> Int with Fs = N { key: 1, does: save }.me().run(1)",
        // closures and function values
        "fn f(n: Int) -> Int { let g = fn(x: Int) -> Int { x + n }\n g(1) }",
        "fn f(xs: List[Int], n: Int) -> List[Int] = xs.map(fn(x) { x + n })",
        "fn f(xs: List[Int]) -> Int = xs.fold(0, fn(a, b) { a + b })",
        "fn f(n: Int) -> fn(Int) -> fn(Int) -> Int = fn(a) { fn(b) { a + b + n } }",
        "fn f() -> Int { var n = 1\n let g = fn() { n }\n g() }",
        "fn f() -> Int { let n = 1\n let g = fn() { n = 2 }\n g()\n n }",
        "fn f(xs: List[Int]) -> List[Int] = xs.map(fn(x: Bool) { 1 })",
        "fn f(xs: List[Int]) -> List[Bool] = xs.map(fn(x) { x })",
        "fn f(xs: List[Int]) -> List[Int] = xs.map(fn(x, y) { x })",
        "fn twice(n: Int) -> Int = n * 2\nfn f(xs: List[Int]) -> List[Int] = xs.map(twice)\nfn g() -> fn(Int) -> Int = twice",
        "fn f(xs: List[Int]) -> List[Option[Int]] = xs.map(Some)",
        "fn f(g: fn(Int) -> Int) -> Int = g(true)\nfn h(g: fn(Int) -> Int) -> Int = g(1, 2)\nfn i(g: Int) -> Int = g(1)",
        "fn f(g: fn() -> fn(Int) -> Int) -> Int = g()(1)",
        "fn f() -> Int { let g = fn(x) { x }\n g(1) }\nfn h() { let g = fn(x) { x } }",
        "fn f() -> Int { let g = fn(x) { x(1) }\n 1 }",
        "fn say(n: Int) with Stdio = ()\nfn f(g: fn(Int)) = g(1)\nfn h() = f(fn(x) { say(x) })",
        "fn say(n: Int) with Stdio = ()\nfn each[e](g: fn(Int) with e) with e = g(1)\nfn h() with Stdio = each(fn(x) { say(x) })\nfn i() = each(fn(x) { say(x) })\nfn j() = each(fn(x) { })\nfn k() with Stdio = each(say)",
        "fn say(n: Int) with Stdio = ()\nfn f() with Stdio { let g = fn(x: Int) with Clock { say(x) } }",
        "fn say(n: Int) with Stdio = ()\nfn f() with Stdio { let g = fn(x: Int) with Stdio, Clock { say(x) }\n g(1) }",
        "fn say(n: Int) with Stdio = ()\nfn f(g: fn(Int) with Stdio) = g(1)",
        "fn f(g: fn(Int) with Stdio) -> fn(Int) = g",
        "fn f(g: fn(Int)) -> fn(Int) with Stdio = g",
        "fn f(b: Bool, g: fn(Int) -> Int) -> fn(Int) -> Int = if b { g } else { fn(x) { x } }",
        "fn f(o: Option[Int]) -> Option[Int] { let g = fn(x: Int) -> Option[Int] { let y = o?\n if y > x { return None }\n Some(y) }\n g(1) }",
        "fn f(r: Result[Int, String]) -> Result[Int, String] = match r { Ok(n) => Ok(n), Err(e) => { let g = fn() -> Result[Int, String] { Err(e) }\n g() } }",
        "fn f() -> Int { let g = fn(x: Int, x: Int) { x }\n 1 }",
        "fn f() { while true { let g = fn() { break } } }",
        "struct P { x: Int, y: Int }\nfn f(a: Int) -> P { let g = fn(x: Int) -> P { P { x: x, y: a } }\n let h = fn() -> P { g(a) }\n h() }",
        "fn f() -> Option[Int] = Some",
        "fn f(a: Int) -> Int { let g = fn(x: Int) -> Int { let y = { a + x }\n if y > 1 { a } else { a + y } }\n g(1) }",
        "struct P { x: Int, y: Int }\nfn f(r: Option[P]) -> Option[Int] { let P { x, y } = r?\n Some(x + y) }",
        // contracts
        "fn f(n: Int) -> Int requires n > 0 ensures result > 0 = n",
        "fn f(n: Int) -> Int ensures result >= 0 ensures result >= n { let m = n\n if m < 0 { 0 } else { m } }",
        "fn f(n: Int) -> Int requires n = n",
        "fn f(result: Int) -> Int ensures result > 0 = result",
        "fn f(n: Int) -> Int requires result > 0 = n",
        "fn f(a: Int where a > 0, b: Int where b > a) -> Int = a + b",
        "fn f(a: Int where a > b, b: Int) -> Int = a + b",
        "fn f(a: Int where a > c, b: Int) -> Int = a + b",
        "fn say(n: Int) -> Bool with Stdio = true\nfn f(n: Int) -> Int with Stdio requires say(n) = n",
        "fn f(n: Int) -> Int requires { return true } = n",
        "fn f(n: Int) -> Int requires { assert(true)\n true } = n",
        "fn f(xs: List[Int]) -> Int requires xs.all(fn(x) { x > 0 }) ensures xs.any(fn(x) { x <= result }) = xs.fold(0, fn(a, b) { a + b })",
        "fn f(o: Option[Int]) -> Int ensures match o { Some(x) => result == x, None => result == 0 } = match o { Some(x) => x, None => 0 }",
        // labels
        "fn f(a: Int, *, scale: Int, round: Bool) -> Int = a\nfn g() -> Int = f(1, scale: 2, round: true)\nfn h() -> Int = f(1, round: true, scale: 2)\nfn i() -> Int = f(1, 2, true)\nfn j() -> Int = f(1, scale: 2)\nfn k() -> Int = f(a: 1, scale: 2, round: true)\nfn l() -> Int = f(1, scal: 2, round: true)\nfn m() -> Int = f(scale: 2, round: true)\nfn n() -> Int = f(1, scale: 2, scale: 3)",
        "fn f(a: Int) -> Int = a\nfn g() -> Int = f(a: 1)\nfn h() -> Int = f(b: 1)",
        "struct P { x: Int }\nimpl P { fn at(self, *, by: Int) -> Int = self.x + by }\nfn f(p: P) -> Int = p.at(by: 1)\nfn g(p: P) -> Int = p.at(1)",
        "fn f(a: Int, *, by: Int) -> Int = a\nfn g() -> fn(Int, Int) -> Int = f",
        "enum S { Circle(center: Int, r: Int), Dot(Int) }\nfn f() -> S = Circle(center: 1, r: 2)\nfn g(r: Int) -> S = Circle(center: 1, r)\nfn h() -> S = Circle(1, 2)\nfn i() -> S = Circle(r: 2, center: 1)\nfn j() -> S = Circle(center: 1, q: 2)\nfn k() -> S = Dot(n: 1)\nfn l() -> fn(Int, Int) -> S = Circle\nfn m() -> S = Circle(center: 1)\nfn n() -> S = Dot(1, n: 2)",
        "enum S { Circle(center: Int, r: Int), Dot(Int) }\nfn f(s: S) -> Int = match s { Circle(center: c, r) => c + r, Dot(n) => n }\nfn g(s: S) -> Int = match s { Circle(c, r) => c, Dot(n) => n }\nfn h(s: S) -> Int = match s { Circle(r: a, center: b) => a, Dot(n) => n }\nfn i(s: S) -> Int = match s { Circle(center: _, r: _) => 1, Dot(x: n) => n }",
        "fn f(g: fn(Int) -> Int) -> Int = g(x: 1)",
        // floats, and fields of tuples and newtypes
        "fn f() -> Float = 1.5\nfn g() -> Float32 = 1.5\nfn h() -> Float = -1.5 + 2.0 * 3.0",
        "fn f(x: Float32) -> Float32 = x * 2.0\nfn g(x: Float32) -> Float32 = 2.0 * x\nfn h(x: Float32) -> Bool = 2.0 < x",
        "fn f() -> Float32 { let x = 1.5\n x }\nfn g() -> Float { let x = 1.5\n let y = x\n y }",
        "fn f() -> Int = 1.5\nfn g() -> Float = 1\nfn h() -> Bool = 1.5 == 1",
        "fn f() -> Float = 1.5.floor()\nfn g() -> Float32 = 1.5.floor()\nfn h() -> String = \"${1.5}\"",
        "fn f() -> Bool = 1.5 == 2.5\nfn g() -> Float = 1.5 % 2.0\nfn h() -> Float = 1.5 + 1",
        "fn f() -> Array[Float32] = [1.5, 2.5]\nfn g() -> Option[Float32] = Some(1.5)\nfn h() { let xs = [1.5] }",
        "test \"a\" { assert_eq(1.5, 1.5) }",
        "const half: Float = 0.5\nfn f() -> Float = half",
        "fn f(b: Bool, x: Float32) -> Float32 = if b { 1.5 } else { x }\nfn g(b: Bool) -> Float = if b { 1.5 } else { 2.5 }",
        "fn f(t: (Int, Bool)) -> Int = t.0\nfn g(t: (Int, Bool)) -> Bool = t.1\nfn h(t: (Int, Bool)) -> Bool = t.2\nfn i(t: (Int, Bool)) -> Bool = t.x",
        "fn f(t: ((Int, Bool), Int)) -> Bool = t.0.1",
        "newtype M = Int\nfn f(m: M) -> Int = m.0\nfn g(m: M) -> Int = m.1\nfn h(m: M) -> Int = m.x",
        "newtype W[T] = Option[T]\nfn f(w: W[Int]) -> Option[Int] = w.0",
        // print
        "fn main() with Stdio { print(1)\n print(\"a\")\n print(1.5)\n print('a')\n eprint(1)\n eprint(\"a\")\n eprint(1.5) }",
        "fn main() with Stdio = print(true)\nfn f() with Stdio = eprint(true)",
        "fn main() with Stdio = print()\nfn f() with Stdio = print(1, 2)\nfn g() with Stdio = eprint()",
        "fn main() = print(1)\nfn f() with Clock = eprint(\"a\")",
        "fn main() with Stdio { let show = fn(x: Int) with Stdio { print(x) }\n show(1) }",
        "fn f(n: Int) -> Int requires { print(n)\n true } = n",
        "fn f() with Stdio { let g = print }",
        "fn f(xs: List[Int]) with Stdio = xs.each(fn(x) { print(x) })",
        // loops' contracts, structs with conditions and `to_string`
        "fn f(n: Int) -> Int { var i = 0\n while i < n invariant i >= 0 decreases n - i { i = i + 1 }\n i }",
        "fn f(n: Int) { var i = 0\n while i < n invariant i { i = i + 1 } }",
        "fn f(n: Int) { var i = 0\n while i < n decreases i > 0 { i = i + 1 } }",
        "fn f(n: Int) { var i = 0\n while i < n decreases n - i decreases n { i = i + 1 } }",
        "fn f(n: Int) { var i = 0\n while i < n invariant i >= 0 invariant i <= n { if i == 3 { break }\n i = i + 1 } }",
        "fn say() -> Bool with Stdio = true\nfn f() with Stdio { while true invariant say() { } }",
        "struct R { lo: Int, hi: Int } where lo <= hi\nfn f() -> R = R { lo: 1, hi: 2 }\nfn g(n: Int) -> R = R { hi: n, lo: n - 1 }\nfn h() -> R = R { lo: 1, hi: true }",
        "struct W[T] { x: T, n: Int } where n > 0\nfn f() -> W[Bool] = W { x: true, n: 1 }",
        "fn f() -> String = 1.to_string()\nfn g() -> String = true.to_string()\nfn h() -> String = 1.5.to_string()\nfn i() -> String = \"a\".to_string()\nfn j() -> String = 1.to_string(2)",
        // what a debug run shows, and personal data
        "struct E { n: Int } derives Eq, Show\nimpl Detailed for E { fn detailed(self) -> String = \"n\" }\ntest \"a\" { assert_eq(E { n: 1 }, E { n: 1 }) }\ntest \"b\" { assert_eq(Some(E { n: 1 }), None) }",
        "struct C { email: PII[String] }\nfn f(a: C, b: C) -> List[C] = [a, b].to_list()",
        // patterns as parameters, and of arrays
        "fn f((a, b): (Int, Bool)) -> Int = if b { a } else { 0 }\nfn g(_: ()) -> Int = 1\nfn h(Some(x): Option[Int]) -> Int = x\nfn i(_: Int) -> Int = 2\nfn j((): ()) -> Int = 1",
        "fn f(xs: Array[(Int, Int)]) -> Array[Int] = xs.map(fn((a, b): (Int, Int)) -> Int { a + b })",
        "fn f(xs: Array[Int]) -> Int = match xs {\n [] => 0,\n [a] => a,\n [a, .., b] => a + b,\n}",
        "fn f(xs: Array[Int]) -> Int = match xs {\n [0, ..] => 0,\n [a, b] if a > b => a,\n [_, ..rest] => rest.len(),\n _ => 4,\n}",
        "fn f(xs: Array[Int]) -> Int = match xs {\n [..init, last] => init.len() + last,\n all => all.len(),\n}",
        "fn f(xs: Slice[Int]) -> Int = match xs {\n [] => 0,\n [a, ..rest] => a + f(rest),\n}\nfn g(xs: Slice[Int]) -> Int = match xs {\n [1, 2] => 3,\n all => all.len(),\n}",
        "fn f(xs: Array[Int]) -> Int = match xs {\n [] => 0,\n [a, b, ..] => a,\n}\nfn g(xs: Array[Int]) -> Int = match xs {\n [] => 0,\n [_, _] => 1,\n}",
        "fn f(xs: Array[Int]) -> Int = match xs {\n [..] => 0,\n [] => 1,\n}\nfn g(xs: Array[Int]) -> Int = match xs {\n [] => 0,\n Some(1) => 1,\n _ => 2,\n}",
        "fn f(xs: List[Int]) -> Int = match xs {\n [] => 0,\n _ => 1,\n}\nfn g(b: Bytes) -> Int = match b {\n [] => 0,\n _ => 1,\n}\nfn h(n: Int) -> Int = match n {\n [] => 0,\n _ => 1,\n}",
        "fn f([a, b]: Array[Int]) -> Int = a",
        "fn f(xs: Array[(Int, Option[Int])]) -> Int = match xs {\n [(a, Some(b)), (c, _)] => a + b + c,\n [(a, _), ..] => a,\n [] => 0,\n}",
        // a trait a type does not implement: what its comment says, and
        // whether an impl could be written
        "/// Has a name.\n/// And a second line.\ntrait Named { fn name(self) -> String }\nfn f[T: Named](x: T) -> String = x.name()\nstruct P { x: Int }\nfn g(p: P) -> String = f(p)\nfn h() -> String = f(1)\nfn i() -> String = f(fn(n: Int) -> Int { n })\nfn j[U](u: U) -> String = f(u)\nfn k() -> String = f((1, 2))",
        "// Not a doc comment.\ntrait A { fn a(self) -> Int }\n/// Set apart.\n\ntrait B { fn b(self) -> Int }\n/// Is public.\npub trait C { fn c(self) -> Int }\nfn a[T: A](x: T) -> Int = x.a()\nfn b[T: B](x: T) -> Int = x.b()\nfn c[T: C](x: T) -> Int = x.c()\nfn f() -> Int = a(1)\nfn g() -> Int = b(1)\nfn h() -> Int = c(1)",
        "fn same[T: Eq](a: T, b: T) -> Bool = a == b\nstruct P { x: Int }\nfn f(p: P) -> Bool = same(p, p)\nfn g(a: HashState) -> Bool = same(a, a)\nfn h(c: Chan[Int]) -> Bool = same(c, c)\nfn i(g: fn(Int) -> Int) -> Bool = same(g, g)",
        "/// Takes `N`.\ntrait Takes[N] { fn take(self, n: N) -> Int }\nimpl[T: Takes[N], N] Takes[N] for List[T] { fn take(self, _n: N) -> Int = 1 }\nfn f[A: Takes[Int]](a: A) -> Int = a.take(1)\nfn g() -> Int = f(true)\nfn h() -> Int = f([true].to_list())",
        // the host's functions, and methods a type does not have
        "fn f() -> Result[Listener, String] with Net = listen(80)\nfn g(l: Listener) -> Int with Net = match l.accept() {\n Ok(c) => match c.read() { Ok(t) => t.len(), Err(_) => 0 },\n Err(_) => l.port(),\n}\nfn h(c: Conn) with Net { let r = c.write(\"a\")\n c.set_deadline(Duration.ms(5))\n c.close() }\nfn i(c: Conn) -> Result[(), String] with Net = c.write_bytes(\"a\".to_bytes())",
        "fn f() -> Int = listen(80)\nfn g() -> Int = random_bits()\nfn h() -> Int with Random = random_bits(1)\nfn i() -> Int with Random = random_bits()\nfn j(l: Listener) -> Int = l.port()",
        "fn f() -> Int with Clock = now_ns()\nfn g() = sleep_ms(3)\nfn h() -> Int = hash_seed()\nfn i() = fs_stat(\"a\")\nfn j() = trace_enable(true)\nfn k() = test_take(1)\nfn l() = crypto_take(1)\nfn m() = nothing(1)\nfn n() = read(1)\nfn o() -> Int = time_floor_mod(1, 2)",
        "fn f(n: Int) -> Int = n.nothing()\nfn g(s: String) -> Int = s.slice(1, 2)\nfn h(b: Bytes) -> Int = b.slice(1, 2)\nfn i(b: Bool) -> Int = b.nothing()\nfn j(xs: List[Int]) -> Int = xs.nothing()\nfn k(xs: Array[Int]) -> Int = xs.raw_get(1)\nfn l(c: Char, x: Float, y: Float32) -> Int = c.nothing()\nfn m(x: Float) -> Int = x.nothing()\nfn n(x: Float32) -> Int = x.raw_min(x)\nfn o(b: Bytes) -> Int = b.nothing()\nfn p(o: Option[Int]) -> Int = o.nothing()\nfn q(r: Result[Int, String]) -> Int = r.nothing()",
        "struct P { x: Int }\nfn f(p: P) -> Int = p.nothing()\nfn g(p: P) -> Bool = p.eq(p)\nfn h(p: P) -> Int = p.compare(p)\nfn i(t: Task[Int]) -> Int = t.nothing()\nfn j(c: Chan[Int]) -> Int = c.nothing()\nfn k(l: Listener) -> Int = l.nothing()\nfn l(c: Conn) -> Int = c.nothing()\nfn m(b: Bool) -> String = b.to_string()",
        "trait Named[T] { fn named(self) -> T }\nstruct P { x: Int }\nfn f(p: P) -> Int = p.named()",
        "fn f(b: Bytes) -> Bool = rsa_verify_sha256(b, b, b)\nfn g(s: String) -> Bool with Fs = file_exists(s)\nfn h(n: Int) -> String with Env = env_take(n)\nfn i(b: Bytes) -> Int with Net = http_send(b)",
        // a constructor called as a trait of the prelude, which it does not hide
        "enum Msg derives Eq { Show(Int), Eq, Hash(Msg) }\nstruct P derives Show, Eq, Hash { a: Int }\nfn f(p: P) -> String = \"${p}\"\nfn g(p: P) -> Bool = p == p\nfn h() -> Msg = Hash(Show(1))\nfn i(m: Msg) -> Bool = m == Eq",
        // tasks and channels
        "fn work(n: Int) -> Int = n\nfn f() -> Int with Spawn = school {\n let t = spawn work(1)\n match t.join() { Ok(n) => n, Err(_) => 0 }\n}\nfn g() with Spawn { let t = spawn work(1)\n t.cancel() }\nfn h() -> Result[Int, String] with Spawn { let t = spawn work(1)\n t.try_join() }\nfn i() with Spawn { let _ = spawn print(1) }\nfn j() { let _ = spawn work(1) }",
        "fn work(n: Int) -> Result[Int, String] = Ok(n)\nfn f() -> Result[Result[Int, String], String] with Spawn { let t = spawn work(1)\n t.join() }\nfn g() -> Result[Result[Int, String], String] with Spawn { let t = spawn work(1)\n t.try_join() }",
        "fn f() -> Int with Spawn { let c = chan(2)\n let _ = c.send(1)\n c.close()\n match c.recv() { Ok(n) => n, Err(_) => 0 } }\nfn g() { let c: Chan[Int] = chan(1) }\nfn h(c: Chan[Int]) -> Int with Spawn { let _ = c.send(\"a\")\n 1 }\nfn i() -> Bool with Spawn = cancelled()\nfn j() -> Bool with Spawn = cancelled(1)",
        "fn f(c: Chan[Int]) -> Int with Spawn { var n = 0\n for x in c { n = n + x }\n n }\nfn g(c: Chan[(Int, Bool)]) -> Int with Spawn { var n = 0\n for (a, _) in c { if a == 2 { break }\n n = n + a }\n n }\nfn h(c: Chan[Int]) { for x in c { } }",
        "fn f() -> Result[(), String] with Clock = sleep(Duration.ms(5))\nfn g() -> Result[(), String] = sleep(Duration.ms(5))\nfn h() with Spawn, Clock { school(deadline: Duration.ms(5)) { let _ = sleep(Duration.ms(1)) } }\nfn i() with Spawn { school(deadline: Duration.ms(5)) { } }\nfn j() with Spawn { school(deadline: 5) { } }",
        "fn f() -> Int with Spawn { while true { school { break } }\n 1 }\nfn g() -> Int with Spawn { school { return 1 } }\nfn h() with Spawn { school { while true { break } } }\nfn i() with Spawn { school { while true { continue } } }",
        "fn f(a: Chan[Int], b: Chan[String]) -> Int with Spawn = select {\n x = a.recv() => x,\n y = b.recv() => y.len(),\n a.closed() => 0,\n cancelled() => 2,\n else => 3,\n}\nfn g(a: Chan[Int]) -> Int with Spawn = select {\n a.recv() => 1,\n}\nfn h(a: Int) -> Int with Spawn = select {\n a.recv() => 1,\n}\nfn i(a: Chan[Int]) -> Int = select {\n a.recv() => 1,\n}\nfn j(a: Chan[Int]) -> Int with Spawn = select {\n a.recv() => 1,\n else => \"a\",\n}",
        "fn f(n: Int) -> Int requires cancelled() = n\nfn g(n: Int) -> Int requires n > { let c: Chan[Int] = chan(1)\n 1 } = n\nfn h(t: Task[Int]) -> Int requires school { true } = 1",
        // template literals, bounds of generic traits, logs and notes
        "struct Q { text: String, n: Int }\nimpl Template[Int] for Q {\n fn from_template(pieces: Array[String], parts: Array[Int]) -> Q = Q { text: pieces.join(\"?\"), n: parts.len() }\n}\nimpl Hole[Int] for Int { fn hole(self) -> Int = self }\nimpl Hole[Int] for String { fn hole(self) -> Int = self.len() }\nfn f(a: Int, s: String) -> Q = t\"a ${a} b ${s}\"\nfn g() -> Q = t\"plain\"\nfn h() -> Int { let q: Q = t\"x ${1 + 2}\"\n q.n }\nfn i() -> Q = t\"${true}\"\nfn j() -> String = t\"a\"\nfn k() { let q = t\"a\" }\nfn l() -> Int = t\"a ${1}\"\nfn m(b: Bool) -> Q = if b { t\"a\" } else { t\"b ${2}\" }\nfn n() -> Q = Q.from_template([\"a\"], [])",
        "struct P { x: Int, y: Int }\nfn f(p: P) with Log = log_info(t\"at ${p.x} and ${p.y}\")\nfn g(r: Result[Int, String]) with Log { match r { Ok(n) => log_debug(t\"got ${n}\"), Err(e) => log_error(t\"failed: ${e} ${1}\") } }\nfn h(r: Result[Int, String]) with Log = log_warn(t\"got ${r}\")\nfn i(p: P) with Log = log_info(t\"at ${p}\")\nfn j() = log_info(t\"no\")\nfn k(s: Secret[String]) with Log = log_info(t\"s ${s}\")\nfn l(o: Option[Int]) with Log = log_info(t\"o ${o} ${1.5}\")\nfn m() with Log = log_info(\"text\")\nfn n(o: Option[Secret[Int]]) with Log = log_info(t\"o ${o}\")",
        "enum E { Bad(Int) }\nimpl Show for E { fn to_string(self) -> String = \"bad\" }\nimpl Detailed for E { fn detailed(self) -> String = \"bad, in detail\" }\nfn f(e: E) with Log = log_error(t\"failed: ${e}\")\nfn g(r: Result[Int, E]) with Log { match r { Err(e) => log_error(t\"failed: ${e} of ${1}\"), _ => {} } }\nfn h(n: Int) with Log = log_info(t\"n ${n}\")",
        "fn f(r: Result[Int, String], p: String) -> Result[Int, String] = r.note(t\"reading ${p}\")\nfn g(r: Result[Int, String]) -> Result[Int, String] { let n = r.note(t\"first\").note(t\"second\")?\n Ok(n) }\nfn h(r: Result[Int, String]) -> Result[Int, String] = r.note()\nfn i(r: Result[Int, String]) -> Result[Int, String] = r.note(\"text\")\nfn j(o: Option[Int]) -> Option[Int] = o.note(t\"a\")",
        "trait Make[P] { fn make(self) -> P }\nimpl Make[Int] for Bool { fn make(self) -> Int = 1 }\nimpl Make[String] for Bool { fn make(self) -> String = \"a\" }\nimpl Make[Int] for Char { fn make(self) -> Int = 2 }\nfn made[T: Make[P], P](x: T) -> P = x.make()\nfn f() -> Int = made(true)\nfn g() -> String = made(true)\nfn h() { let x = made(true) }\nfn i() { let x = made('a')\n print(x) }\nfn j() -> Int = made(1)\nfn k() -> String = made('a')",
        "trait Template { fn from_template(self) -> Int }\nfn f() -> Int = t\"a\"",
        // capability variables in structs and results
        "struct Routes[e] { hs: Array[(Int, fn(Int) -> Int with e)] }\nfn routes[e]() -> Routes[e] = Routes { hs: [] }\nimpl[e] Routes[e] {\n fn get(self, p: Int, h: fn(Int) -> Int with e) -> Routes[e] = Routes { hs: self.hs.push((p, h)) }\n fn serve(self, p: Int) -> Int with e { for (q, h) in self.hs { if q == p { return h(p) } }\n 404 }\n}\nfn health(p: Int) -> Int = p + 1\nfn loud(p: Int) -> Int with Stdio { print(p)\n p }\nfn f() -> Int with Stdio { let app = routes().get(1, health).get(2, loud)\n app.serve(1) }\nfn quiet(r: Routes) -> Int = r.serve(1)\nfn g() -> Int = quiet(routes().get(1, health))\nfn h() -> Int with Stdio { let app: Routes[Stdio, Net] = routes()\n app.get(1, health).get(2, loud).hs.len() }\nfn i() -> Int with Stdio { let built = Routes { hs: [(1, loud)] }\n built.serve(1) }\nfn j(r: Routes[Net]) -> Int { let Routes { hs } = r\n hs.len() }\nfn k(b: Bool, r: Routes[Net]) -> Routes[Net] = if b { r } else { routes() }",
        "struct Routes[e] { hs: Array[(Int, fn(Int) -> Int with e)] }\nfn routes[e]() -> Routes[e] = Routes { hs: [] }\nimpl[e] Routes[e] {\n fn get(self, p: Int, h: fn(Int) -> Int with e) -> Routes[e] = Routes { hs: self.hs.push((p, h)) }\n fn serve(self, p: Int) -> Int with e { for (q, h) in self.hs { if q == p { return h(p) } }\n 404 }\n}\nfn health(p: Int) -> Int = p + 1\nfn loud(p: Int) -> Int with Stdio { print(p)\n p }\nfn f() -> Int = routes().get(2, loud).serve(2)\nfn g() with Stdio { let app: Routes[Net] = routes().get(2, loud)\n print(1) }\nfn quiet(r: Routes) -> Int = r.serve(1)\nfn h() with Stdio { print(quiet(routes().get(2, loud))) }\nfn i() with Stdio { let a = routes().get(1, health)\n print(a.serve(1))\n print(a.get(2, loud).serve(2)) }\nfn j(r: Routes[Stdio]) -> Routes[Net] = r",
        // a struct wanted with a capability beside the callee's variable
        "struct Routes[e] { hs: Array[(Int, fn(Int) -> Int with e)] }\nfn routes[e]() -> Routes[e] = Routes { hs: [] }\nimpl[e] Routes[e] {\n fn get(self, p: Int, h: fn(Int) -> Int with e) -> Routes[e] = Routes { hs: self.hs.push((p, h)) }\n fn serve(self, p: Int) -> Int with e = p\n}\nfn loud(p: Int) -> Int with Stdio { print(p)\n p }\nfn timed[e](r: Routes[Clock, e]) -> Routes[Clock, e] = r\nfn a() -> Int with Stdio, Clock = timed(routes().get(1, loud)).serve(1)\nfn b() -> Int with Clock = timed(timed(routes())).serve(1)\nfn c() -> Int with Stdio { let r: Routes[Stdio, Clock] = routes()\n let t = timed(r)\n 1 }\nfn d() -> Int with Stdio = timed(routes().get(1, loud)).serve(1)\nfn e() -> Int with Clock = timed(routes().get(1, loud)).serve(1)\nfn f(r: Routes[Stdio]) -> Int with Stdio, Clock = timed(r).serve(1)",
        "fn twice[e](x: Int, next: fn(Int) -> Int with e) -> Int with e = next(next(x))\nfn same[e](m: fn(Int, fn(Int) -> Int with e) -> Int with e) -> fn(Int, fn(Int) -> Int with e) -> Int with e = m\nfn loud(x: Int) -> Int with Stdio { print(x)\n x + 1 }\nfn take(f: fn(Int, fn(Int) -> Int with Stdio) -> Int with Stdio) -> Int with Stdio = f(10, loud)\nfn f() -> Int with Stdio { let f: fn(Int, fn(Int) -> Int with Stdio) -> Int with Stdio = same(twice)\n f(1, loud) }\nfn g() -> Int with Stdio = take(same(twice))\nfn h() with Stdio { let f = same(twice)\n print(f(1, loud)) }",
        "struct P { x: Int }\nimpl P {\n fn make(x: Int, by: Int) -> P = P { x: x + by }\n fn sum(self, to: Int) -> Int = self.x + to\n}\nstruct Box[T] { v: T }\nimpl[T] Box[T] { fn get(self) -> T = self.v }\nfn use_it(f: fn(Int, Int) -> P) -> Int = f(1, 2).x\nfn a() -> Int = use_it(P.make)\nfn b(p: P) -> Int { let f = P.sum\n f(p, 2) }\nfn c(b: Box[Int]) -> Int { let f: fn(Box[Int]) -> Int = Box.get\n f(b) }\nfn d() { let f = Box.get }\nfn e() { let f = P.nope }\nfn f(ps: List[P]) -> List[Int] = ps.map(P.sum)",
        "fn wrap[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = fn(x) { next(x) + 1 }\nfn loud(x: Int) -> Int with Stdio { print(x)\n x }\nfn f() -> Int { let g = wrap(fn(x) { x })\n g(1) }\nfn h() -> Int with Stdio { let g = wrap(loud)\n g(1) }\nfn i() -> Int { let g = wrap(loud)\n g(1) }\nfn j() -> fn(Int) -> Int with Stdio = wrap(wrap(loud))",
        // `same as`, `cost`, `extern`, holes and benches
        "import \"std/url\"\nimport \"std/json\"\nfn a(u: url.Url) -> String = u.host\nfn b(u: url.Url) -> Int { let url.Url { host, .. } = u\n 1 }\nfn c() -> url.Url = url.Url { host: \"x\" }\nfn d(x: json.Exposed[Int]) -> Int = x.value",
        "fn slow(n: Int) -> Int = n + n\nfn a(n: Int) -> Int same as slow = n * 2\nfn f(x: Float) -> Float = x\nfn b(x: Float) -> Float same as f = x + 0.0\nfn c(n: Int) -> Int same as nope = n\nfn d(n: Int) -> Int same as d = n\nfn id[T](x: T) -> T = x\nfn e(n: Int) -> Int same as id = n\nfn say(n: Int) -> Int with Stdio { print(n)\n n }\nfn g(n: Int) -> Int same as say = n\nfn h(n: Int, m: Int) -> Int same as slow = n + m\nfn i(n: Int) -> Int ensures result > n same as slow = n * 2",
        "fn a(n: Int) -> Int cost n = n\nfn b(n: Int) -> Int cost 1 = n\nfn c(xs: Array[Int]) -> Int cost n * log(n) where n = xs.len() = 1\nfn d(n: Int) -> Int cost log(n) * n = n\nfn e(n: Int) -> Int cost n + n = n\nfn f(n: Int) -> Int cost m = n\nfn g(x: Float) -> Int cost 1 = 1\nfn h(x: Float) -> Int cost x = 1\nfn i(x: Float) -> Int cost n where n = x.len() = 1\nfn j(n: Int) -> Int cost k where k = n + 1 = 1\nfn k(a: Int, b: Int) -> Int cost n where n = a, m = b = 1\nfn l(n: Int) -> Int with Stdio cost n = 1\nfn m(s: String) -> Int cost n * n where n = s.len() = 1",
        "extern \"m\" fn a(x: Int, y: Float) -> Bool\nextern \"m\" fn b(x: Bool)\nextern \"m\" fn c(x: String) -> Int\nextern \"m\" fn d(x: Int) -> String\nextern \"m\" fn e(x: Int) -> Int with Stdio",
        "fn f(x: Int) -> Int = x + ?rest\nfn g() -> String { let y: Int = ?y\n ?out }\nfn h(x: Int) -> Int requires ?why = x",
        "bench \"a\" { let xs = [1, 2]\n measure { xs.len() } }\nbench \"b\" { let x = 1 }\nbench \"c\" { measure { 1 }\n measure { 2 } }\nbench \"d\" { for i in 0..2 { measure { i } } }\nfn f() { measure { 1 } }\nbench \"e\" { measure { 1 }\n 3 }\nbench \"g\" { let f = fn() { measure { 1 } }\n f() }\nbench \"h\" { measure { \"a\" + \"b\" } }",
        // tests with cases and inputs
        "test \"t\" {\n  each case {\n    let n = 3\n    if n > 2 { run case(n) } else { run case(1 + n) }\n  }\n  case \"one\" (n: Int) { assert(n == 1) }\n  case \"two\" (m: Int) for x: Int, b: Bool { assert(m + x == 2 || b) }\n}\ntest \"u\" {\n  case \"a\" { assert(true) }\n  case \"b \\\"q\\\"\" { assert(false) }\n}\ntest \"w\" for x: Int, xs: Array[Int] { assert(xs.len() != x) }\ntest \"v\" {\n  each case { run case(\"x\") }\n  case \"c\" { }\n  case \"d\" (s: String) { let t = s + s\n assert(t == s) }\n  case \"e\" (s: Int) { assert(s == 1) }\n}",
        "test \"t\" {\n  each case { run case() }\n  case \"one\" (n: Int) { assert(n == 1) }\n}",
        "test \"t\" {\n  each case { for i in 0..2 { run case(i) } }\n  case \"one\" (n: Int) { assert(n == 1) }\n}",
        "test \"t\" {\n  each case { let f = fn() { run case(1) }\n f() }\n  case \"one\" (n: Int) { assert(n == 1) }\n}",
        // types that nothing decides
        "trait Make { fn size() -> Int = 1\n fn all() -> List[Self] = Nil\n fn make() -> Option[Self] = None }\nstruct P { x: Int }\nimpl Make for P {}\nimpl Make for Int {}\nfn a() -> Int = P.size() + Int.size()\nfn b() -> Int { let x = P.make()\n let y = Int.all()\n y.len() }\nfn c() { let f = P.make }\nfn d() -> Option[P] = P.make()",
        "fn none[T]() -> Option[T] = None\nfn two[A, B](a: A) -> Option[B] = None\nfn a() -> Int {\n  let x = none()\n  1\n}\nfn b() -> Int {\n  let x = None\n  1\n}\nfn c() -> Int {\n  let f = fn(n: Int) -> Int {\n    let y = []\n    n\n  }\n  f(1)\n}\nfn d() -> Int { match two(1) { Some(_) => 1, None => 2 } }\nfn e() -> Bool = none() == none()\nfn f() -> Int { let g = fn(x) { 1 }\n 2 }\nfn g() -> Int { let h = ?what\n 1 }\nfn h() { let _ = Ok(1) }\nfn i() -> Int = [].len()",
        // constants
        "const A = 1\nconst B = A + 2 * -3\nconst C = [A, B]\nconst D = Some(A)\nstruct P { x: Int }\nconst E = P { x: B }\nconst F = G + 1\nconst G = H\nconst H = F\nconst I = I\nfn f() -> Int = 1\nconst J = f()\nconst K = \"a${A}\"\nconst L = (A, true)\nfn g() -> Int = A + C.len()",
        // type parameters
        "fn id[T](x: T) -> T = x\nfn pair[A, B](a: A, b: B) -> (A, B) = (a, b)\nfn swap[A, B](p: (A, B)) -> (B, A) = pair(p.1, p.0)\nfn first[T](xs: List[T]) -> Option[T] = match xs { Cons(x, _) => Some(x), Nil => None }\nfn each[T, U](xs: List[T], f: fn(T) -> U) -> List[U] = xs.map(f)\nstruct Box[T] { v: T }\nimpl[T] Box[T] { fn get(self) -> T = self.v\n fn put(self, v: T) -> Box[T] = Box { v: v } }\nfn bad[T](x: T) -> Int = x\nfn worse[T, U](x: T) -> U = x",
        "fn sum[T: Add](a: T, b: T) -> T = a + b\nfn neg[T: Neg](a: T) -> T = -a\nfn less[T: Ord](a: T, b: T) -> Bool = a < b\nfn same[T: Eq](a: T, b: T) -> Bool = a == b && !(a != b)\nfn text[T: Show](a: T) -> String = \"${a}\" + a.to_string()\nfn a[T](x: T, y: T) -> T = x + y\nfn b[T](x: T) -> T = -x\nfn c[T](x: T, y: T) -> Bool = x < y\nfn d[T](x: T, y: T) -> Bool = x == y\nfn e[T](x: T) -> String = \"${x}\"\nfn f[T](x: T) -> String = x.to_string()\nfn g[T](x: T) -> Int = x.nope()\nstruct P { x: Int }\nfn h(p: P) -> P = -p",
        "trait Make { fn make(n: Int) -> Self\n fn size(self) -> Int\n fn twice(self) -> Int = self.size() * 2 }\nimpl Make for Int { fn make(n: Int) -> Int = n\n fn size(self) -> Int = self }\nfn a[T: Make](n: Int) -> T = T.make(n)\nfn b[T: Make](x: T) -> Int = x.size() + x.twice()\nfn c[T](x: T) -> Int = x.size()\nfn d[T](n: Int) -> T = T.make(n)\nfn e[T](n: Int) -> T = T.nope(n)\nfn f[T: Make](xs: List[Int]) -> List[T] = xs.map(T.make)\nfn g[T: Make](x: T) -> Int = b(x)\nfn h[T](x: T) -> Int = b(x)\nfn i() -> Int = b(Int.make(3))",
        "trait Into2[P] { fn into2(self) -> P }\nimpl Into2[String] for Int { fn into2(self) -> String = \"i\" }\nimpl[T: Into2[P], P] Into2[List[P]] for List[T] { fn into2(self) -> List[P] = self.map(fn(x) { x.into2() }) }\nfn a[H: Into2[P], P](x: H) -> P = x.into2()\nfn b[H: Into2[Int]](x: H) -> Int = x.into2() + 1\nfn c(n: Int) -> String = a(n)\nfn d[H](x: H) -> Int = a(x)\nfn e[H: Into2[Int] + Into2[String]](x: H) -> Int = x.into2()",
        // bounds that decide one another, the last one first
        "struct Box[T] { v: T }\nstruct Never {}\nstruct Maybe {}\ntrait Nul[V, B, A] {}\nimpl[N] Nul[String, N, N] for String {}\nimpl[V, N] Nul[V, N, Maybe] for Option[V] {}\ntrait Done[R, Out] { fn out(_n: Option[Self], r: R) -> Out }\nimpl[R] Done[R, R] for Never { fn out(_n: Option[Never], r: R) -> R = r }\nimpl[R] Done[R, Option[R]] for Maybe { fn out(_n: Option[Maybe], r: R) -> Option[R] = Some(r) }\ntrait Arg[T] { fn arg(self) -> String }\nimpl[T] Arg[T] for Box[T] { fn arg(self) -> String = \"x\" }\nfn open[T](b: Box[T]) -> T = b.v\nfn low[Out, N: Done[String, Out], V: Nul[String, Never, N], A: Arg[V]](a: A) -> Box[Out] {\n  let n: Option[N] = None\n  Box { v: N.out(n, a.arg()) }\n}\npub fn main() with Stdio {\n  let s = Box { v: \"s\" }\n  let n: Box[Option[String]] = Box { v: None }\n  print(open(low(s)))\n  print(open(low(n)).unwrap_or(\"none\"))\n}\n",
        // what an impl asks of its own type parameters, at the call
        "trait Arg[T] { fn arg(self) -> String }\nimpl Arg[Int] for Int { fn arg(self) -> String = \"${self}\" }\ntrait RoundArgs[R] { fn round_args(self) -> String }\nimpl[A: Arg[X], X, B: Arg[Int]] RoundArgs[A] for (A, B) {\n  fn round_args(self) -> String = self.0.arg() + \",\" + self.1.arg()\n}\nfn round[A: RoundArgs[R], R](a: A) -> String = a.round_args()\ntrait Name { fn name(self) -> String }\nimpl Name for Int { fn name(self) -> String = \"int\" }\nimpl[T: Name] Name for List[T] {\n  fn name(self) -> String = self.map(fn(x: T) -> String { x.name() }).join(\" \")\n}\nfn named[T: Name](x: T) -> String = x.name()\nstruct Box[T] { v: T }\ntrait Make[R] { fn make() -> R }\ntrait Text[N] { fn text(self) -> String }\nimpl[N] Text[N] for String { fn text(self) -> String = self }\nfn low[A: Text[N], N: Make[Out], Out](_a: A) -> Box[Out] = Box { v: N.make() }\nfn f() -> String = round((1, 2)) + named(Cons(Cons(3, Nil), Nil))",
        "trait Arg[T] { fn arg(self) -> String }\nimpl Arg[Int] for Int { fn arg(self) -> String = \"${self}\" }\ntrait RoundArgs[R] { fn round_args(self) -> String }\nimpl[A: Arg[X], X, B: Arg[Int]] RoundArgs[A] for (A, B) {\n  fn round_args(self) -> String = self.0.arg() + \",\" + self.1.arg()\n}\nfn round[A: RoundArgs[R], R](a: A) -> String = a.round_args()\ntrait Name { fn name(self) -> String }\nimpl Name for Int { fn name(self) -> String = \"int\" }\nimpl[T: Name] Name for List[T] {\n  fn name(self) -> String = self.map(fn(x: T) -> String { x.name() }).join(\" \")\n}\nfn named[T: Name](x: T) -> String = x.name()\nstruct Box[T] { v: T }\ntrait Make[R] { fn make() -> R }\ntrait Text[N] { fn text(self) -> String }\nimpl[N] Text[N] for String { fn text(self) -> String = self }\nfn low[A: Text[N], N: Make[Out], Out](_a: A) -> Box[Out] = Box { v: N.make() }\nfn f() -> String = round((1, \"2\"))",
        "trait Arg[T] { fn arg(self) -> String }\nimpl Arg[Int] for Int { fn arg(self) -> String = \"${self}\" }\ntrait RoundArgs[R] { fn round_args(self) -> String }\nimpl[A: Arg[X], X, B: Arg[Int]] RoundArgs[A] for (A, B) {\n  fn round_args(self) -> String = self.0.arg() + \",\" + self.1.arg()\n}\nfn round[A: RoundArgs[R], R](a: A) -> String = a.round_args()\ntrait Name { fn name(self) -> String }\nimpl Name for Int { fn name(self) -> String = \"int\" }\nimpl[T: Name] Name for List[T] {\n  fn name(self) -> String = self.map(fn(x: T) -> String { x.name() }).join(\" \")\n}\nfn named[T: Name](x: T) -> String = x.name()\nstruct Box[T] { v: T }\ntrait Make[R] { fn make() -> R }\ntrait Text[N] { fn text(self) -> String }\nimpl[N] Text[N] for String { fn text(self) -> String = self }\nfn low[A: Text[N], N: Make[Out], Out](_a: A) -> Box[Out] = Box { v: N.make() }\nfn f() -> String = named(Cons(Cons(\"a\", Nil), Nil))",
        "trait Arg[T] { fn arg(self) -> String }\nimpl Arg[Int] for Int { fn arg(self) -> String = \"${self}\" }\ntrait RoundArgs[R] { fn round_args(self) -> String }\nimpl[A: Arg[X], X, B: Arg[Int]] RoundArgs[A] for (A, B) {\n  fn round_args(self) -> String = self.0.arg() + \",\" + self.1.arg()\n}\nfn round[A: RoundArgs[R], R](a: A) -> String = a.round_args()\ntrait Name { fn name(self) -> String }\nimpl Name for Int { fn name(self) -> String = \"int\" }\nimpl[T: Name] Name for List[T] {\n  fn name(self) -> String = self.map(fn(x: T) -> String { x.name() }).join(\" \")\n}\nfn named[T: Name](x: T) -> String = x.name()\nstruct Box[T] { v: T }\ntrait Make[R] { fn make() -> R }\ntrait Text[N] { fn text(self) -> String }\nimpl[N] Text[N] for String { fn text(self) -> String = self }\nfn low[A: Text[N], N: Make[Out], Out](_a: A) -> Box[Out] = Box { v: N.make() }\nfn f[T](x: T) -> String = named(Cons(x, Nil))",
        "trait Arg[T] { fn arg(self) -> String }\nimpl Arg[Int] for Int { fn arg(self) -> String = \"${self}\" }\ntrait RoundArgs[R] { fn round_args(self) -> String }\nimpl[A: Arg[X], X, B: Arg[Int]] RoundArgs[A] for (A, B) {\n  fn round_args(self) -> String = self.0.arg() + \",\" + self.1.arg()\n}\nfn round[A: RoundArgs[R], R](a: A) -> String = a.round_args()\ntrait Name { fn name(self) -> String }\nimpl Name for Int { fn name(self) -> String = \"int\" }\nimpl[T: Name] Name for List[T] {\n  fn name(self) -> String = self.map(fn(x: T) -> String { x.name() }).join(\" \")\n}\nfn named[T: Name](x: T) -> String = x.name()\nstruct Box[T] { v: T }\ntrait Make[R] { fn make() -> R }\ntrait Text[N] { fn text(self) -> String }\nimpl[N] Text[N] for String { fn text(self) -> String = self }\nfn low[A: Text[N], N: Make[Out], Out](_a: A) -> Box[Out] = Box { v: N.make() }\nfn f() { let x = low(1) }",
        // a type argument that only the impl's bound says
        "struct Box[T] { value: T }\ntrait Item[R] { fn item(self) -> R }\nimpl Item[String] for Int { fn item(self) -> String = \"n${self}\" }\ntrait Args[R] { fn args(self) -> R }\nimpl[T: Item[R], R] Args[R] for Box[T] { fn args(self) -> R = self.value.item() }\nfn round[X: Args[R], R](x: X) -> Option[R] = Some(x.args())\nfn f() -> Bool { let a = round(Box { value: 1 })\n a.is_none() }",
        // a type argument that a bound decides once a literal's type is
        // known, kept for the instance
        "trait Arg[T] { fn arg(self) -> Int }\nimpl Arg[Float] for Float { fn arg(self) -> Int = 1 }\nimpl Arg[Int] for Int { fn arg(self) -> Int = 2 }\nfn pick[A: Arg[V], V](a: A) -> Int = a.arg()\nfn f() -> Int = pick(0.5) + pick(1.5 + 1.0)",
        // methods that the compiler or a bound has, as values
        "fn a(xs: List[String]) -> List[String] = xs.map(String.trim)\nfn b(xs: List[Int]) -> List[String] = xs.map(Int.to_string)\nfn c() -> fn(Array[Int], Int) -> Array[Int] = Array.push\nfn d(xs: List[Array[Int]]) -> List[Int] = xs.map(Array.len)\nfn e() -> Int { let f = Array.len\n f([1]) }\nfn f(xs: List[Int]) -> List[Int] = xs.map(Int.nope)\nfn g() -> Int { let f = Int.nope\n f(1) }\nfn h(xs: List[Option[Int]]) -> List[Bool] = xs.map(Option.is_some)\nfn i() -> String { let f = String.split\n f(\"a b\", \" \").at(0) }\ntrait Size { fn size(self) -> Int }\nfn j[T: Size](xs: List[T]) -> List[Int] = xs.map(T.size)\nfn k[T: Size](x: T) -> Int { let f = T.size\n f(x) }\nfn l[T](xs: List[T]) -> List[Int] = xs.map(T.size)",
        // methods and tests
        "struct P { x: Int }\nimpl P { fn me(self) -> P = self\n fn one() -> Int = 1 }",
        "test \"a\" { let x = 1 }",
        "test \"a\" { 1 }",
        "fn gen_input(n: Int) -> Int = n\ntest \"a\" for x: Int { assert(gen_input(x) == x) }\ntest \"b\" {\n  each case { run case() }\n  case \"c\" for x: Int { assert(gen_input(x) == x) }\n}",
        // not done yet
        "fn f(xs: List[Int]) -> Int = xs.len()",
        // a mocked function's body is its guard
        MOCKED,
    ];
    let (diffs, same, waiting) =
        with_case_files("bodies", &cases, |files| compare_bodies(files, "bodies"));
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    assert_eq!(waiting.values().sum::<usize>(), 0, "{same}: {waiting:#?}");
}

/// What `selfhost/wasm` prints with `args`.
fn wasm_text(args: &[&str]) -> String {
    printed("selfhost/wasm", args)
}

/// What the package at `path` prints with `args`.
fn printed(path: &str, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["run", path, "--"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// The bytes of a module or a function that `selfhost/codegen` printed, as
/// hex digits.
fn bytes_of(digits: &str) -> Vec<u8> {
    ayu::selfhost::bytes_of(digits.trim()).unwrap()
}

/// The bytes that `selfhost/wasm` printed, as their numbers.
fn numbers_of(numbers: &str) -> Vec<u8> {
    let byte = |n: &str| n.parse().unwrap();
    numbers.split_whitespace().map(byte).collect()
}

/// Each instruction that `selfhost/wasm` writes is the one of its name, and
/// is as long as what it writes.
#[test]
fn wasm_instructions_agree() {
    let text = wasm_text(&[]);
    let mut wrong = Vec::new();
    for line in text.lines() {
        let (name, numbers) = line.split_once('\t').unwrap();
        let bytes = numbers_of(numbers);
        let mut reader = wasmparser::OperatorsReader::new(wasmparser::BinaryReader::new(&bytes, 0));
        let got = format!("{:?}", reader.read().unwrap());
        let read: String = got
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        if read.to_lowercase() != name.replace('_', "")
            || reader.original_position() != bytes.len() as u64
        {
            wrong.push(format!("{name}: {got}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(text.lines().count() >= 210);
}

/// A module of `selfhost/wasm` is a valid one, with what was put in it.
#[test]
fn wasm_modules_are_valid() {
    let bytes = numbers_of(&wasm_text(&["small"]));
    wasmparser::Validator::new().validate_all(&bytes).unwrap();
    let mut exports = Vec::new();
    for part in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::ExportSection(s) = part.unwrap() {
            exports.extend(s.into_iter().map(|e| e.unwrap().name.to_string()));
        }
    }
    assert_eq!(exports, ["twice", "memory"]);
}

/// A function's locals and instructions, one a line. How a load or a store
/// is said to be aligned is left out: it is a hint, which changes nothing.
fn instructions(bytes: &[u8]) -> Vec<String> {
    let body = wasmparser::FunctionBody::new(wasmparser::BinaryReader::new(bytes, 0));
    let locals = body.get_locals_reader().unwrap().into_iter();
    let mut lines: Vec<String> = locals.map(|l| format!("{:?}", l.unwrap())).collect();
    for op in body.get_operators_reader().unwrap() {
        let shown = format!("{:?}", op.unwrap());
        lines.push(match shown.split_once("{ align: ") {
            Some((before, after)) => format!("{before}{{{}", after.split_once(',').unwrap().1),
            None => shown,
        });
    }
    lines
}

/// The functions that every program's code calls are the Rust compiler's,
/// instruction for instruction.
#[test]
fn runtime_functions_agree() {
    let text = printed("selfhost/codegen", &[]);
    let ours = ayu::codegen::runtime_functions();
    assert_eq!(text.lines().count(), ours.len());
    let mut differ = Vec::new();
    for (line, (name, bytes)) in text.lines().zip(&ours) {
        let (theirs, numbers) = line.split_once('\t').unwrap();
        assert_eq!(theirs, *name);
        let (got, want) = (instructions(&bytes_of(numbers)), instructions(bytes));
        if got != want {
            let at = got.iter().zip(&want).take_while(|(a, b)| a == b).count();
            differ.push(format!("{name}: {:?}, not {:?}", got.get(at), want.get(at)));
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

/// What running `main` of `wasm` with `n` prints, and how it ends.
fn outcome(wasm: &[u8], name: &str, n: i64) -> String {
    match ayu::runtime::run(wasm, name, &[n], false) {
        Ok((value, host)) => format!("{value:?} {:?}", host.output),
        // Where it stopped, and why.
        Err(e) => e.to_string(),
    }
}

/// The functions that a module exports, in order of their names.
fn exported(module: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(module) {
        if let wasmparser::Payload::ExportSection(exports) = payload.unwrap() {
            names.extend(
                exports
                    .into_iter()
                    .map(|e| e.unwrap())
                    .filter(|e| e.kind == wasmparser::ExternalKind::Func)
                    .map(|e| e.name.to_string()),
            );
        }
    }
    names.sort();
    names
}

/// The modules that `selfhost/codegen` makes are valid, and do what the Rust
/// compiler's do: each case's `run` gives the same and prints the same, or
/// stops for both.
#[test]
fn generated_modules_agree() {
    let cases = [
        // Small structs in an `Option` or a `Result`, returned as their fields.
        "struct Read {\n  value: String\n  next: Int\n}\n\nstruct Wrong {\n  at: Int\n  what: String\n}\n\nstruct Name {\n  text: String\n}\n\nstruct Three {\n  a: Int\n  b: String\n  c: Int\n}\n\n// As its fields, from an object that only this has or another has too, and\n// from a call.\nfn word(s: String, i: Int, kept: Read) -> Result[Read, Wrong] {\n  if i < 0 {\n    return Err(Wrong { at: i, what: \"before ${s}\" })\n  }\n  if i == 0 {\n    return Ok(kept)\n  }\n  if i > s.len() {\n    let w = Wrong { at: i, what: s + \"!\" }\n    return Err(w)\n  }\n  let r = Read { value: s.substring(0, i), next: i + 1 }\n  Ok(r)\n}\n\nfn again(s: String, i: Int, kept: Read) -> Result[Read, Wrong] {\n  let Read { value, next } = word(s, i, kept)?\n  if next == 4 {\n    return word(value, 1, kept)\n  }\n  Ok(Read { value: value + \"+\", next: next * 2 })\n}\n\nfn named(s: String) -> Result[Int, Name] = if s.len() > 3 { Err(Name { text: \"long ${s}\" }) } else { Ok(s.len()) }\n\nfn first(xs: List[Read]) -> Option[Read] = match xs {\n  Cons(x, _) => Some(x),\n  Nil => None,\n}\n\nfn large(n: Int) -> Option[Three] = if n > 2 { Some(Three { a: n, b: \"${n}\", c: n * n }) } else { None }\n\nfn pair(n: Int) -> Option[(Int, String)] = if n % 2 == 0 { Some((n, \"even ${n}\")) } else { None }\n\nfn shown(r: Result[Read, Wrong]) -> String = match r {\n  Ok(Read { value, next }) => \"${value} ${next}\",\n  Err(Wrong { at, what }) => \"wrong ${at} ${what}\",\n}\n\npub fn run(n: Int) -> Int with Stdio {\n  let kept = Read { value: \"kept ${n}\", next: n }\n  var sum = 0\n  for i in -1..9 {\n    print(shown(again(\"abcdef\", i, kept)))\n    match word(\"xyz\", i, kept) {\n      Ok(Read { value: _, next }) => sum = sum + next,\n      Err(Wrong { at: _, what }) => print(what),\n    }\n    let whole = match again(\"stuvw\", i, kept) {\n      Ok(r) => r,\n      Err(_) => kept,\n    }\n    let other = match word(\"pqr\", i, whole) {\n      Err(w) => \"${w.at}${w.what}\",\n      _ => whole.value,\n    }\n    print(\"${whole.value} ${whole.next} ${other}\")\n    match (pair(i), large(i)) {\n      (Some((a, b)), Some(t)) => print(\"${a} ${b} ${t.b} ${t.c}\"),\n      (Some(p), None) => print(p.1),\n      _ => {},\n    }\n    match pair(i) {\n      Some((_, b)) => sum = sum + b.len(),\n      None => {},\n    }\n    match named(\"s\".repeat(i.max(0))) {\n      Ok(k) => sum = sum * 3 + k,\n      Err(Name { text }) => print(text),\n    }\n    match first(if i % 3 == 0 { Nil } else { Cons(whole, Nil) }) {\n      Some(r) => sum = sum + r.next,\n      None => {},\n    }\n  }\n  print(\"${kept.value} ${kept.next}\")\n  sum\n}",
        // Tests, which a program that is built to run does not have.
        "fn only_tested(n: Int) -> Int = n * 3\n\nfn used(n: Int) -> Int = n + 1\n\npub fn run(n: Int) -> Int = used(n)\n\ntest \"a plain one\" {\n  assert_eq(only_tested(2), 6)\n}\n\ntest \"with cases\" {\n  each case {\n    let m = 2\n    run case(m)\n  }\n  case \"two\" (m: Int) {\n    assert_eq(used(1), 2)\n  }\n}",
        // `+`, `-` and `*` with a number on either side.
        "fn step(a: Int) -> Int = a * 3 + 1\n\nfn small(a: Int) -> Int = 7 - a + (-5 - a) + (a + -2)\n\nfn all(a: Int) -> Int = a * 5 + a * 9 + a * 17 + a * -6 + 4 * a + a * 0 + a * 1 + a * -1\n\npub fn run(n: Int) -> Int {\n  var sum = 0\n  for i in n - 40..n + 40 {\n    sum = sum + step(i) + small(i) * all(i) % 1000\n  }\n  3074457345618258602 * 3 - (sum + n) * 0 + sum\n}",
        // The same past the ends of an Int, which stop the program.
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  m * 3 / 3 + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  m * -3 / 3 + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  least * -1 + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  5 - least + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  -2 - least + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  -1 - m + least + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  (m - 4) * 2 / 2 + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  least + -1 + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  m - -1 + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  -1 + least + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  3074457345618258603 * k + k\n}",
        "pub fn run(n: Int) -> Int {\n  let m = 9223372036854775807 - n + n\n  let least = -m - 1\n  let k = n - n + 3\n  -3074457345618258603 * k + k\n}",
        // Structs built in the memory of one that ends, alone or held elsewhere.
        "struct Box {\n  names: Array[String]\n  tag: String\n  n: Int\n  next: Option[Int]\n}\n\nfn grown(b: Box, name: String) -> Box {\n  var names = b.names\n  let n = b.n\n  names = names.push(\"${name}${n}\")\n  if n % 3 == 0 {\n    return Box { names: names, tag: name, n: n + 1, next: Some(n) }\n  }\n  Box { names: names, tag: \"t${n}\", n: n + 1, next: None }\n}\n\nfn pair(b: Box) -> (Box, Box) {\n  let names = b.names\n  let n = b.n\n  (Box { names: names, tag: \"a\", n: n, next: None }, Box { names: names, tag: \"b${n}\", n: n + 1, next: Some(n) })\n}\n\nfn shown(b: Box) -> String = \"${b.names.join(\",\")} ${b.tag} ${b.n} ${b.next.unwrap_or(-1)}\"\n\npub fn run(n: Int) -> Int with Stdio {\n  var b = Box { names: [\"first\"], tag: \"start\", n: 0, next: None }\n  var old: List[Box] = Nil\n  for i in 0..n + 9 {\n    if i % 4 == 1 {\n      old = Cons(b, old)\n    }\n    b = grown(b, \"w${i}\")\n  }\n  let (x, y) = pair(b)\n  print(shown(x))\n  print(shown(y))\n  for o in old {\n    print(shown(o))\n  }\n  x.n + y.n\n}",
        // Strings with room for all their parts, read before they are added.
        "struct Item {\n  name: String\n  at: Int\n  of: (String, Int)\n}\n\nfn line(a: String, b: String, n: Int) -> String = \"${a}, ${b}: ${n}\"\n\nfn twice(a: String, n: Int) -> String = \"${a}${a}${n}${n}\"\n\nfn field(x: Item) -> String = \"${x.name}@${x.at} of ${x.of.0} ${x.of.1} with a longer literal at the end of it\"\n\nfn number(a: String) -> String = \"${a}${12}${-7}${a}\"\n\nfn unsized(a: String, n: Int) -> String = \"${a}-${n * 2}-${a.len()}-${a}\"\n\nfn gone(a: String, b: String) -> String {\n  let c = a\n  \"<${c}${b}>\"\n}\n\npub fn run(n: Int) -> Int {\n  let least = -9223372036854775807 - 1\n  var all = \"\"\n  for i in [n, 0, 9, 10, -1, -10, 99, 100, least, 9223372036854775807] {\n    let name = \"${i}\"\n    all = \"${all}\\n${line(name, \"\", i)}\"\n    all = \"${all}\\n${twice(\"é\", i)} ${field(Item { name: name, at: i, of: (\"x${i}\", i) })}\"\n    all = \"${all}\\n${number(name)} ${unsized(name, i % 1000)} ${gone(name, all.trim())}\".trim()\n    if all.len() > 2000 {\n      all = \"\"\n    }\n  }\n  all.len() + all.to_bytes().fold(0, fn(sum: Int, b: Int) -> Int { (sum * 31 + b) % 1000003 })\n}",
        // Every shape of object freed, as the only reference and as one of two.
        "enum Shape {\n  Nothing\n  Number(Int)\n  Text(String)\n  Many(Array[String])\n  Both(String, Array[Int])\n  Pair(Shape, Shape)\n  Then(String, Shape)\n}\nenum Back { End, Link(Back, String) }\n\nstruct Held { name: String, shape: Shape, n: Int }\n\nfn long(tag: String, i: Int) -> String = \"${tag}-${i}-0123456789012345678901234567890123456789\"\n\nfn shape(kind: Int, i: Int) -> Shape = match kind {\n  0 => Nothing\n  1 => Number(i)\n  2 => Text(long(\"text\", i))\n  3 => Many([long(\"a\", i), long(\"b\", i), \"a literal\"])\n  4 => Both(long(\"both\", i), [i, i + 1, i + 2])\n  5 => Pair(Text(long(\"left\", i)), Many([long(\"right\", i)]))\n  6 => Then(long(\"then\", i), Then(\"a literal\", Text(long(\"end\", i))))\n  _ => Text(\"a literal\")\n}\n\nfn size(s: Shape) -> Int = match s {\n  Nothing => 1\n  Number(_) => 2\n  Text(t) => t.len()\n  Many(xs) => xs.fold(0, fn(n, x) { n + x.len() })\n  Both(t, xs) => t.len() + xs.len()\n  Pair(a, b) => size(a) + size(b)\n  Then(t, s) => t.len() + size(s)\n}\nfn variants(n: Int) -> Int {\n  var sum = 0\n  for i in 0..n {\n    for kind in 0..8 {\n      sum = sum + size(shape(kind, i % 10))\n      let kept = shape(kind, i % 10)\n      let held = Held { name: long(\"held\", i % 10), shape: kept, n: i }\n      sum = sum + size(held.shape) + held.name.len()\n      let again = [held, Held { name: \"a literal\", shape: kept, n: 0 }]\n      sum = sum + again.fold(0, fn(n, h) { n + size(h.shape) })\n      sum = sum + size(kept)\n    }\n  }\n  sum\n}\n\nfn expected_of(kind: Int) -> Int = size(shape(kind, 0))\n\nfn expected(n: Int) -> Int {\n  var one = 0\n  for kind in 0..8 {\n    one = one + 5 * expected_of(kind) + long(\"held\", 0).len()\n  }\n  one * n\n}\n\nfn chain(n: Int) -> Shape {\n  var s = Text(\"the end\")\n  for i in 0..n {\n    s = Then(\"x\", s)\n  }\n  s\n}\nfn chains(n: Int) -> Int {\n  let tail = chain(5)\n  var sum = 0\n  for _ in 0..3 {\n    let whole = Then(\"y\", chain(n))\n    let other = Then(\"z\", tail)\n    sum = sum + size(other)\n    sum = sum + match whole {\n      Then(t, _) => t.len()\n      _ => 0\n    }\n  }\n  sum + size(tail)\n}\n\nfn depth(b: Back) -> Int = match b {\n  End => 0\n  Link(rest, t) => depth(rest) + t.len()\n}\n\nfn backs(n: Int) -> Int {\n  var sum = 0\n  for i in 0..n {\n    var b = End\n    for k in 0..10 {\n      b = Link(b, long(\"b\", k))\n    }\n    sum = sum + depth(b)\n  }\n  sum\n}\nenum Word { Empty, Whole(Int), Part(Float), Name(String), List(Array[Word]) }\n\nfn word(kind: Int, i: Int) -> Word = match kind {\n  0 => Empty\n  1 => Whole(i)\n  2 => Whole(4611686018427387904 + i)\n  3 => Part(0.5)\n  4 => Name(long(\"word\", i))\n  5 => Name(\"a literal\")\n  _ => List([Whole(i), Part(1.5), Name(long(\"in\", i)), List([Empty, Name(long(\"deep\", i))])])\n}\n\nfn width(w: Word) -> Int = match w {\n  Empty => 1\n  Whole(_) => 2\n  Part(_) => 3\n  Name(t) => t.len()\n  List(xs) => xs.fold(0, fn(n, x) { n + width(x) })\n}\n\nfn words(n: Int) -> Int {\n  var sum = 0\n  for i in 0..n {\n    for kind in 0..7 {\n      let w = word(kind, i % 10)\n      let twice = [w, List([w, w])]\n      sum = sum + twice.fold(0, fn(n, x) { n + width(x) }) + width(w)\n    }\n  }\n  sum\n}\nfn shared(n: Int) -> Int {\n  let name = long(\"name\", 7)\n  var sum = 0\n  for i in 0..n {\n    let rows = [0, 1, 2, 3].map(fn(k) { Held { name: name, shape: Text(name), n: k } })\n    sum = sum + rows.fold(0, fn(n, h) { n + h.name.len() + size(h.shape) })\n  }\n  sum + name.len()\n}\n\npub fn run(n: Int) -> Int = (variants(n) - expected(n)) * 1000 + chains(n * 50) + backs(n) + words(n) + shared(n)",
        // A number between two others, at their ends and at those of an Int.
        "fn digit(c: Int) -> Bool = c >= 48 && c <= 57\n\nfn turned(c: Int) -> Bool = 57 >= c && 48 <= c\n\nfn open(c: Int) -> Bool = c > -4 && c < 3\n\nfn least(c: Int) -> Bool = c >= -9223372036854775807 - 1 && c <= -9223372036854775807\n\nfn wide(c: Int) -> Bool = c > -9223372036854775807 && c < 9223372036854775807\n\nfn none(c: Int) -> Bool = c >= 5 && c <= 4\n\nfn two(a: Int, b: Int) -> Bool = a >= 0 && b <= 9\n\npub fn run(n: Int) -> Int with Stdio {\n  let least_int = -9223372036854775807 - 1\n  let at = [n, -5, -4, -3, -1, 0, 2, 3, 4, 5, 9, 10, 47, 48, 57, 58, least_int, least_int + 1, 9223372036854775806, 9223372036854775807]\n  for c in at {\n    print(\"${c} ${digit(c)} ${turned(c)} ${open(c)} ${least(c)} ${wide(c)} ${none(c)} ${two(c, n)}\")\n  }\n  n\n}",
        // Float literals: the largest, the smallest, and ones that round.
        "fn half(x: Float32) -> Float32 = x * 0.5\n\nfn near(x: Float) -> String = match x {\n  y if y < 0.1 => \"below\",\n  y if y <= 1.0e3 => \"${y}\",\n  _ => \"above\",\n}\n\npub fn run(n: Int) -> Int with Stdio {\n  let xs = [0.0, 1.0, 0.1, 0.3, 1.5, 2.5e-3, 123456.789, 1_000.25, 9007199254740993.0, 1.7976931348623157e308, 2.2250738585072014e-308, 2.225073858507201e-308, 5e-324, 2e-324, 1e-400, -0.0, -1.25]\n  print(xs.map(fn(x: Float) -> String { \"${x}\" }).join(\" \"))\n  let ys: Array[Float32] = [0.0, 1.0, 0.1, 0.3, 16777217.0, 3.4028235e38, 1.1754944e-38, 1e-45, 1e-46, -2.75]\n  print(ys.map(fn(y: Float32) -> String { \"${half(y)} ${y}\" }).join(\" \"))\n  print([0.05, 0.1, 999.5, 1000.0, 1000.5].map(near).join(\" \"))\n  let sum = xs.fold(n.to_float(), fn(all: Float, x: Float) -> Float { if x < 1.0e300 { all + x / 4.0 } else { all } })\n  sum.to_int()\n}",
        // Whether an index is inside an array, which is one comparison.
        "fn at(b: Array[Int], i: Int) -> Int = if 0 <= i && i < b.len() { b.at(i) } else { -1 }\n\nfn turned(b: Array[Int], i: Int) -> Int = if i >= 0 && b.len() > i { b.at(i) } else { -2 }\n\nfn out(b: Array[Int], i: Int) -> Int = if i < 0 || i >= b.len() { -3 } else { b.at(i) }\n\nfn out_turned(b: Array[Int], i: Int) -> Int = if 0 > i || b.len() <= i { -4 } else { b.at(i) }\n\n// Not that test: another variable, another bound.\nfn other(b: Array[Int], i: Int, j: Int) -> Int = if 0 <= i && j < b.len() || i < 0 && j >= b.len() { i + j } else { -5 }\n\nfn near(b: Array[Int], i: Int) -> Bool = 0 < i && i < b.len() || 0 <= i && i <= b.len()\n\npub fn run(n: Int) -> Int with Stdio {\n  let b = Array.filled(n, 0).enumerate().map(fn(x: (Int, Int)) -> Int { x.0 * 7 + 1 })\n  let least = -9223372036854775807 - 1\n  for i in [least, -4294967296, -1, 0, 1, n - 1, n, n + 1, 4294967296, 9223372036854775807] {\n    print(\"${at(b, i)} ${turned(b, i)} ${out(b, i)} ${out_turned(b, i)} ${other(b, i, 0)} ${near(b, i)}\")\n  }\n  other(b, -1, n) + other(b, 0, n)\n}",
        // Arms that are looked up: names, numbers near and far, characters.
        "fn word(s: String) -> Int = match s {\n  \"\" => 1,\n  \"a\" => 2,\n  \"b\" => 3,\n  \"ab\" => 4,\n  \"ba\" => 5,\n  \"abc\" => 6,\n  \"abd\" => 7,\n  \"abcd\" => 8,\n  \"abce\" => 9,\n  \"zzzz\" => 10,\n  \"éé\" => 11,\n  \"abcde\" => 12,\n  \"abcdf\" => 13,\n  \"bbcde\" => 14,\n  \"abcdef\" => 15,\n  \"abcdeg\" => 16,\n  \"abcdefg\" => 17,\n  \"abcdefh\" => 18,\n  \"abcdefgh\" => 19,\n  \"abcdefgi\" => 20,\n  \"abcdefghi\" => 21,\n  \"abcdefghj\" => 22,\n  \"abcdefghij\" => 23,\n  \"abcdefghik\" => 24,\n  \"while\" => 25,\n  \"match\" => 26,\n  \"return\" => 27,\n  \"continue\" => 28,\n  \"function\" => 29,\n  \"requires\" => 30,\n  \"ensures\" => 31,\n  \"interface\" => 32,\n  \"implements\" => 33,\n  \"a\" => 34,\n  _ => 0,\n}\n\nfn near(n: Int) -> Int = match n {\n  -5 => 1,\n  -4 => 8,\n  -3 => 15,\n  -2 => 22,\n  -1 => 29,\n  0 => 36,\n  1 => 43,\n  2 => 50,\n  3 => 57,\n  4 => 64,\n  5 => 71,\n  6 => 78,\n  7 => 85,\n  8 => 92,\n  9 => 99,\n  10 => 106,\n  11 => 113,\n  12 => 120,\n  13 => 127,\n  14 => 134,\n  15 => 141,\n  16 => 148,\n  17 => 155,\n  18 => 162,\n  19 => 169,\n  22 => 176,\n  23 => 183,\n  24 => 190,\n  25 => 197,\n  26 => 204,\n  27 => 211,\n  28 => 218,\n  29 => 225,\n  30 => 232,\n  31 => 239,\n  32 => 246,\n  33 => 253,\n  22 => 900,\n  n if n % 2 == 0 => -1,\n  _ => -2,\n}\n\nfn far(n: Int) -> String = match n {\n  -4611686018427387904 => \"0\",\n  -49023 => \"1\",\n  -42184 => \"2\",\n  -23621 => \"3\",\n  12528 => \"4\",\n  72125 => \"5\",\n  161032 => \"6\",\n  285111 => \"7\",\n  450224 => \"8\",\n  662233 => \"9\",\n  927000 => \"10\",\n  1250387 => \"11\",\n  1638256 => \"12\",\n  2096469 => \"13\",\n  2630888 => \"14\",\n  3247375 => \"15\",\n  3951792 => \"16\",\n  4750001 => \"17\",\n  5647864 => \"18\",\n  6651243 => \"19\",\n  7766000 => \"20\",\n  8997997 => \"21\",\n  10353096 => \"22\",\n  11837159 => \"23\",\n  13456048 => \"24\",\n  15215625 => \"25\",\n  17121752 => \"26\",\n  19180291 => \"27\",\n  21397104 => \"28\",\n  23778053 => \"29\",\n  26329000 => \"30\",\n  29055807 => \"31\",\n  31964336 => \"32\",\n  35060449 => \"33\",\n  38350008 => \"34\",\n  41838875 => \"35\",\n  _ => \"none\",\n}\n\nfn letter(c: Char) -> Int = match c {\n  'a' => 1,\n  'b' => 2,\n  'c' => 3,\n  'd' => 4,\n  'e' => 5,\n  'f' => 6,\n  'g' => 7,\n  'h' => 8,\n  'i' => 9,\n  'j' => 10,\n  'k' => 11,\n  'l' => 12,\n  'm' => 13,\n  'n' => 14,\n  'o' => 15,\n  'p' => 16,\n  'q' => 17,\n  'r' => 18,\n  's' => 19,\n  't' => 20,\n  'u' => 21,\n  'v' => 22,\n  'w' => 23,\n  'x' => 24,\n  'y' => 25,\n  'z' => 26,\n  '0' => 27,\n  '1' => 28,\n  '2' => 29,\n  '3' => 30,\n  '4' => 31,\n  '5' => 32,\n  '6' => 33,\n  '7' => 34,\n  '8' => 35,\n  '9' => 36,\n  '+' => 37,\n  '-' => 38,\n  '*' => 39,\n  'é' => 40,\n  _ => 0,\n}\n\nfn all(words: List[String]) -> String = words.map(fn(w: String) -> String { \"${word(w)}\" }).join(\" \")\n\npub fn run(n: Int) -> Int with Stdio {\n  print(all([\"\", \"a\", \"b\", \"ab\", \"ba\", \"abc\", \"abd\", \"abcd\", \"abce\", \"zzzz\", \"éé\", \"abcde\", \"abcdf\", \"bbcde\", \"abcdef\", \"abcdeg\", \"abcdefg\", \"abcdefh\", \"abcdefgh\", \"abcdefgi\", \"abcdefghi\", \"abcdefghj\", \"abcdefghij\", \"abcdefghik\", \"while\", \"match\", \"return\", \"continue\", \"function\", \"requires\", \"ensures\", \"interface\", \"implements\", \"a\"].to_list()))\n  print(all([\"c\", \"aa\", \"abz\", \"abcz\", \"abcdz\", \"abcdez\", \"abcdefz\", \"abcdefgz\", \"abcdefghz\", \"xbcdefghi\", \"abcdefghijklm\"].to_list()))\n  var sum = 0\n  for i in -40..60 {\n    sum = sum * 31 % 1000003 + near(i)\n  }\n  print(\"${sum} ${near(9223372036854775807)} ${near(-9223372036854775807 - 1)} ${near(4294967296)}\")\n  for i in 0..38 {\n    print(far(i * i * i * 977 - 50000) + far(i * i * i * 977 - 49999))\n  }\n  print(far(-4611686018427387904) + far(-9223372036854775807 - 1) + far(9223372036854775807))\n  for c in \"az09+-*é_~\".chars() {\n    sum = sum * 3 + letter(c)\n  }\n  sum + n\n}",
        // Functions of the prelude compiled for the closure they are given.
        "struct Item {\n  name: String\n  cost: Int\n}\n\nfn by_cost(a: Item, b: Item) -> Int = a.cost - b.cost\n\nfn by_size(a: Int, b: Int) -> Int = b - a\n\nfn long(s: String) -> Bool = s.len() > 2\n\n// The closure is only known to be one of two.\nfn either(xs: Array[Int], up: Bool) -> Array[Int] {\n  let f = if up { fn(x: Int) -> Int { x + 1 } } else { fn(x: Int) -> Int { x - 1 } }\n  xs.map(f)\n}\n\nfn twice(xs: Array[Int], k: Int) -> Int {\n  let add = fn(x: Int) -> Int { x * k + 7 }\n  xs.map(add).fold(0, fn(sum: Int, x: Int) -> Int { sum * 3 % 1009 + add(x) }) + xs.filter(fn(x: Int) -> Bool { x % k == 1 }).len()\n}\n\nfn shown(xs: Array[Int]) -> String = xs.map(fn(x: Int) -> String { \"${x}\" }).join(\" \")\n\npub fn run(n: Int) -> Int with Stdio {\n  var xs: Array[Int] = []\n  for i in 0..n {\n    xs = xs.push(i * 37 % 11)\n  }\n  let items = xs.map(fn(x: Int) -> Item { Item { name: \"item ${x}\", cost: x } })\n  let names = items.sort_by(by_cost).map(fn(i: Item) -> String { i.name })\n  print(names.join(\",\"))\n  print(shown(xs.sort_by(by_size)))\n  print(shown(either(xs, true)) + \" / \" + shown(either(xs, false)))\n  let words = [\"a\", \"bcd\", \"ef\", \"ghij\"].to_list()\n  print(words.filter(long).join(\" \") + words.find(long).unwrap_or(\"none\"))\n  let limit = n / 2\n  let costly = items.filter(fn(i: Item) -> Bool { i.cost > limit })\n  print(\"${costly.len()} ${items.fold(0, fn(sum: Int, i: Item) -> Int { sum + i.cost })}\")\n  let nested = xs.to_list().map(fn(x: Int) -> Int { words.fold(x, fn(sum: Int, w: String) -> Int { sum + w.len() * x }) })\n  print(nested.map(fn(x: Int) -> String { \"${x}\" }).join(\" \"))\n  print(shown(xs.map(fn(x: Int) -> Int { 100 / (x - n) })))\n  twice(xs, 3)\n}",
        // Loops over arrays: that push, set, stop early and read past the end.
        "fn upto(n: Int) -> Array[Int] {\n  var out: Array[Int] = []\n  for i in 0..n {\n    out = out.push(i * i)\n  }\n  out\n}\n\n// Pushes in some rounds, and stops early.\nfn some(xs: Array[Int], most: Int) -> Array[Int] {\n  var out: Array[Int] = Array.new()\n  var i = 0\n  while i < xs.len() {\n    if out.len() == most {\n      break\n    }\n    if xs.at(i) % 3 != 1 {\n      out = out.push(xs.at(i) + out.len())\n    }\n    i = i + 1\n  }\n  out\n}\n\nfn found(xs: Array[Int], x: Int) -> (Int, Array[Int]) {\n  var seen: Array[Int] = []\n  for i in 0..xs.len() {\n    seen = seen.push(xs.at(i))\n    if xs.at(i) == x {\n      return (i, seen)\n    }\n  }\n  (-1, seen)\n}\n\n// Sets and pushes, of an array that something else holds too.\nfn both(xs: Array[Int], n: Int) -> Array[Int] {\n  var out = xs\n  var i = 0\n  while i <= n {\n    out = out.push(out.len() + i)\n    out = out.set(i, out.at(i + 1) + 1)\n    i = i + 1\n  }\n  out\n}\n\nfn words(n: Int) -> Array[String] {\n  var out = Array.filled(3, \"-\")\n  for i in 0..n {\n    for j in 0..3 {\n      out = out.set(j, out.at(j) + \"${i}\")\n    }\n    out = out.push(\"${out.len()}\")\n  }\n  out\n}\n\nfn window(xs: Array[Int], from: Int, n: Int) -> Int {\n  var sum = 0\n  for j in 0..n {\n    sum = sum * 3 + xs.at(from + j) - xs.at(j)\n  }\n  sum\n}\n\nfn shown(xs: Array[Int]) -> String = xs.map(fn(x: Int) -> String { \"${x}\" }).join(\" \")\n\npub fn run(n: Int) -> Int with Stdio {\n  let xs = upto(n * 3)\n  let kept = [7, 8, 9]\n  print(shown(xs))\n  print(shown(some(xs, 5)))\n  print(shown(found(xs, 16).1))\n  print(shown(both(kept, n)) + \" / \" + shown(kept))\n  print(words(n).join(\",\"))\n  found(xs, 25).0 * 100 + window(xs, n, 4)\n}",
        // Small functions that give an `Option` or a `Result`, in place of
        // their calls: taken apart at once, kept, given on and early out.
        "enum Shape {\n  Dot\n  Box(Int, String)\n}\n\nfn digit(d: Int) -> Result[Int, String] = if d >= 0 && d <= 9 { Ok(d) } else { Err(\"not a digit: ${d}\") }\n\nfn pair(a: Int, b: Int) -> Result[Int, String] {\n  let x = digit(a)?\n  let y = digit(b).note(t\"the second of ${a}\")?\n  Ok(x * 10 + y)\n}\n\nfn first(xs: Array[String], from: Int) -> Option[String] {\n  if from >= xs.len() {\n    return None\n  }\n  let x = xs.at(from)\n  if x.len() > 2 { Some(x) } else { first(xs, from + 1) }\n}\n\nfn named(xs: Array[String], n: Int) -> Option[Shape] = match first(xs, n % 4) {\n  Some(s) => Some(Box(n, s + \"!\")),\n  None => if n > 7 { Some(Dot) } else { None },\n}\n\nfn area(s: Shape) -> Int = match s {\n  Dot => 1,\n  Box(n, t) => n * t.len(),\n}\n\npub fn run(n: Int) -> Int with Stdio {\n  let xs = [\"a\", \"bcd\", \"ef\", \"g${n}h\"]\n  var sum = 0\n  for i in 0..n * 3 {\n    sum = sum + match pair(i % 12, i / 2) {\n      Ok(v) => v,\n      Err(e) => e.len(),\n    }\n    match named(xs, i) {\n      Some(s) => sum = sum + area(s),\n      _ => sum = sum - 1,\n    }\n    let kept = pair(i, i)\n    let last = xs\n    sum = sum + kept.unwrap_or(5) + named(last, i).map(area).unwrap_or(0)\n  }\n  match pair(n, n * 4) {\n    Ok(v) => print(\"${v}\"),\n    Err(e) => print(e),\n  }\n  sum\n}",
        // Numbers, and every way that arithmetic stops.
        "pub fn run(n: Int) -> Int {\n  var sum = 0\n  var i = 0\n  while i < 10 {\n    i = i + 1\n    if i % 2 == 0 {\n      continue\n    }\n    sum = sum + i * n - i / 3\n  }\n  sum\n}",
        "pub fn run(n: Int) -> Int = 100 / (n - 3) + 100 % (n - 5)",
        "pub fn run(n: Int) -> Int = n * 1000000000000 * 10000000 + 1.shift_left(n * 9)",
        "pub fn run(n: Int) -> Int = -(-9223372036854775807 - n)",
        "pub fn run(n: Int) -> Int = 9223372036854775800 + n * n",
        // Strings: made, compared, taken apart.
        "fn word(n: Int) -> String = match n {\n  0 => \"zero\",\n  1 => \"one and more\",\n  _ => \"n${n}\",\n}\n\npub fn run(n: Int) -> Int with Stdio {\n  var text = \"\"\n  for i in 0..n {\n    text = text + word(i) + \",\" + \"${i == 2}\"\n  }\n  print(text)\n  print(text.split(\",\").map(fn(s: String) -> String { s.trim() }).join(\"|\"))\n  match text.find(\"one\") {\n    Some(at) => at,\n    None => -1,\n  }\n}",
        "fn kind(s: String) -> Int = match s {\n  \"\" => 0,\n  \"a\" => 1,\n  \"ab\" => 2,\n  \"abc\" => 3,\n  \"abcd\" => 4,\n  \"abcde\" => 5,\n  \"abcdefgh\" => 8,\n  \"abcdefghi\" => 9,\n  _ => -1,\n}\n\npub fn run(n: Int) -> Int = kind(\"abcdefghij\".substring(0, n))",
        // Lists, options and recursive values, shared and not.
        "enum Tree {\n  Leaf\n  Node(Tree, Int, Tree)\n}\n\nfn add(t: Tree, x: Int) -> Tree = match t {\n  Leaf => Node(Leaf, x, Leaf),\n  Node(l, y, r) => if x < y { Node(add(l, x), y, r) } else { Node(l, y, add(r, x)) },\n}\n\nfn sum(t: Tree) -> Int = match t {\n  Leaf => 0,\n  Node(l, x, r) => sum(l) + x + sum(r),\n}\n\npub fn run(n: Int) -> Int {\n  var t = Leaf\n  for i in 0..n * 20 {\n    t = add(t, i * 37 % 101)\n  }\n  let before = t\n  sum(add(t, 1000)) * 10000 + sum(before)\n}",
        "pub fn run(n: Int) -> Int {\n  let xs = [5, 3, 8, 1].to_list().append(n)\n  let ys = xs.map(fn(x: Int) -> Int { x * n }).filter(fn(x: Int) -> Bool { x % 2 == 0 })\n  ys.fold(0, fn(a: Int, b: Int) -> Int { a * 10 + b }) + xs.len()\n}",
        // Arrays and maps: changed in place, copied where shared, and read
        // past the end.
        "pub fn run(n: Int) -> Int {\n  var xs = [1, 2, 3]\n  let kept = xs\n  xs = xs.set(n, 50).push(n)\n  var ys = [\"a\", \"b\"]\n  ys = ys.push(\"c${n}\").set(0, \"z\")\n  xs.fold(0, fn(a: Int, b: Int) -> Int { a + b }) * 100 + kept.at(n) + ys.join(\"\").len()\n}",
        "pub fn run(n: Int) -> Int with Stdio {\n  var m: Map[String, Int] = Map.new()\n  for i in 0..n * 30 {\n    m = m.insert(\"k${i % 17}\", m.get_or(\"k${i % 17}\", 0) + i)\n  }\n  print(m.entries().map(fn(e: (String, Int)) -> Int { e.1 }).sort().map(fn(x: Int) -> String { \"${x}\" }).join(\" \"))\n  m.len()\n}",
        "pub fn run(n: Int) -> Int = Bytes.new().push(n).push(200).push(n * 60).concat(\"h\u{e9}\".to_bytes()).to_list().fold(0, fn(a: Int, b: Int) -> Int { a * 3 + b })",
        // Closures that capture, and contracts and asserts that stop.
        "fn twice(f: fn(Int) -> Int, x: Int) -> Int = f(f(x))\n\npub fn run(n: Int) -> Int {\n  let names = [\"x\", \"yy\", \"zzz\"]\n  let f = fn(x: Int) -> Int { x * n + names.at(n % 3).len() }\n  twice(f, 3) + twice(fn(x: Int) -> Int { x + 1 }, n)\n}",
        "fn half(n: Int) -> Int\n  requires n >= 2\n  ensures result * 2 == n\n= n / 2\n\npub fn run(n: Int) -> Int {\n  let h = half(n)\n  assert(h != 3)\n  h\n}",
        // Floats: everything but a literal.
        "pub fn run(n: Int) -> Int {\n  let x = n.to_float() / 3.to_float()\n  let y = -x * x + n.to_float().sqrt()\n  let more = if x < y || x >= 2.to_float() { 1000 } else { 0 }\n  (y * 100.to_float()).floor().to_int() + x.max(y).ceil().to_int() + more + [x, y].len()\n}",
        // Calls written as the body of what they call: in one another, with
        // an early `return`, an array that is lent, a failure inside, and
        // a function that calls itself.
        "fn digit(c: Int) -> Int {\n  if c < 0 || c > 9 {\n    return -1\n  }\n  c * 2\n}\n\nfn two(a: Int, b: Int) -> Int {\n  let x = digit(a)\n  let y = digit(digit(b))\n  if x < 0 || y < 0 { -1 } else { x * 100 + y }\n}\n\nfn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }\n\npub fn run(n: Int) -> Int = two(n, digit(n / 3)) + two(digit(1), n) * 1000 + fib(n)",
        "fn pair(xs: Array[Int], i: Int) -> Int = xs.at(i) * 10 + xs.at(i + 1)\n\npub fn run(n: Int) -> Int {\n  let xs = [4, 5, 6, 7].push(n)\n  var sum = 0\n  for i in 0..n {\n    sum = sum + pair(xs, i)\n  }\n  sum + pair(xs, 0) * xs.len()\n}",
        // An `Option` and a `Result` that are taken apart, kept, passed on,
        // ignored, and that hold nothing, a Float, or an object.
        "fn half(n: Int) -> Result[Int, String] = if n % 2 == 0 { Ok(n / 2) } else { Err(\"odd ${n}\") }\n\nfn quarter(n: Int) -> Result[Int, String] {\n  let h = half(n).note(t\"halving ${n}\")?\n  half(h)\n}\n\npub fn run(n: Int) -> Int with Stdio {\n  match quarter(n) {\n    Ok(q) => q,\n    Err(e) => {\n      print(e)\n      -1\n    },\n  }\n}",
        "struct Point {\n  x: Int\n  name: String\n}\n\nfn find(xs: List[Point], x: Int) -> Option[Point] = match xs {\n  Nil => None,\n  Cons(p, _) if p.x == x => Some(p),\n  Cons(_, rest) => find(rest, x),\n}\n\nfn maybe(f: Float, b: Bool) -> Option[Float] = if b { Some(f) } else { None }\n\nfn check(n: Int) -> Result[(), String] {\n  if n > 7 {\n    return Err(\"large\")\n  }\n  Ok(())\n}\n\nfn named(xs: List[Point], n: Int) -> Result[String, String] {\n  check(n)?\n  let kept = find(xs, n)\n  let again = kept\n  let p = kept.ok_or(\"none at ${n}\")?\n  let size = match again {\n    Some(q) => q.name.len(),\n    None => 0,\n  }\n  Ok(\"${p.name}${size}\")\n}\n\npub fn run(n: Int) -> Int with Stdio {\n  let xs = [Point { x: 1, name: \"one\" }, Point { x: 4, name: \"four\" }, Point { x: 8, name: \"eight\" }].to_list()\n  var seen = 0\n  for i in 0..n {\n    match find(xs, i) {\n      Some(_) => {\n        seen = seen + 1\n      },\n      None => {},\n    }\n    let _unused = find(xs, i)\n  }\n  match named(xs, n) {\n    Ok(s) => print(s),\n    Err(e) => print(e),\n  }\n  seen * 10 + maybe(n.to_float(), n > 2).unwrap_or(0.to_float()).to_int()\n}",
        // A way out of a loop and of a match, with values still held.
        "fn first(xs: List[String], n: Int) -> Option[String] {\n  var rest = xs\n  while true {\n    match rest {\n      Cons(x, more) if x.len() > n => return Some(\"${x}!\"),\n      Cons(_, more) => {\n        rest = more\n      },\n      Nil => break,\n    }\n  }\n  None\n}\n\npub fn run(n: Int) -> Int with Stdio {\n  let found = first([\"a\", \"bbb\", \"ccccc\"].to_list(), n)\n  print(found.unwrap_or(\"none\"))\n  found.map(fn(s: String) -> Int { s.len() }).unwrap_or(0)\n}",
    ];
    with_case_files("codegen", &cases, |files| {
        let paths: Vec<&str> = files.iter().map(|f| f.to_str().unwrap()).collect();
        let text = printed("selfhost/codegen", &paths);
        assert_eq!(text.lines().count(), cases.len(), "{text}");
        let mut wrong = Vec::new();
        for (line, src) in text.lines().zip(cases) {
            if line.starts_with("error") {
                wrong.push(format!("{line}\n{src}"));
                continue;
            }
            let bytes = bytes_of(line);
            if let Err(e) = wasmparser::Validator::new().validate_all(&bytes) {
                wrong.push(format!("not valid: {e}\n{src}"));
                continue;
            }
            let rust = ayu::compile(src).unwrap();
            assert_eq!(exported(&bytes), exported(&rust), "{src}");
            for n in 0..10 {
                let (got, want) = (outcome(&bytes, "run", n), outcome(&rust, "run", n));
                if got != want {
                    wrong.push(format!("run({n}): {got}, not {want}\n{src}"));
                    break;
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    });
}

/// Calls of the host: files whole and in pieces, the program's arguments and
/// environment, the clock, a connection, and the texts of what fails.
#[test]
fn calls_of_the_host_agree() {
    use ayu::runtime::{Listening, RunOptions, run_with};
    use std::io::{Read, Write};
    use std::sync::Arc;
    let files = r#"fn tell(r: Result[String, String]) with Stdio = print(match r { Ok(t) => "ok ${t}", Err(e) => "err ${e}" })

pub fn main() with Stdio, Fs, Env, Clock, Random {
  let dir = args().at(0)
  let path = "${dir}/a file.txt"
  tell(read_file(path))
  tell(write_file(path, "héllo\n").map(fn(_u: ()) -> String { "written" }))
  tell(read_file(path))
  tell(write_file("${dir}/none/x", "y").map(fn(_u: ()) -> String { "written" }))
  print("${file_exists(path)} ${file_exists(dir + "/other")} ${read_dir(dir).unwrap_or([]).len()}")
  let long = write_chunks(path, 0, fn(i: Int) -> Option[(Bytes, Int)] { if i == 40 { None } else { Some(("line ${i}\n".repeat(1000).to_bytes(), i + 1)) } })
  tell(long.map(fn(_u: ()) -> String { "written" }))
  tell(fold_chunks(path, (0, 0), fn(s: (Int, Int), b: Bytes) -> Step[(Int, Int)] { Continue((s.0 + b.len(), b.fold(s.1, fn(h: Int, x: Int) -> Int { (h * 31 + x) % 1000003 }))) }).map(fn(s: (Int, Int)) -> String { "${s.0} ${s.1}" }))
  print("${args().len()} ${env_var("AYU_NOT_SET_HERE").is_none()} ${env_vars().len() > 0}")
  let before = Instant.now()
  let _ = sleep(Duration.ms(5))
  print("${before.elapsed().as_ms()} ${Time.now().to_rfc3339()}")
  print("${random_bytes(9).len()} ${random_int(4, 5)}")
}
"#;
    let net = r#"fn talk(port: Int) -> Result[Int, String] with Net, Stdio {
  let l = listen(port)?
  print("${l.port() > 0} ${l.is_open()}")
  let conn = l.accept()?
  let first = conn.read()?
  conn.write("got ${first}")?
  let more = conn.read_bytes()?
  conn.write_bytes(more.push(33))?
  print("${peer_address(conn).is_some()} ${conn.read()?.len()}")
  conn.close()
  match conn.write("late") {
    Ok(_) => print("written"),
    Err(e) => print(e),
  }
  l.close()
  print("${l.is_open()}")
  Ok(first.len() * 100 + more.len())
}

pub fn main() with Net, Stdio {
  match listen(-1) {
    Ok(_) => print("listens"),
    Err(e) => print(e),
  }
  match talk(0) {
    Ok(n) => print("${n}"),
    Err(e) => print("err ${e}"),
  }
}
"#;
    with_case_files("codegen-host", &[files, net], |paths| {
        let given: Vec<&str> = paths.iter().map(|f| f.to_str().unwrap()).collect();
        let text = printed("selfhost/codegen", &given);
        let made: Vec<&str> = text.lines().collect();
        assert_eq!(made.len(), 2, "{text}");
        for line in &made {
            assert!(!line.starts_with("error"), "{line}");
        }

        let with_files = |wasm: &[u8], name: &str| {
            let dir = paths[0].parent().unwrap().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let options = RunOptions {
                args: Arc::new(vec![dir.to_str().unwrap().to_string(), "two".into()]),
                virtual_time: true,
                ..RunOptions::default()
            };
            let (_, host) = run_with(wasm, "main", &[], options).unwrap();
            format!("{:?}", host.output).replace(name, "DIR")
        };
        let rust = with_files(&ayu::compile(files).unwrap(), "by-rust");
        assert!(rust.contains("written"), "{rust}");
        assert_eq!(with_files(&bytes_of(made[0]), "by-ayu"), rust);

        let with_net = |wasm: &[u8]| {
            let (send, port) = std::sync::mpsc::channel();
            let client = std::thread::spawn(move || {
                let port: u16 = port.recv().unwrap();
                let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                let mut got = vec![0; 9];
                c.write_all(b"hello").unwrap();
                c.read_exact(&mut got).unwrap();
                let mut back = vec![0; 4];
                c.write_all(&[1, 200, 0]).unwrap();
                c.read_exact(&mut back).unwrap();
                (got, back)
            });
            let options = RunOptions {
                listening: Some(Listening(Arc::new(move |p| {
                    let _ = send.send(p);
                }))),
                ..RunOptions::default()
            };
            let (_, host) = run_with(wasm, "main", &[], options).unwrap();
            format!("{:?} {:?}", host.output, client.join().unwrap())
        };
        let rust = with_net(&ayu::compile(net).unwrap());
        assert!(rust.contains("503"), "{rust}");
        assert_eq!(with_net(&bytes_of(made[1])), rust);
    });
}

/// Logs are written from the level that the calls around say (`Log[Warn]`),
/// which comes back when such a call returns.
#[test]
fn logs_agree() {
    use ayu::runtime::{RunOptions, run_with};
    let src = r#"fn quiet(n: Int) -> Int with Stdio, Log[Warn] {
  log_info(t"not written ${n}")
  if n > 2 {
    log_warn(t"large ${n}")
    return n
  }
  log_error(t"small ${n}")
  nested(n)
}

fn nested(n: Int) -> Int with Log {
  log_debug(t"not from quiet ${n}")
  log_warn(t"from anywhere ${n}")
  n + 1
}

fn checked(n: Int) -> Int with Log[Error]
  requires n > 0
  ensures result > n
{
  log_warn(t"never ${n}")
  log_error(t"checked ${n}")
  if n == 3 {
    return n * 2
  }
  n + 1
}

pub fn main() with Stdio, Log {
  print(7)
  log_debug(t"start")
  print(quiet(1) + quiet(5) + nested(8) + checked(3) + checked(4))
  log_debug(t"the level is back")
}
"#;
    with_case_files("codegen-logs", &[src], |files| {
        let text = printed("selfhost/codegen", &[files[0].to_str().unwrap()]);
        assert!(!text.starts_with("error"), "{text}");
        let ran = |wasm: &[u8]| {
            let (_, host) = run_with(wasm, "main", &[], RunOptions::default()).unwrap();
            // Without the time, which each line starts with.
            let line = |v| match format!("{v}").split_once(",\"level\"") {
                Some((_, rest)) => rest.to_string(),
                None => format!("{v}"),
            };
            host.output.iter().map(line).collect::<Vec<_>>().join("\n")
        };
        let rust = ran(&ayu::compile(src).unwrap());
        assert!(rust.contains("from anywhere 8"), "{rust}");
        assert!(!rust.contains("not written"), "{rust}");
        assert_eq!(ran(&bytes_of(text.trim())), rust);
    });
}

/// What the generated modules make they also free: a loop that makes and
/// drops values of each shape takes no more memory than the Rust compiler's.
#[test]
fn generated_modules_free_what_they_make() {
    let cases = [
        // Structs returned as their fields, some from an object kept elsewhere.
        "struct Read {\n  value: String\n  next: Int\n}\n\nfn word(s: String, i: Int, kept: Read) -> Result[Read, String] {\n  if i % 5 == 0 {\n    return Ok(kept)\n  }\n  if i % 7 == 0 {\n    return Err(\"${s} at ${i}\")\n  }\n  Ok(Read { value: \"${s}${i}\", next: i + 1 })\n}\n\nfn two(s: String, i: Int, kept: Read) -> Result[Read, String] {\n  let Read { value, next } = word(s, i, kept)?\n  let r = word(value, next, kept)?\n  Ok(r)\n}\n\npub fn run(n: Int) -> Int {\n  let kept = Read { value: \"kept ${n}\", next: 1 }\n  var sum = 0\n  var last = Some(kept)\n  for i in 0..n {\n    match two(\"w\", i, kept) {\n      Ok(Read { value: _, next }) => sum = sum + next,\n      Err(e) => sum = sum + e.len(),\n    }\n    last = match two(\"v\", i, kept) {\n      Ok(r) => Some(r),\n      Err(_) => None,\n    }\n    sum = sum + last.map(fn(r: Read) -> Int { r.value.len() }).unwrap_or(0)\n  }\n  sum\n}",
        // Closures that the prelude calls, with what they captured.
        "pub fn run(n: Int) -> Int {\n  var sum = 0\n  for i in 0..n / 10 {\n    let words = [\"a${i}\", \"b\", \"c${i}\"]\n    let tail = \"${i}\"\n    let long = words.map(fn(w: String) -> String { w + tail }).filter(fn(w: String) -> Bool { w.len() > 2 })\n    let found = long.to_list().find(fn(w: String) -> Bool { w.ends_with(tail) })\n    let sorted = long.sort_by(fn(a: String, b: String) -> Int { b.len() - a.len() })\n    sum = sum + sorted.fold(found.unwrap_or(\"\").len(), fn(all: Int, w: String) -> Int { all + w.len() })\n  }\n  sum\n}",
        // Loops over arrays that something else holds too.
        "pub fn run(n: Int) -> Int {\n  var sum = 0\n  var kept = [\"a\", \"b\"]\n  for i in 0..n / 10 {\n    var out: Array[String] = []\n    for j in 0..10 {\n      out = out.push(\"${i + j}\")\n    }\n    let before = out\n    for j in 0..out.len() {\n      out = out.set(j, out.at(j) + kept.at(j % 2))\n    }\n    kept = [before.at(3), out.at(4)]\n    sum = sum + out.len() + kept.at(1).len()\n  }\n  sum\n}",
        // Functions in place of their calls.
        "enum Shape {\n  Dot\n  Box(Int, String)\n}\n\nfn digit(d: Int) -> Result[Int, String] = if d >= 0 && d <= 9 { Ok(d) } else { Err(\"not a digit: ${d}\") }\n\nfn pair(a: Int, b: Int) -> Result[Int, String] {\n  let x = digit(a)?\n  let y = digit(b).note(t\"the second of ${a}\")?\n  Ok(x * 10 + y)\n}\n\nfn first(xs: Array[String], from: Int) -> Option[String] {\n  if from >= xs.len() {\n    return None\n  }\n  let x = xs.at(from)\n  if x.len() > 2 { Some(x) } else { first(xs, from + 1) }\n}\n\nfn named(xs: Array[String], n: Int) -> Option[Shape] = match first(xs, n % 4) {\n  Some(s) => Some(Box(n, s + \"!\")),\n  None => if n > 7 { Some(Dot) } else { None },\n}\n\nfn area(s: Shape) -> Int = match s {\n  Dot => 1,\n  Box(n, t) => n * t.len(),\n}\n\npub fn run(n: Int) -> Int {\n  var sum = 0\n  for i in 0..n {\n    let xs = [\"a\", \"bcd${i % 3}\", \"ef\"]\n    match named(xs, i) {\n      Some(s) => sum = sum + area(s),\n      _ => sum = sum - 1,\n    }\n    match pair(i % 12, i % 11) {\n      Ok(v) => sum = sum + v,\n      Err(_) => {},\n    }\n    let last = xs\n    sum = sum + named(last, i + 1).map(area).unwrap_or(0) % 7\n  }\n  sum\n}",
        // Errors, each with the path it took.
        "fn half(n: Int) -> Result[Int, String] = if n % 2 == 0 { Ok(n / 2) } else { Err(\"odd ${n}\") }\n\nfn quarter(n: Int) -> Result[Int, String] {\n  let h = half(n).note(t\"halving ${n}\")?\n  half(h)\n}\n\npub fn run(n: Int) -> Int {\n  var bad = 0\n  for i in 0..n {\n    match quarter(i) {\n      Ok(_) => {},\n      Err(_) => {\n        bad = bad + 1\n      },\n    }\n    let _unused = quarter(i)\n    let kept = quarter(i)\n    let again = kept\n    bad = bad + again.unwrap_or(0) % 2\n  }\n  bad\n}",
        // Lists, closures, strings, arrays and maps, shared and not.
        "fn pick(xs: List[String], n: Int) -> Option[String] = match xs {\n  Nil => None,\n  Cons(x, _) if x.len() > n => Some(x),\n  Cons(_, rest) => pick(rest, n),\n}\n\npub fn run(n: Int) -> Int {\n  var sum = 0\n  for i in 0..n {\n    let xs = [\"a${i}\", \"bc${i}\", \"d\"]\n    let more = xs.set(0, \"z\").push(\"${i}\")\n    let f = fn(s: String) -> String { s + xs.at(i % 3) }\n    let m = Map.new().insert(\"k${i % 5}\", more)\n    sum = sum + f(\"x\").len() + m.len() + more.len()\n    sum = sum + pick(more.to_list(), 2).map(fn(s: String) -> Int { s.len() }).unwrap_or(0)\n  }\n  sum\n}",
    ];
    with_case_files("codegen-memory", &cases, |files| {
        let paths: Vec<&str> = files.iter().map(|f| f.to_str().unwrap()).collect();
        let text = printed("selfhost/codegen", &paths);
        assert_eq!(text.lines().count(), cases.len(), "{text}");
        for (line, src) in text.lines().zip(cases) {
            assert!(!line.starts_with("error"), "{line}\n{src}");
            let run = |wasm: &[u8]| ayu::runtime::run(wasm, "run", &[100_000], false).unwrap();
            let (got, mine) = run(&bytes_of(line));
            let (want, rust) = run(&ayu::compile(src).unwrap());
            assert_eq!(got, want, "{src}");
            // (Where the texts of the program lie may take a page more.)
            let (mine, rust) = (mine.memory_pages, rust.memory_pages);
            assert!(mine <= rust + 1, "{mine} pages, not {rust}:\n{src}");
        }
    });
}

/// Values held in one word, with an object of a variant in its low half: they
/// give and print the same as the Rust compiler's, and free what they make.
#[test]
fn objects_in_words_agree() {
    let many = |own: &str| {
        let names: String = (0..70).map(|k| format!(", V{k}(String)")).collect();
        let arms: String = (0..70)
            .map(|k| format!("  V{k}(s) => \"{k}\" + s\n"))
            .collect();
        let made: String = (0..70)
            .map(|k| format!("V{k}(\"-\" + (n + {k}).to_string()), "))
            .collect();
        let (arm, value) = if own.is_empty() {
            ("", "")
        } else {
            ("  Me(x) => \"me \" + show(x)\n", "Me(Me(V3(\"${n}\"))), ")
        };
        format!(
            "enum M {{ I(Int), F(Float){names}{own} }}\nfn show(m: M) -> String = match m {{\n  I(n) => \"i${{n}}\"\n  F(x) => \"f${{x}}\"\n{arms}{arm}}}\npub fn run(n: Int) -> Int with Stdio {{\n  var sum = 0\n  for i in 0..n / 500 + 1 {{\n    let all = [{made}{value}I(5), F(0.5)]\n    let text = all.map(show).join(\" \")\n    if i == 0 {{\n      print(text)\n    }}\n    sum = sum + text.len()\n  }}\n  sum\n}}\n"
        )
    };
    let (apart, own) = (many(""), many(", Me(M)"));
    let cases = [
        r#"enum N derives Eq { Nil0, I(Int), F(Float), S(String), L(Array[N]), O(Option[N]) }

const fixed: N = L([S("in the module"), I(3), F(0.25), Nil0, L([S("deep")])])

fn show(v: N) -> String = match v {
  Nil0 => "nil"
  I(n) => "i${n}"
  F(x) => "f${x}"
  S("plain") => "the plain one"
  S(s) => "s${s}"
  L(xs) => "[" + xs.map(show).join(" ") + "]"
  O(Some(x)) => "some " + show(x)
  O(None) => "none"
}

fn more(v: N) -> N = match v {
  L(xs) => L(xs.push(I(xs.len())))
  S(s) => S(s + "+")
  other => other
}

fn other_case(v: N) -> N = match v {
  S(s) if s.len() > 4 => L([S(s), S(s)])
  S(s) => O(Some(S(s)))
  L(xs) => if xs.len() == 0 { Nil0 } else { xs.at(0) }
  _ => v
}

fn size(v: N) -> Int = match v {
  L(_) => 1000
  S(_) => 100
  O(_) => 10
  _ => 1
}

fn round(n: Int) -> String {
  var xs = [I(n)]
  let v = L(xs)
  xs = xs.push(S("x" + n.to_string()))
  let w = more(v)
  let again = more(more(w))
  let name = "n" + n.to_string()
  let s = S(name)
  let both = other_case(s)
  var parts = [show(v), show(L(xs)), show(w), show(again), show(more(s)), show(s), name, show(both), show(other_case(both))]
  match v {
    L(ys) if ys.len() > 5 => parts = parts.push("no")
    L(ys) => parts = parts.push("${ys.push(I(9)).len()} ${show(v)}")
    _ => parts = parts.push("no")
  }
  parts = parts.push(show(fixed)).push(show(more(fixed))).push(show(S("plain"))).push("${v == L([I(n)])} ${s == v}")
  let held = xs
  xs = xs.set(0, S("set")).push(O(Some(S(name))))
  parts = parts.push("${xs.fold(0, fn(a: Int, x: N) -> Int { a + size(x) })} ${show(L(held))} ${show(L(xs))}")
  parts.join(" / ")
}

pub fn run(n: Int) -> Int with Stdio {
  print(round(n))
  var sum = 0
  for i in 0..n {
    sum = sum + round(i % 10).len()
  }
  sum
}
"#,
        // Cells that are the same each time are one static object.
        r#"enum V derives Eq { Nil0, I(Int), F(Float), B(Bool), C(Char), S(String), L(Array[V]) }

const fixed: Array[V] = [B(true), C('x'), B(false)]

fn show(v: V) -> String = match v {
  Nil0 => "nil"
  I(n) => "i${n}"
  F(x) => "f${x}"
  B(b) => "b${b}"
  C(c) => "c${c}"
  S(s) => "s${s}"
  L(xs) => "[" + xs.map(show).join(" ") + "]"
}

fn flip(v: V) -> V = match v {
  B(b) => if b { B(false) } else { B(true) }
  C(c) => if c == 'x' { C('y') } else { B(true) }
  S(s) => if s.len() > 2 { C('x') } else { B(s == "a1") }
  other => other
}

fn is(b: Bool) -> V = B(b)

fn round(n: Int) -> String {
  var v = if n % 3 == 0 { B(true) } else if n % 3 == 1 { S("a" + n.to_string()) } else { is(n % 2 == 0) }
  let kept = [v, v]
  for _ in 0..5 { v = flip(v) }
  show(L([v, B(true), B(false), C('x'), C('y'), Nil0])) + show(L(kept)) + show(L(fixed.map(flip))) + " ${v == B(true)} ${is(true) == B(true)} ${B(true) == B(false)}"
}

pub fn run(n: Int) -> Int with Stdio {
  print(round(n))
  var sum = 0
  for i in 0..n {
    sum = sum + round(i % 12).len()
  }
  sum
}
"#,
        &apart,
        &own,
    ];
    with_case_files("codegen-words", &cases, |files| {
        let paths: Vec<&str> = files.iter().map(|f| f.to_str().unwrap()).collect();
        let text = printed("selfhost/codegen", &paths);
        assert_eq!(text.lines().count(), cases.len(), "{text}");
        for (line, src) in text.lines().zip(cases) {
            assert!(!line.starts_with("error"), "{line}\n{src}");
            let (mine, rust) = (bytes_of(line), ayu::compile(src).unwrap());
            for n in [0, 3, 10] {
                assert_eq!(outcome(&mine, "run", n), outcome(&rust, "run", n), "{src}");
            }
            let pages = |wasm: &[u8], n: i64| {
                let (_, host) = ayu::runtime::run(wasm, "run", &[n], false).unwrap();
                host.memory_pages
            };
            assert_eq!(pages(&mine, 1_000), pages(&mine, 20_000), "{src}");
        }
    });
}

/// Functions that build a list front to back are loops, as the Rust
/// compiler's are: they give, print and keep the same, and take a list that
/// is longer than the stack.
#[test]
fn lists_built_forward_agree() {
    let cases = [
        // Each shape that becomes a loop, and some that stay calls.
        r#"enum Chain { End(Int), Link(String, Chain) }
struct Step { name: String, at: Int }
enum Steps { Done, Then(Step, Steps) }

fn upto(i: Int, n: Int) -> List[Int] = if i >= n { Nil } else { Cons(i, upto(i + 1, n)) }

fn sum(xs: List[Int]) -> Int = xs.fold(0, fn(a: Int, b: Int) -> Int { (a * 31 + b) % 1000003 })

fn each(xs: List[Int], f: fn(Int) -> Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(f(x), each(rest, f))
}

// The last act is the call itself in one branch.
fn some(xs: List[Int], k: Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => if x % k == 0 { Cons(x, some(rest, k)) } else { some(rest, k) }
}

// Two cells a round.
fn twice(xs: List[Int]) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(x, Cons(-x, twice(rest)))
}

// The last field is one of several things.
fn cut(xs: List[Int], n: Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(x, if n == 0 { Cons(-1, Nil) } else { cut(rest, n - 1) })
}

// The arguments change places.
fn swap(a: List[String], b: List[String]) -> List[String] = match a {
  Nil => b
  Cons(x, rest) => Cons(x + "'", swap(b, rest))
}

// Another type, ended by a variant with a field, with values made each round.
fn chain(n: Int) -> Chain = if n == 0 { End(7) } else {
  let name = "n" + n.to_string()
  Link(name + name, chain(n - 1))
}
fn length(c: Chain) -> Int {
  var at = c
  var n = 0
  var going = true
  while going {
    match at {
      End(k) => { n = n + k; going = false }
      Link(s, rest) => { n = n + s.len(); at = rest }
    }
  }
  n
}

// A struct in the cell, and a `return` out of a loop.
fn steps(n: Int) -> Steps {
  var i = 0
  while i < 10 {
    if n == i { return Done }
    if i == 3 { return Then(Step { name: "s${n}", at: i }, steps(n - 1)) }
    i = i + 1
  }
  Done
}
fn count(s: Steps) -> Int {
  var at = s
  var n = 0
  var going = true
  while going {
    match at {
      Done => going = false
      Then(t, rest) => { n = n + t.name.len() + t.at; at = rest }
    }
  }
  n
}

// A `return` in the last field leaves without the cell.
fn before(xs: List[Int], stop: Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(x, {
    if x == stop { return Nil }
    before(rest, stop)
  })
}

// A `return` in another field comes before the cell is in the list.
fn until(xs: List[Int], stop: Int) -> List[Int] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons(if x == stop { return Cons(-5, Nil) } else { x }, until(rest, stop))
}

fn forward(n: Int) -> Int = sum(each(upto(0, n), fn(x: Int) -> Int { x * 3 }))
fn captured(n: Int) -> Int {
  let by = [n, 2]
  sum(each(upto(0, n), fn(x: Int) -> Int { x + by.at(1) }))
}
fn chosen(n: Int) -> Int = sum(some(upto(0, n), 3))
fn doubled(n: Int) -> Int = sum(twice(upto(0, n)))
fn cut_off(n: Int) -> Int = sum(cut(upto(0, n), n / 2))
fn other_type(n: Int) -> Int = length(chain(n))
fn returned(n: Int) -> Int = count(steps(n))
// The list that is read is held elsewhere too, and is unchanged after.
fn shared(n: Int) -> Int {
  let xs = upto(0, n)
  let ys = each(xs, fn(x: Int) -> Int { x + 1 })
  let zs = some(xs, 2)
  (sum(xs) * 7 + sum(ys)) * 7 + sum(zs)
}
fn swapped(n: Int) -> Int {
  let a = each_name(upto(0, n % 50))
  let b = each_name(upto(0, n % 7))
  swap(a, b).join(",").len() + a.join(",").len() + b.join(",").len()
}
fn each_name(xs: List[Int]) -> List[String] = match xs {
  Nil => Nil
  Cons(x, rest) => Cons("x${x}", each_name(rest))
}
fn left_in_last(n: Int) -> Int = sum(before(upto(0, n % 100), 5))
fn left_in_first(n: Int) -> Int = sum(until(upto(0, n % 100), 5))

// Every one of them again and again.
fn again(n: Int) -> Int {
  var t = 0
  var i = 0
  while i < n {
    let k = i % 40
    t = (t + forward(k) + captured(k) + chosen(k) + doubled(k) + cut_off(k) + other_type(k) +
      returned(k) + shared(k) + swapped(k) + left_in_last(k) + left_in_first(k)) % 1000003
    i = i + 1
  }
  t
}

// A variable that only some rounds set holds nothing in the others.
fn mixed(n: Int) -> List[String] = if n == 0 { Nil } else if n % 2 == 0 {
  let a = "a${n}"
  if n % 8 == 0 { Cons(a, mixed(n - 1)) } else { Cons("c${n}", mixed(n - 1)) }
} else {
  let b = "b${n}"
  if n % 5 == 0 { Cons(b, mixed(n - 1)) } else { Cons("d${n}", mixed(n - 1)) }
}

// `n` rounds of all, and once each with a list longer than the stack.
pub fn run(n: Int) -> Int with Stdio {
  for k in [0, 1, 2, 3, 7, 50] {
    print("${forward(k)} ${captured(k)} ${chosen(k)} ${doubled(k)} ${cut_off(k)} ${other_type(k)} ${returned(k)} ${shared(k)} ${swapped(k)} ${left_in_last(k)} ${left_in_first(k)}")
  }
  print(mixed(60).join(","))
  print("${forward(300000)} ${captured(300000)} ${chosen(300000)} ${doubled(300000)} ${cut_off(300000)} ${other_type(300000)} ${returned(300000)} ${shared(300000)}")
  again(n)
}
"#,
        // What a round made itself is not lent to the next.
        r#"struct Two { a: List[String], b: Int }
struct Outer { two: Two, c: Int }

fn made(n: Int, tag: String) -> List[String] = if n == 0 { Nil } else { Cons("${tag}-${n}", made(n - 1, tag)) }
fn hashed(xs: List[String]) -> Int = xs.fold(7, fn(h: Int, s: String) -> Int {
  let bytes = s.to_bytes()
  var out = h
  for i in 0..bytes.len() { out = (out * 31 + bytes.at(i)) % 1000003 }
  out
})
// It takes the freed memory, and then reads what it was lent.
fn next(xs: List[String], k: Int) -> List[String] {
  let fresh = made(8, "fresh")
  let seen = hashed(xs)
  if k == 0 || fresh.is_empty() { Nil } else { Cons("a${seen}", Cons("b${k}", Cons("c", Nil))) }
}

fn two(xs: List[String], k: Int) -> List[String] {
  let p = Two { a: next(xs, k), b: k }
  match p {
    Two { a, b } => if a.is_empty() { Nil } else { Cons("${hashed(a) + b}", two(a, k - 1)) }
  }
}
fn two_called(xs: List[String], k: Int) -> List[String] {
  let p = Two { a: next(xs, k), b: k }
  match p {
    Two { a, b } => if a.is_empty() { Nil } else { { let rest = two_called(a, k - 1); Cons("${hashed(a) + b}", rest) } }
  }
}
fn option(xs: List[String], k: Int) -> List[String] {
  let found = if k == 0 { None } else { Some(next(xs, k)) }
  match found {
    Some(a) => Cons("${hashed(a)}", option(a, k - 1))
    None => Nil
  }
}
fn option_called(xs: List[String], k: Int) -> List[String] {
  let found = if k == 0 { None } else { Some(next(xs, k)) }
  match found {
    Some(a) => { let rest = option_called(a, k - 1); Cons("${hashed(a)}", rest) }
    None => Nil
  }
}
fn outer(xs: List[String], k: Int) -> List[String] {
  let p = Outer { two: Two { a: next(xs, k), b: k }, c: 1 }
  match p {
    Outer { two, c } => if two.a.is_empty() { Nil } else { Cons("${hashed(two.a) + c}", outer(two.a, k - 1)) }
  }
}
fn outer_called(xs: List[String], k: Int) -> List[String] {
  let p = Outer { two: Two { a: next(xs, k), b: k }, c: 1 }
  match p {
    Outer { two, c } => if two.a.is_empty() { Nil } else { { let rest = outer_called(two.a, k - 1); Cons("${hashed(two.a) + c}", rest) } }
  }
}

fn one(which: Int) -> Int {
  let xs = made(6, "x")
  hashed(match which {
    0 => two(xs, 40)
    1 => two_called(xs, 40)
    2 => option(xs, 40)
    3 => option_called(xs, 40)
    4 => outer(xs, 40)
    _ => outer_called(xs, 40)
  })
}

pub fn run(n: Int) -> Int with Stdio {
  var sum = 0
  for i in 0..n.min(200) {
    for which in 0..6 {
      sum = (sum * 31 + one(which)) % 1000003
    }
  }
  for which in 0..6 {
    print(one(which))
  }
  sum
}
"#,
        // The order of effects, and where a round fails.
        r#"fn loud(n: Int) -> List[Int] with Stdio = if n == 0 { print("end"); Nil } else {
  print("round ${n}")
  Cons({ print("field ${n}"); n }, loud({ print("argument ${n}"); n - 1 }))
}
fn divides(i: Int) -> List[Int] = if i < -5 { Nil } else { Cons(100 / i, divides(i - 1)) }
pub fn run(n: Int) -> Int with Stdio {
  print(loud(3).len())
  divides(n).len()
}
"#,
        // In tasks, some of which stop half way.
        r#"fn job(n: Int, bad: Int) -> List[String] = if n == 0 { Nil } else {
  Cons("${100 / (n - bad)}", job(n - 1, bad))
}
fn size(n: Int, bad: Int) -> Int = job(n, bad).len()
fn patient(n: Int) -> List[Int] with Spawn = if cancelled() || n == 1000 { Nil } else { Cons(n, patient(n + 1)) }
fn waits() -> Int with Spawn { let xs = patient(0); if xs.len() >= 0 { 1 } else { 0 } }

fn fine(n: Int) -> Int with Spawn {
  var t = 0
  for i in 0..n { t = t + (spawn size(30, -1)).join().unwrap_or(-1000) }
  t
}
fn fails(n: Int) -> Int with Spawn {
  var t = 0
  for i in 0..n {
    match (spawn size(30, 10)).try_join() {
      Ok(_) => t = t + 1000000
      Err(_) => t = t + size(20, -1)
    }
  }
  t
}
fn stopped() -> Int with Spawn {
  let t = spawn waits()
  t.cancel()
  let _ = t.try_join()
  size(20, -1)
}

pub fn run(n: Int) -> Int with Spawn {
  fine(n.min(2000)) * 7 + fails(20) * 3 + stopped()
}
"#,
    ];
    with_case_files("codegen-forward", &cases, |files| {
        let paths: Vec<&str> = files.iter().map(|f| f.to_str().unwrap()).collect();
        let text = printed("selfhost/codegen", &paths);
        assert_eq!(text.lines().count(), cases.len(), "{text}");
        for (line, src) in text.lines().zip(cases) {
            assert!(!line.starts_with("error"), "{line}\n{src}");
            let (ours, rust) = (bytes_of(line), ayu::compile(src).unwrap());
            for n in [3, 400] {
                assert_eq!(outcome(&ours, "run", n), outcome(&rust, "run", n), "{src}");
            }
            let pages = |wasm: &[u8]| {
                let ran = ayu::runtime::run(wasm, "run", &[40_000], false);
                ran.ok().map(|(_, host)| host.memory_pages)
            };
            if let (Some(ours), Some(rust)) = (pages(&ours), pages(&rust)) {
                assert!(ours <= rust + 16, "{ours} pages, not {rust}:\n{src}");
            }
        }
    });
}

/// The compiler written in Ayu compiles itself: what the Rust compiler makes
/// of it gives a module, and that module gives the same one again.
#[test]
fn the_compiler_compiles_itself() {
    let program = "selfhost/codegen";
    let text = printed(program, &[program]);
    assert!(!text.starts_with("error"), "{text}");
    let first = bytes_of(&text);
    wasmparser::Validator::new().validate_all(&first).unwrap();
    let options = ayu::runtime::RunOptions {
        args: std::sync::Arc::new(vec![program.to_string()]),
        ..Default::default()
    };
    let (_, host) = ayu::runtime::run_with(&first, "main", &[], options).unwrap();
    let again: String = host.output.iter().map(|v| v.to_string()).collect();
    // (Not with `assert_eq`, which would write out megabytes.)
    assert!(first == bytes_of(&again), "the two modules differ");
}
