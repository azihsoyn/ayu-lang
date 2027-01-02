// Packages, the prelude, the standard packages, and the commands and targets that build a program.
mod common;
use common::*;

#[test]
fn programs_may_define_prelude_names() {
    // A program's own List (here not generic) replaces the prelude's.
    let src = "enum List { Nil, Cons(Int, List) }\nfn len(xs: List) -> Int = match xs { Nil => 0, Cons(_, t) => 1 + len(t) }\npub fn f() -> Int = len(Cons(1, Cons(2, Nil)))";
    assert_eq!(call(src, "f", &[]), Some(2));
    // So does a function with a prelude function's name; the prelude keeps
    // its own for its methods.
    let src = "fn list_len(n: Int) -> Int = n\npub fn f() -> Int = list_len(7)";
    assert_eq!(call(src, "f", &[]), Some(7));
    let src =
        "fn list_len(n: Int) -> Int = n\npub fn f() -> Int = [1, 2].to_list().len() + list_len(7)";
    assert_eq!(call(src, "f", &[]), Some(9));
}

/// A constructor is no trait: one of a trait's name leaves the trait, in the
/// program and in the packages it imports.
#[test]
fn a_constructor_may_have_a_traits_name() {
    for name in [
        "Eq",
        "Ord",
        "Show",
        "Detailed",
        "Add",
        "Neg",
        "Template",
        "Hole",
        "PIIFree",
        "Hash",
        "Arbitrary",
    ] {
        let src = format!(
            r#"import "std/json"
import "std/browser"
enum Msg derives Eq {{ {name}(Int), Other }}
struct P derives Eq, Ord, Show, Hash {{ a: Int }}
pub fn main() with Stdio {{
  let p = P {{ a: 1 }}
  print("${{p}} ${{p == p}} ${{p < P {{ a: 2 }}}} ${{Map.new().insert(p, 5).get(p)}}")
  print("${{{name}(2) == {name}(2)}} ${{{name}(2) == Other}}")
}}
"#
        );
        assert_eq!(
            lines(&src),
            ["P { a: 1 } true true Some(5)", "true false"],
            "{name}"
        );
    }
}

/// The prelude's trait of a name the program takes is left out, with what
/// uses it. What needs that is an error that says so; the rest works.
#[test]
fn a_trait_of_the_preludes_name_leaves_out_what_uses_it() {
    for name in ["Eq", "Ord", "Show", "Hash"] {
        let src = format!(
            "trait {name} {{ fn mine(self) -> Int }}\nimpl {name} for Int {{ fn mine(self) -> Int = self + 1 }}\npub fn f() -> Int = 3.mine()"
        );
        assert_eq!(call(&src, "f", &[]), Some(4), "{name}");
    }
    let err = compile_err("trait Ord { fn f(self) -> Int }\nfn g(x: Float) -> String = \"${x}\"");
    assert!(
        err.contains("2:31: a Float in a string needs the prelude's 'float_to_string', which is left out because this program defines a trait"),
        "{err}"
    );
    let err =
        compile_err("trait Eq { fn f(self) -> Int }\nfn g() -> Array[Int] = Array.filled(2, 1)");
    assert!(
        err.contains("`Array.filled` needs the prelude's 'filled_array'"),
        "{err}"
    );
}

/// A program that has a function of every name the prelude's functions have,
/// which it cannot know, runs as any other: what it calls is its own, and
/// what the language and the prelude's methods call is the prelude's.
#[test]
fn programs_may_define_every_name_of_the_preludes_functions() {
    let tokens = ayu::lexer::lex(ayu::PRELUDE).unwrap();
    let prelude = ayu::parser::parse(tokens, ayu::PRELUDE).unwrap();
    let names: Vec<&str> = prelude
        .items
        .iter()
        .filter_map(|i| match i {
            ayu::ast::Item::Fn(f) if f.owner.is_none() => Some(f.name.as_str()),
            _ => None,
        })
        .collect();
    assert!(names.len() > 200, "{}", names.len());
    let mut src = String::new();
    for n in &names {
        src += &format!("fn {n}(q: Int) -> Int = q + 1\n");
    }
    let sum: Vec<String> = names.iter().map(|n| format!("{n}(0)")).collect();
    src += &format!(
        "pub fn own() -> Int = [{}].fold(0, fn(a: Int, x: Int) -> Int {{ a + x }})\n",
        sum.join(", ")
    );
    src += r#"
fn half(x: Int) -> Result[Float, String] = if x < 0 { Err("below 0") } else { Ok(x.to_float() / 2.0) }
fn twice(x: Int) -> Result[Float, String] = Ok(half(x)? * 2.0)
pub fn text() -> Int {
  let x: Float32 = 0.5
  let m = Map.new().insert("b", 2).insert("a", 1)
  let parts = "c,a,b".split(",").sort()
  let shown = "${1.5} ${x} ${m.entries().len()} ${parts.join("")} ${Array.filled(3, 1).len()} ${[3, 1].to_list().reverse().len()} ${twice(3).unwrap_or(0.0)} ${twice(-1).is_err()}"
  assert_eq(shown, "1.5 0.5 2 abc 3 2 3.0 true")
  1
}
"#;
    assert_eq!(call(&src, "own", &[]), Some(names.len() as i64));
    assert_eq!(call(&src, "text", &[]), Some(1));
    // What `ayu test` writes for a `cost` clause calls the prelude's too.
    src += "fn sum(xs: List[Int]) -> Int\n  cost n where n = xs.len()\n= xs.fold(0, fn(a: Int, x: Int) -> Int { if x > a { x } else { a } })\n";
    let results = tests(&src);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(results[0].failure.is_none(), "{:?}", results[0].failure);
}

#[test]
fn packages_are_imported_by_directory() {
    let dir = std::path::Path::new("examples/packages");
    let program = load(&dir.join("main.ayu"), ayu::Mode::Build).unwrap();
    let out: Vec<String> = run(&ayu::generate(&program), "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "7.14159",
            "box.....: 6.0",
            "6.28318",
            "x..",
            "circle,square"
        ]
    );
    // Only the main package's (non-generic) public functions are exports, and
    // imported packages' tests are left out.
    let exported: Vec<&str> = program
        .funcs
        .iter()
        .filter(|f| f.export)
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(exported, ["main"]);
    let tests = load(&dir.join("main.ayu"), ayu::Mode::Test).unwrap();
    let results = ayu::runtime::run_tests(&ayu::generate_tests(&tests), "");
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["areas add up"]);
    // A directory is a package: its files share their private items, and its
    // imports resolve from the project root.
    let lib = load(&dir.join("geometry"), ayu::Mode::Test).unwrap();
    let results = ayu::runtime::run_tests(&ayu::generate_tests(&lib), "");
    assert_eq!(results.len(), 1);
    assert!(results[0].failure.is_none(), "{:?}", results[0].failure);
}

/// `x.with(f: ...)` of a struct of another package, where `x.f = ...` is
/// written too: the struct is `pub` and hides nothing.
#[test]
fn with_changes_a_struct_of_another_package() {
    let root = std::env::temp_dir().join(format!("ayu-packages-with-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("lib")).unwrap();
    std::fs::write(root.join("ayu.toml"), "").unwrap();
    std::fs::write(
        root.join("lib/lib.ayu"),
        "pub struct Rod derives With { name: String, grams: Int, parts: Array[Part] }\n\
         pub struct Part derives With { cm: Int }\n\
         pub struct Page[T] derives With { at: Int, items: Array[T] }\n\
         pub struct Card = Rod pick(name, grams) derives With\n\
         pub struct Job[T, e] derives With { n: Int, run: fn(T) -> T with e }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("main.ayu"),
        "import \"lib\"\n\
         pub fn main() -> Int {\n  \
         let rod = lib.Rod { name: \"a\", grams: 90, parts: [lib.Part { cm: 1 }] }\n  \
         let other = rod.with(grams: rod.grams + 5, parts: [lib.Part { cm: 2 }.with(cm: 40)])\n  \
         let page = lib.Page { at: 1, items: [rod] }.with(items: [rod, other])\n  \
         let card = lib.Card.from(other).with(name: \"long\")\n  \
         let job = lib.Job { n: 1, run: fn(n: Int) -> Int { n } }.with(n: 3).with(run: fn(n: Int) -> Int { n * 100000000 })\n  \
         (job.run)(job.n) + rod.grams * 10000 + other.grams * 100 + other.parts[0].cm + page.items.len() + card.name.len()\n}\n",
    )
    .unwrap();
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        run(&ayu::generate(&program), "main", &[], false).unwrap().0,
        Some(3 * 100000000 + 90 * 10000 + 95 * 100 + 40 + 2 + 4)
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn package_errors_name_the_problem() {
    let root = std::env::temp_dir().join(format!("ayu-packages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "lib/lib.ayu",
        "pub fn shown() -> Int = hidden()\nfn hidden() -> Int = 1\nenum Secret { S }\n\
         pub struct Box { n: Int }\n\
         impl Box {\n  pub fn new(n: Int) -> Box = Box { n: n }\n  pub fn get(self) -> Int = self.twice() / 2\n  \
         fn twice(self) -> Int = self.n * 2\n  fn make() -> Box = Box { n: 0 }\n}\n",
    );
    write("a/a.ayu", "import \"b\"\npub fn fa() -> Int = 1\n");
    write("b/b.ayu", "import \"a\"\npub fn fb() -> Int = 1\n");
    let err = |src: &str| {
        write("main.ayu", src);
        match load(&root.join("main.ayu"), ayu::Mode::Build) {
            Ok(_) => panic!("expected an error"),
            Err(e) => e,
        }
    };
    let e = err("import \"lib\"\npub fn main() -> Int = lib.hidden()");
    assert!(e.ends_with("main.ayu:2:24: unknown function 'lib.hidden' ('hidden' is not `pub` in the package \"lib\")"), "{e}");
    let e = err("import \"lib\"\nfn f() -> Int = match lib.S { _ => 0 }");
    assert!(e.contains("'S' is not `pub`"), "{e}");
    // A method of a type's own impl is the package's unless it is `pub`.
    let e = err("import \"lib\"\npub fn main() -> Int = lib.Box.new(3).twice()");
    assert!(
        e.ends_with("main.ayu:2:38: 'twice' is not `pub` in the package \"lib\", so only its own code calls it"),
        "{e}"
    );
    let e = err("import \"lib\"\npub fn main() -> Int = lib.Box.make().get()");
    assert!(
        e.contains("'make' is not `pub` in the package \"lib\""),
        "{e}"
    );
    let e = err("import \"lib\"\npub fn main() -> Int = shown()");
    assert!(e.contains("unknown function 'shown'"), "{e}");
    let e = err("import \"a\"\npub fn main() -> Int = a.fa()");
    assert!(
        e.contains("b/b.ayu:1:1: import cycle: \"a\" imports \"b\" imports \"a\""),
        "{e}"
    );
    let e = err("import \"nope\"");
    assert!(e.contains("package \"nope\" not found"), "{e}");
    let e = err("import \"github.com/someone/ayu-json\" as json");
    assert!(
        e.contains(
            "is not a dependency of this project: run `ayu get github.com/someone/ayu-json`"
        ),
        "{e}"
    );
    let e = err("import \"lib\"\nfn f(lib: Int) -> Int = lib");
    assert!(e.contains("'lib' is an imported package"), "{e}");
    let e = err("import \"lib\"\nimport \"a/lib\"");
    assert!(e.contains("'lib' already names the package \"lib\""), "{e}");
    let e = err("import \"../x\"");
    assert!(e.contains("is not a package path"), "{e}");
    // Fine: a program that uses only what is public.
    write(
        "main.ayu",
        "import \"lib\"\npub fn main() -> Int = lib.shown() + lib.Box.new(3).get()",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    assert_eq!(
        run(&ayu::generate(&program), "main", &[], false).unwrap().0,
        Some(4)
    );
    let _ = std::fs::remove_dir_all(&root);
    // A program given as text has no directory to import from.
    assert!(compile_err("import \"lib\"").contains("cannot import packages"));
}

#[test]
fn modules_are_fetched_with_ayu_get() {
    use std::path::Path;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("ayu-modules-{}", std::process::id()));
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
    let release = |dir: &Path, tag: &str| {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", tag]);
        git(dir, &["tag", "-f", tag]);
    };
    // ayu-text v1.0.0 and v1.1.0, with a package of its own imported by directory.
    let text = mirror.join("github.com/someone/ayu-text");
    std::fs::create_dir_all(&text).unwrap();
    git(&text, &["init", "-q"]);
    write(
        &text.join("text.ayu"),
        "import \"util\"\npub fn shout(s: String) -> String = util.bang(\"<\" + s + \">\")\n",
    );
    write(
        &text.join("util/util.ayu"),
        "pub fn bang(s: String) -> String = s + \"!\"\n",
    );
    release(&text, "v1.0.0");
    write(
        &text.join("util/util.ayu"),
        "pub fn bang(s: String) -> String = s + \"!!\"\n",
    );
    release(&text, "v1.1.0");
    // ayu-greet v0.1.0 requires ayu-text v1.1.0.
    let greet = mirror.join("github.com/someone/ayu-greet");
    std::fs::create_dir_all(&greet).unwrap();
    git(&greet, &["init", "-q"]);
    write(
        &greet.join("ayu.toml"),
        "[dependencies]\n\"github.com/someone/ayu-text\" = \"v1.1.0\"\n",
    );
    write(
        &greet.join("greet.ayu"),
        "import \"github.com/someone/ayu-text\" as text\npub fn hello(n: String) -> String = text.shout(\"hello \" + n)\n",
    );
    release(&greet, "v0.1.0");

    let app = base.join("app");
    write(
        &app.join("ayu.toml"),
        "[package]\nname = \"app\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
    );
    write(
        &app.join("main.ayu"),
        "import \"github.com/someone/ayu-greet\" as greet\nimport \"github.com/someone/ayu-text/util\"\npub fn main() with Stdio {\n  print(greet.hello(\"ayu\"))\n  print(util.bang(\"x\"))\n}\n",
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
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(
        !ok && out.contains("run `ayu get github.com/someone/ayu-greet`"),
        "{out}"
    );
    // The project asks for ayu-text v1.0.0, ayu-greet for v1.1.0: the build
    // list takes the higher one (minimal version selection).
    let (ok, out) = ayu(&[
        "get",
        "github.com/someone/ayu-text@v1.0.0",
        "github.com/someone/ayu-greet",
    ]);
    assert!(ok, "{out}");
    assert_eq!(
        out,
        "github.com/someone/ayu-greet v0.1.0  (pure)\ngithub.com/someone/ayu-text v1.1.0  (pure)\n"
    );
    let toml = std::fs::read_to_string(app.join("ayu.toml")).unwrap();
    assert!(toml.ends_with("[dependencies]\n\"github.com/someone/ayu-text\" = \"v1.0.0\"\n\"github.com/someone/ayu-greet\" = \"v0.1.0\"\n"), "{toml}");
    let lock = std::fs::read_to_string(app.join("ayu.lock")).unwrap();
    assert_eq!(lock.matches("[[module]]").count(), 2, "{lock}");
    assert_eq!(
        ayu(&["run", "main.ayu"]),
        (true, "<hello ayu>!!\nx!!\n".to_string())
    );
    // A fresh machine fetches what the lock lists.
    std::fs::remove_dir_all(base.join("home")).unwrap();
    assert_eq!(
        ayu(&["run", "main.ayu"]),
        (true, "<hello ayu>!!\nx!!\n".to_string())
    );
    // A tag moved to other contents no longer matches the lock.
    write(
        &greet.join("greet.ayu"),
        "pub fn hello(n: String) -> String = n\n",
    );
    release(&greet, "v0.1.0");
    std::fs::remove_dir_all(base.join("home")).unwrap();
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok && out.contains("does not match ayu.lock"), "{out}");
    // ayu.toml asking for more than the lock has.
    write(
        &app.join("ayu.toml"),
        "[dependencies]\n\"github.com/someone/ayu-text\" = \"v1.2.0\"\n",
    );
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(
        !ok && out.contains("but ayu.lock does not have it: run `ayu get`"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn large_programs_compile() {
    // The instantiation limit is for generic code, not for the program's own
    // functions: 12,000 of them used to hit it.
    let mut src = String::new();
    for i in 0..12_000 {
        src += &format!("fn f{i}(x: Int) -> Int = x + {i}\n");
    }
    src += "pub fn main() -> Int = f11999(1)\n";
    assert_eq!(call(&src, "main", &[]), Some(12_000));
}

#[test]
fn executables_run_main_with_their_arguments() {
    let dir = std::env::temp_dir().join(format!("ayu-exe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("hello.ayu");
    std::fs::write(
        &program,
        r#"
pub fn main() with Stdio, Env, Spawn {
  for a in args() { print("arg ${a}") }
  let t = spawn square(7)
  print(t.join().unwrap_or(0))
  if args().len() > 2 { assert(false) }
}
fn square(n: Int) -> Int = n * n
"#,
    )
    .unwrap();
    let exe = dir.join("hello");
    let (ok, _, err) = ayu_cli(&[
        "build",
        program.to_str().unwrap(),
        "--exe",
        "-o",
        exe.to_str().unwrap(),
    ]);
    assert!(ok && err.contains("runs `main`"), "{err}");
    // Run from elsewhere, with arguments that look like ayu's own.
    let run = |args: &[&str]| {
        std::process::Command::new(&exe)
            .args(args)
            .current_dir(std::env::temp_dir())
            .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
            .output()
            .unwrap()
    };
    let out = run(&["run", "two words"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "arg run\narg two words\n49\n"
    );
    let out = run(&["a", "b", "c"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("error: assertion failed at 6:25 in 'main'"),
        "{out:?}"
    );
    // Building from an executable replaces the module it carries.
    let (ok, _, err) = ayu_cli(&[
        "build",
        program.to_str().unwrap(),
        "--exe",
        "--runner",
        exe.to_str().unwrap(),
        "-o",
        dir.join("again").to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    assert_eq!(
        std::fs::metadata(dir.join("again")).unwrap().len(),
        std::fs::metadata(&exe).unwrap().len()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_runs_the_commands_as_tools() {
    use std::io::{BufRead, Write};
    let dir = std::env::temp_dir().join(format!("ayu-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("m.ayu"),
        r#"
fn abs(x: Int) -> Int
  requires x > -100
  ensures result >= 0
= if x < 0 { 0 - x } else { x }

pub fn main() with Stdio {
  let y: Int = ?later
  print(abs(y))
}

test "abs" { assert_eq(abs(0 - 3), 3) }
"#,
    )
    .unwrap();
    let mut child = Spawned::new(
        std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg("mcp")
            .current_dir(&dir)
            .env("AYU_NO_CACHE", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped()),
    );
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id: u32, tool: &str, args: &str| -> String {
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{tool}","arguments":{args}}}}}"#
        )
        .unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let reply = ayu::json::parse(&line).unwrap();
        let result = reply.get("result").expect(&line);
        let Some(ayu::json::Value::Arr(content)) = result.get("content") else {
            panic!("{line}")
        };
        content[0]
            .get("text")
            .and_then(|t| t.as_str())
            .unwrap()
            .to_string()
    };
    let check = ask(1, "check", r#"{"path":"m.ayu"}"#);
    assert!(check.contains(r#""name":"later""#), "{check}");
    let symbols = ask(2, "symbols", r#"{"path":"m.ayu"}"#);
    assert!(
        symbols.starts_with(r#"[{"name":"abs","signature":"fn abs(x: Int) -> Int requires x > -100 ensures result >= 0","capabilities":[],"requires":["x > -100"],"ensures":["result >= 0"]"#),
        "{symbols}"
    );
    assert!(!symbols.contains("Eq.eq"), "{symbols}");
    let test = ask(3, "test", r#"{"path":"m.ayu","filter":"abs"}"#);
    assert!(test.contains(r#""result":"pass""#), "{test}");
    let caps = ask(4, "caps", r#"{"path":"m.ayu"}"#);
    assert!(caps.contains("with Stdio"), "{caps}");
    let endpoints = ask(6, "endpoints", r#"{"path":"m.ayu"}"#);
    assert!(endpoints.contains(r#""endpoints""#), "{endpoints}");
    let z3 = std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if z3 {
        let coverage = ask(5, "coverage", r#"{"path":"m.ayu"}"#);
        assert!(coverage.contains(r#""coverage":["#), "{coverage}");
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn web_builds_run_in_javascript() {
    let dir = std::env::temp_dir().join(format!("ayu-web-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Programs that need what a page does not have are rejected when built.
    for (program, why) in [
        ("examples/http.ayu", "it uses the capability Net"),
        ("examples/chan.ayu", "it uses threads"),
    ] {
        let out = dir.join("rejected");
        let (ok, _, err) = ayu_cli(&[
            "build",
            program,
            "--target",
            "web",
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(!ok && err.contains(why), "{program}: {err}");
    }
    let program = dir.join("app.ayu");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        &program,
        r#"
fn half(n: Int) -> Int
  requires n % 2 == 0
= n / 2

pub fn main() -> Int with Stdio {
  print("héllo ${half(8)}")
  print(3 * 7)
  half(10)
}

pub fn bad() -> Int = half(3)
"#,
    )
    .unwrap();
    let out = dir.join("site");
    let (ok, _, err) = ayu_cli(&[
        "build",
        program.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    for file in ["index.html", "page.js", "page.css", "ayu.js", "app.wasm"] {
        assert!(out.join(file).is_file(), "{file} is missing");
    }
    let page = std::fs::read_to_string(out.join("page.js")).unwrap();
    assert!(
        page.contains(r#"const source = "./app.wasm";"#) && page.contains("if (false)"),
        "{page}"
    );
    // Run the module with the page's runtime, under Node if it is installed.
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web build");
        return;
    }
    std::fs::write(
        out.join("run.mjs"),
        r#"
import { run } from "./ayu.js";
import { readFileSync } from "node:fs";
const lines = [];
const wasm = readFileSync(new URL("./app.wasm", import.meta.url));
lines.push(`=> ${await run(wasm, { print: (t) => lines.push(t) })}`);
// The module's sites are in app.sites, fetched to explain the failure.
const fetch = async (url) => new Response(readFileSync(new URL(url, import.meta.url)));
try {
  await run(wasm, { entry: "bad", sites: "./app.sites", fetch });
} catch (e) {
  lines.push(`${e.name}: ${e.message}`);
}
console.log(lines.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("run.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    assert!(
        node.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    assert_eq!(
        stdout.trim(),
        "héllo 4\n21\n=> 5\nAyuFailure: precondition failed at 3:3: 'half' requires n % 2 == 0; the caller passed arguments that break it"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn web_apps_draw_pages_and_handle_events() {
    // The logic of a web app runs under `ayu test`, without a page.
    // The site's apps are too: the editors' bar (site/controls), the tour's
    // navigation (site/lessons), the playground page (site/play) and the
    // benchmarks page (site/bench).
    for example in [
        "examples/counter.ayu",
        "examples/todo",
        "site/controls",
        "site/lessons",
        "site/play",
        "site/bench",
    ] {
        let (ok, out, err) = ayu_cli(&["test", example]);
        assert!(ok, "{example}: {out}{err}");
    }
    // What todo's operations do to its rows is proved (SPEC §10.8).
    let (ok, out, err) = ayu_cli(&["check", "--verify", "examples/todo"]);
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("proved: ensures result.items.len() == self.items.len()"),
        "{out}"
    );
    // The pages it reaches, written out (SPEC §10.4, `ayu screens`).
    let shots = std::env::temp_dir().join(format!("ayu-screens-{}", std::process::id()));
    let (ok, out, err) = ayu_cli(&[
        "screens",
        "examples/todo",
        "--text",
        "milk",
        "--depth",
        "4",
        "-o",
        shots.to_str().unwrap(),
    ]);
    assert!(
        ok && out.starts_with("7 screens within 4 steps: "),
        "{out}{err}"
    );
    let text = std::fs::read_to_string(shots.join("screens.txt")).unwrap();
    assert!(
        text.contains("screen 3: type \"milk\" into input \"What needs doing?\", click button \"add\"\n<div class=\"todo\">"),
        "{text}"
    );
    let page = std::fs::read_to_string(shots.join("index.html")).unwrap();
    assert!(page.contains("<h1>todo: 7 screens</h1>"), "{page}");
    let (ok, _, err) = ayu_cli(&["screens", "examples/fib.ayu", "-o", shots.to_str().unwrap()]);
    assert!(!ok && err.contains("ayu screens needs a web app"), "{err}");
    let _ = std::fs::remove_dir_all(&shots);
    // `view` is pure; only std/browser draws.
    let (_, caps, _) = ayu_cli(&["caps", "examples/counter.ayu"]);
    for line in ["Counter.add", "view"] {
        let l = caps
            .lines()
            .find(|l| l.split_whitespace().next() == Some(line));
        assert_eq!(
            l.map(|l| l.split_whitespace().nth(1)),
            Some(Some("pure")),
            "{caps}"
        );
    }
    // (The columns are as wide as the longest name, which is std's to change.)
    assert!(
        caps.lines().any(|l| {
            l.split_whitespace().collect::<Vec<_>>() == ["main", "with", "Dom", "(exported)"]
        }),
        "{caps}"
    );
    // An operation with another capability does not fit the page.
    let dir = std::env::temp_dir().join(format!("ayu-app-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("bad.ayu");
    let src = std::fs::read_to_string("examples/counter.ayu")
        .unwrap()
        .replace(
            "fn add(self, by: Int) -> Counter =",
            "fn add(self, by: Int) -> Counter with Stdio =",
        );
    std::fs::write(&bad, src).unwrap();
    let (ok, _, err) = ayu_cli(&["check", bad.to_str().unwrap()]);
    assert!(!ok && err.contains("with Stdio"), "{err}");
    std::fs::write(
        dir.join("std.ayu"),
        "import \"std/nope\"\npub fn main() {}\n",
    )
    .unwrap();
    let (ok, _, err) = ayu_cli(&["check", dir.join("std.ayu").to_str().unwrap()]);
    assert!(
        !ok && err.contains(
            "there is no standard package \"std/nope\"; the standard packages are std/args, std/auth, std/base64, std/browser, std/config, std/csv"
        ),
        "{err}"
    );
    // The page, driven as a browser would, under Node if it is installed.
    let out = dir.join("todo-web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        "examples/todo",
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    let page = std::fs::read_to_string(out.join("page.js")).unwrap();
    assert!(page.contains("if (true)"), "an app page starts the app");
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const app = await start(readFileSync(new URL("./todo.wasm", import.meta.url)), null);
const lines = [app.html()];
// Handlers in page order: 0 the input, 1 add, then the rows, then clear done.
app.dispatch(0, "milk");
app.dispatch(1);
app.dispatch(0, "eggs 🥚");
app.dispatch(1);
app.dispatch(2);
lines.push(app.html());
app.dispatch(4);
lines.push(app.html());
// An input's value of any length reaches the program whole.
const long = "a".repeat(5000) + "🥚";
app.dispatch(0, long);
app.dispatch(1);
lines.push(String(app.html().includes(`[ ] ${long}<`)));
console.log(lines.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    assert!(
        node.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{stdout}");
    assert_eq!(lines[3], "true", "a long value is cut");
    assert!(lines[0].contains("<ul></ul><p>0 left "), "{}", lines[0]);
    assert!(
        lines[1].contains(
            r#"<li class="done"><button type="button" onclick="2">[x] milk</button></li><li class=""><button type="button" onclick="3">[ ] eggs 🥚</button></li>"#
        ),
        "{}",
        lines[1]
    );
    assert!(lines[1].contains("1 left"), "{}", lines[1]);
    assert!(
        lines[2].contains(
            r#"<ul><li class=""><button type="button" onclick="2">[ ] eggs 🥚</button></li></ul>"#
        ),
        "{}",
        lines[2]
    );
    // Keyed children (`$for ... key t.id`) keep their nodes when the list
    // changes order: drawn by ayu.js on a small stand-in for the DOM. (The
    // whole runtime: a page whose updates are compiled gets one without
    // `draw`.)
    std::fs::write(out.join("ayu-full.js"), ayu::web::RUNTIME).unwrap();
    std::fs::write(
        out.join("keys.mjs"),
        r#"
import { draw } from "./ayu-full.js";
class Node_ {
  constructor(tag, text) { this.tag = tag; this.data = text; this.childNodes = []; this.parentNode = null; }
  appendChild(c) { return this.insertBefore(c, null); }
  insertBefore(c, ref) {
    if (c.parentNode) c.parentNode.removeChild(c);
    const i = ref ? this.childNodes.indexOf(ref) : this.childNodes.length;
    this.childNodes.splice(i, 0, c);
    c.parentNode = this;
    return c;
  }
  removeChild(c) { this.childNodes.splice(this.childNodes.indexOf(c), 1); c.parentNode = null; return c; }
  replaceChild(c, old) { this.insertBefore(c, old); return this.removeChild(old); }
  get tagName() { return this.tag?.toUpperCase(); }
  setAttribute(name, value) { (this.attrs ??= {})[name] = value; }
  removeAttribute(name) { delete this.attrs?.[name]; }
  addEventListener() {}
  // As a browser's: an option's value is its attribute, else its text; a
  // select's is the value of the option chosen, and setting it chooses one
  // of the options it has.
  get value() {
    if (this.tag === "option") return this.attrs?.value ?? this.childNodes.map((c) => c.data).join("");
    if (this.tag === "select") return this.chosen?.value ?? "";
    return this.typed ?? "";
  }
  set value(v) {
    if (this.tag === "option") this.setAttribute("value", v);
    else if (this.tag === "select") this.chosen = this.childNodes.find((o) => o.value === v);
    else this.typed = v;
  }
}
globalThis.document = {
  createElement: (tag) => new Node_(tag),
  createTextNode: (text) => new Node_(undefined, text),
};
const li = (key, text) => ({ tag: "li", key, attrs: {}, events: {}, children: [{ text }] });
const mount = new Node_("ul");
const first = [li("1", "a"), li("2", "b"), li("3", "c")];
draw(mount, [], first, () => {});
const [a, b, c] = mount.childNodes;
const second = [li("3", "c"), li("1", "a!")];
draw(mount, first, second, () => {});
const kept = mount.childNodes[0] === c && mount.childNodes[1] === a;
const texts = mount.childNodes.map((n) => n.childNodes[0].data).join(",");
console.log(`${kept} ${mount.childNodes.length} ${texts} ${b.parentNode === null}`);
// Lists reordered at random, with children added and taken away, come out
// in order with each kept child's node; and swapping two rows of a thousand
// moves two nodes, not those between (the children already in order stay).
let seed = 7;
const rand = (n) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % n; };
let ok = true;
let olds = [];
const list = new Node_("ul");
let fresh = 0;
for (let round = 0; round < 200; round++) {
  const keys = olds.map((o) => o.key).filter(() => rand(5) > 0);
  for (let i = keys.length - 1; i > 0; i--) { if (rand(3) === 0) { const j = rand(i + 1); [keys[i], keys[j]] = [keys[j], keys[i]]; } }
  for (let n = rand(4); n > 0; n--) keys.splice(rand(keys.length + 1), 0, `n${fresh++}`);
  const news = keys.map((k) => li(k, k));
  const nodeOf = new Map(olds.map((o, i) => [o.key, list.childNodes[i]]));
  draw(list, olds, news, () => {});
  ok &&= list.childNodes.length === keys.length
    && list.childNodes.every((n, i) => n.childNodes[0].data === keys[i] && (!nodeOf.has(keys[i]) || nodeOf.get(keys[i]) === n));
  olds = news;
}
const rows = Array.from({ length: 1000 }, (_, i) => li(`${i}`, `${i}`));
const table = new Node_("tbody");
draw(table, [], rows, () => {});
const swapped = [...rows];
[swapped[1], swapped[998]] = [swapped[998], swapped[1]];
let moves = 0;
const insert = table.insertBefore.bind(table);
table.insertBefore = (c, ref) => { moves++; return insert(c, ref); };
draw(table, rows, swapped, () => {});
const order = table.childNodes.map((n) => n.childNodes[0].data);
console.log(`${ok} ${order[1]} ${order[998]} ${moves}`);
// A select's value names one of its options, so it is set after them; an
// option's value is its attribute, even "".
const option = (value, text) => ({ tag: "option", attrs: { value }, events: {}, children: [{ text }] });
const select = (value, options) => [{ tag: "select", attrs: { value }, events: {}, children: options }];
const form = new Node_("form");
const one = select("2", [option("", "Pick…"), option("1", "one"), option("2", "two")]);
draw(form, [], one, () => {});
const s1 = form.childNodes[0];
const before = s1.value;
const three = select("3", [option("", "Pick…"), option("3", "three")]);
draw(form, one, three, () => {});
console.log(`${before} ${JSON.stringify(s1.childNodes[0].value)} ${form.childNodes[0].value}`);
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("keys.mjs"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&node.stdout).trim(),
        "true 2 c,a! true\ntrue 998 1 2\n2 \"\" 3",
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    // An app given `.js(op)` asks the page's JavaScript to do
    // things (`browser.to_js`), and hears back, each in a type of
    // its own, as JSON.
    let js_app = dir.join("withjs.ayu");
    std::fs::write(
        &js_app,
        r#"
import "std/browser"
import "std/html"
import "std/json"
import "std/url"

// What the JavaScript is to do, and what it says.
enum ToPage derives Json { Hello, Work(how: String) }
enum FromPage derives Json { Done(text: String, ms: Int) }

struct Bar { running: Bool, status: String }

impl Bar {
  fn run(self) -> Bar with Dom {
    browser.to_js(Work(how: "fast"))
    Bar { running: true, status: "running" }
  }

  fn heard(self, sent: FromPage) -> Bar = match sent {
    Done(text, ms) => Bar { running: false, status: "${text} in ${ms} ms" }
  }
}

fn view(b: Bar) -> html.Html[Bar] = <div><button onclick=${b.run()}>Run</button><span>${b.status}</span></div>

fn opened(b: Bar, _: url.Url) -> Bar with Dom {
  browser.to_js(Hello)
  b
}

pub fn main() -> browser.App[Bar] with Dom = browser.page_app(Bar { running: false, status: "" }, view, opened).js(Bar.heard)

test "it runs, then hears back" with Dom {
  let page = browser.trial(Bar { running: false, status: "" }, view, opened, "/").click("Run")
  assert(page.value().running)
  assert_eq(page.did().len(), 2)
  assert_eq(page.act(fn(b) { b.heard(Done(text: "ok", ms: 3)) }).value().status, "ok in 3 ms")
}
"#,
    )
    .unwrap();
    let (ok, out_, err) = ayu_cli(&["test", js_app.to_str().unwrap()]);
    assert!(ok, "{out_}{err}");
    // Its pages.
    let shots = dir.join("withjs-screens");
    let (ok, out_, err) = ayu_cli(&[
        "screens",
        js_app.to_str().unwrap(),
        "-o",
        shots.to_str().unwrap(),
    ]);
    assert!(
        ok && out_.starts_with("2 screens within 3 steps"),
        "{out_}{err}"
    );
    let text = std::fs::read_to_string(shots.join("screens.txt")).unwrap();
    assert!(
        text.contains(
            "screen 2: click button \"Run\"\n<div><button>Run</button><span>running</span></div>"
        ),
        "{text}"
    );
    let js_out = dir.join("withjs-web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        js_app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        js_out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    std::fs::write(
        js_out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const seen = [];
const app = await start(readFileSync(new URL("./withjs.wasm", import.meta.url)), null, {
  onEmit: (message, app) => {
    seen.push(JSON.stringify(message));
    // Answering at once is allowed: the event that asked is done.
    if (message.type === "Work") app.send({ type: "Done", value: { text: `ran ${message.value.how} ✓`, ms: 12 } });
  },
});
app.dispatch(0);
const first = app.html();
// What does not read as the app's type is refused, and the app goes on.
const refused = [];
for (const wrong of [{ type: "Dne", value: {} }, { type: "Done", value: { text: 1, ms: 2 } }, "Done"]) {
  try { app.send(wrong); } catch (e) { refused.push(e.message); }
}
app.send({ type: "Done", value: { text: "x".repeat(5000), ms: 1 } });
console.log(`${seen.join(" ")} | ${first} | ${app.html().length}`);
console.log(refused.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(js_out.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.first().copied().unwrap_or(""),
        "{\"type\":\"Hello\"} {\"type\":\"Work\",\"value\":{\"how\":\"fast\"}} | <div><button onclick=\"0\">Run</button><span>ran fast ✓ in 12 ms</span></div> | 5064",
        "{stdout}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    assert_eq!(lines.len(), 4, "{stdout}");
    for line in &lines[1..] {
        assert!(
            line.starts_with("the app refused what was sent: "),
            "{line}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn programs_use_files_arguments_clocks_and_randomness() {
    let dir = std::env::temp_dir().join(format!("ayu-io-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("io.ayu");
    std::fs::write(
        &program,
        r#"
pub fn main() with Stdio, Fs, Env, Clock, Random {
  let xs = args()
  print("args ${xs.join("|")}")
  print(match env_var("AYU_IO_TEST") { Some(v) => "var ${v}", None => "unset" })
  let path = match xs.get(0) { Some(p) => p, None => "" }
  match write_file(path, "héllo\n") {
    Ok(_) => print("wrote ${file_exists(path)}")
    Err(e) => print(e)
  }
  match read_file(path) {
    Ok(text) => print("read ${text.trim()}")
    Err(e) => print(e)
  }
  match read_file(path + ".missing") {
    Ok(_) => print("??")
    Err(e) => print("missing ${e.contains("missing")}")
  }
  match read_dir(path + ".d") {
    Ok(names) => print("listed ${names.join(",")}")
    Err(e) => print(e)
  }
  match read_dir(path + ".missing") {
    Ok(_) => print("??")
    Err(e) => print("no dir ${e.contains("missing")}")
  }
  let t = Instant.now()
  let _ = sleep(Duration.ms(5))
  print("slept ${t.elapsed() >= Duration.ms(5)} ${Time.now().as_unix_ms() > 1700000000000}")
  print("rolled ${random_int(1, 7)}")
}
"#,
    )
    .unwrap();
    let data = dir.join("data.txt");
    // A directory to list: files and a directory, sorted by their bytes.
    let listed = dir.join("data.txt.d");
    std::fs::create_dir_all(listed.join("sub")).unwrap();
    for f in ["b.ayu", "a.txt", "B"] {
        std::fs::write(listed.join(f), "").unwrap();
    }
    let rec = dir.join("io.ayurec");
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .env("AYU_NO_CACHE", "1")
            .env("AYU_IO_TEST", "✓ set")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let record = format!("--record={}", rec.display());
    let (ok, out, err) = run(&[
        "run",
        program.to_str().unwrap(),
        &record,
        "--",
        data.to_str().unwrap(),
        "two words",
    ]);
    assert!(ok, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], format!("args {}|two words", data.display()));
    assert_eq!(
        &lines[1..8],
        [
            "var ✓ set",
            "wrote true",
            "read héllo",
            "missing true",
            "listed B,a.txt,b.ayu,sub",
            "no dir true",
            "slept true true"
        ]
    );
    let roll: i64 = lines[8].strip_prefix("rolled ").unwrap().parse().unwrap();
    assert!((1..7).contains(&roll), "{roll}");
    assert_eq!(std::fs::read_to_string(&data).unwrap(), "héllo\n");
    // A replay answers from the recording: the same roll and the same file,
    // which it neither reads nor writes.
    std::fs::remove_file(&data).unwrap();
    std::fs::remove_dir_all(&listed).unwrap();
    let (ok, replayed, err) = ayu_cli(&["replay", rec.to_str().unwrap()]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(replayed, out);
    assert!(!data.exists(), "the replay wrote the file");
    // A page has randomness and the clock, but cannot sleep or read files.
    let (ok, _, err) = ayu_cli(&[
        "build",
        program.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        dir.join("web").to_str().unwrap(),
    ]);
    assert!(!ok && err.contains("it calls sleep,"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn programs_may_replace_prelude_functions() {
    // Its own `args` replaces the prelude's, and the rest of the prelude
    // (`List`, `join`) stays.
    let src = r#"
fn args() -> List[String] = ["mine"].to_list()
pub fn main() with Stdio {
  print(args().join(","))
  print([1, 2].to_list().len())
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["mine", "2"]);
}

#[test]
fn prelude_names_a_program_defines_replace_only_what_uses_them() {
    // Its own `Node` and `Map` leave out the prelude's Map, but not `List`.
    let src = r#"
enum Tree { Leaf, Node(Tree, Int, Tree) }
struct Map { w: Int }
fn sum(t: Tree) -> Int = match t { Leaf => 0, Node(l, x, r) => sum(l) + x + sum(r) }
pub fn main() with Stdio {
  print(sum(Node(Leaf, 2, Node(Leaf, 3, Leaf))))
  print(Map { w: 4 }.w)
  print("${[1, 2, 3].to_list().len()} ${[1, 2].to_list()}")
}
"#;
    assert_eq!(lines(src), ["5", "4", "3 [1, 2]"]);
}

/// A program's own `Range` or `List` is what its own names mean; the
/// prelude's functions and imported packages keep the prelude's.
#[test]
fn a_program_may_define_names_the_prelude_has() {
    // `to_array` walks the list with `for`, and the prelude's `Range`
    // stays for it.
    let src = r#"
enum Range { A, B }
fn size(r: Range) -> Int = match r { A => 1, B => 2 }
pub fn f() -> Int {
  let m: Map[String, Int] = Map.new().insert("a", 10)
  var t = 0
  for (_, v) in m {
    t = t + v
  }
  t + [1, 2, 3].len() + size(B)
}
"#;
    assert_eq!(call(src, "f", &[]), Some(15));

    let dir = std::env::temp_dir().join(format!("ayu-own-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("lib/lib.ayu"),
        r#"
pub fn total(n: Int) -> Int {
  var t = 0
  for i in 0..n {
    t = t + i
  }
  for x in [10, 20] {
    t = t + x
  }
  let r: Range = 0..3
  t + r.len() + [1, 2, 3].len()
}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ayu"),
        r#"
import "lib"

enum Range { A, B }
enum List { Nil, Cons(Int, List) }

pub fn main() with Stdio {
  print(lib.total(4))
  print(match Cons(1, Nil) { Cons(n, _) => n, Nil => 0 })
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["run", dir.join("main.ayu").to_str().unwrap()]);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "{err}");
    // 0 + 1 + 2 + 3, 10 + 20, 3 and 3.
    assert_eq!(out, "42\n1\n");
}

/// `env_vars()` lists every environment variable, sorted by name.
#[test]
fn env_vars_lists_the_environment() {
    let file = std::env::temp_dir().join(format!("ayu-env-vars-{}.ayu", std::process::id()));
    std::fs::write(
        &file,
        "pub fn main() with Env, Stdio {\n  for (k, v) in env_vars() {\n    if k.starts_with(\"AYU_TEST_\") { print(k + \"=\" + v) }\n  }\n}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap()])
        .env("AYU_TEST_B", "two words")
        .env("AYU_TEST_A", "line\nbreak")
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout, "AYU_TEST_A=line\nbreak\nAYU_TEST_B=two words\n");
}

/// `args()`, `env_vars()` and `s.split(sep)` give arrays, which an array
/// pattern takes apart.
#[test]
fn args_env_vars_and_split_give_arrays() {
    let file = std::env::temp_dir().join(format!("ayu-arrays-given-{}.ayu", std::process::id()));
    std::fs::write(
        &file,
        r#"pub fn main() with Env, Stdio {
  let given: Array[String] = args()
  match given {
    [first, ..rest] => print("${first} and ${rest.len()} more"),
    [] => print("none"),
  }
  let vars: Array[(String, String)] = env_vars()
  for (k, v) in vars.filter(fn(p: (String, String)) -> Bool { p.0.starts_with("AYU_TEST_") }) {
    print("${k}=${v}")
  }
  let parts: Array[String] = "a,,b".split(",")
  print("${parts.len()} [${parts.at(0)}] [${parts.at(1)}] [${parts.at(2)}]")
  print("${"".split(",").len()} ${"abc".split("").len()} ${"a--b--".split("--").len()}")
}
"#,
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap(), "--", "x y", "z", ""])
        .env("AYU_TEST_ONE", "1")
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "x y and 2 more\nAYU_TEST_ONE=1\n3 [a] [] [b]\n1 1 3\n",
        "{out:?}"
    );
}

#[test]
fn each_package_is_compiled_with_its_own_language_version() {
    use std::path::Path;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("ayu-lang-version-{}", std::process::id()));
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
    let release = |dir: &Path, tag: &str| {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", tag]);
        git(dir, &["tag", "-f", tag]);
    };
    // ayu-old has no ayu.toml at all: it is compiled as the oldest version,
    // and the project is not warned about it.
    let old = mirror.join("github.com/someone/ayu-old");
    std::fs::create_dir_all(&old).unwrap();
    git(&old, &["init", "-q"]);
    write(
        &old.join("old.ayu"),
        "pub fn twice(n: Int) -> Int = n * 2\n",
    );
    release(&old, "v1.0.0");
    // ayu-new v1.0.0 says 0.1; v2.0.0 needs a newer compiler.
    let new = mirror.join("github.com/someone/ayu-new");
    std::fs::create_dir_all(&new).unwrap();
    git(&new, &["init", "-q"]);
    write(&new.join("ayu.toml"), "[package]\nayu = \"0.1\"\n");
    write(&new.join("new.ayu"), "pub fn inc(n: Int) -> Int = n + 1\n");
    release(&new, "v1.0.0");
    write(&new.join("ayu.toml"), "[package]\nayu = \"0.2\"\n");
    release(&new, "v2.0.0");

    let app = base.join("app");
    write(
        &app.join("main.ayu"),
        "import \"github.com/someone/ayu-old\" as old\nimport \"github.com/someone/ayu-new\" as new\nimport \"lib\"\npub fn main() with Stdio {\n  print(\"${lib.half(new.inc(old.twice(20)))}\")\n}\n",
    );
    write(
        &app.join("lib/lib.ayu"),
        "pub fn half(n: Int) -> Int = n / 2\n",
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
    // `ayu get` in a project without a manifest writes one that says the version.
    let (ok, out) = ayu(&[
        "get",
        "github.com/someone/ayu-old",
        "github.com/someone/ayu-new@v1.0.0",
    ]);
    assert!(ok, "{out}");
    let toml = std::fs::read_to_string(app.join("ayu.toml")).unwrap();
    assert!(toml.starts_with("[package]\nayu = \"0.1\"\n"), "{toml}");
    assert_eq!(ayu(&["run", "main.ayu"]), (true, "20\n".to_string()));

    // A manifest that does not say: the oldest version, and a warning.
    let deps = toml.replace("[package]\nayu = \"0.1\"\n", "");
    write(
        &app.join("ayu.toml"),
        &format!("[package]\nname = \"app\"\n{deps}"),
    );
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(ok, "{out}");
    assert!(out.starts_with("20\n"), "{out}");
    assert!(
        out.contains("ayu.toml does not say which version of Ayu this package is written for, so it is compiled as 0.1, the oldest this compiler supports; add `ayu = \"0.1\"` under [package]"),
        "{out}"
    );

    // A project that needs a newer compiler stops before compiling.
    write(
        &app.join("ayu.toml"),
        &format!("[package]\nayu = \"0.2\"\n{deps}"),
    );
    let (ok, out) = ayu(&["check", "main.ayu"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains(
            "this package needs ayu 0.2; this compiler supports up to 0.1: update the compiler"
        ),
        "{out}"
    );

    // A dependency's version is its own, read from its own manifest.
    write(
        &app.join("ayu.toml"),
        &format!("[package]\nayu = \"0.1\"\n{deps}"),
    );
    let (ok, out) = ayu(&["get", "github.com/someone/ayu-new@v2.0.0"]);
    assert!(ok, "{out}");
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains(
            "github.com/someone/ayu-new v2.0.0 needs ayu 0.2; this compiler supports up to 0.1"
        ),
        "{out}"
    );

    // The changes gated by version.
    let (ok, out) = ayu(&["version", "--changes"]);
    assert!(
        ok && out.starts_with("no version-gated changes yet"),
        "{out}"
    );
    let (ok, out) = ayu(&["version"]);
    assert!(ok && out.contains("language version 0.1"), "{out}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn eprint_writes_standard_error_in_order() {
    use ayu::runtime::Value;
    let src = "pub fn main() with Stdio {\n  print(1)\n  eprint(\"no\")\n  eprint(2)\n  eprint(1.5)\n  print(\"yes\")\n}";
    assert_eq!(
        printed(src),
        [
            Value::Int(1),
            Value::Stderr("no".into()),
            Value::Stderr("2".into()),
            Value::Stderr("1.5".into()),
            Value::Str("yes".into()),
        ]
    );
    let err = compile_err("pub fn main() { eprint(\"x\") }");
    assert!(err.contains("needs the capability Stdio"), "{err}");
}

/// `std/csv` folds over a file's rows a chunk at a time (SPEC §13.6): as a
/// type and as texts, a `Stop`, a row that is not the type with the line it
/// is on, a file that is not there, and an empty one.
#[test]
fn std_csv_folds_over_a_file() {
    let (ok, out, err) = ayu_cli(&["run", "examples/csv.ayu"]);
    assert!(ok, "{err}");
    for line in [
        "seats: ok 59997",
        "rows: 20001",
        "stopped at: customer 3",
        "not the type: line 2505, field 2: seats: expected an Int, found a String",
        "no file: line 0",
        "empty: line 1: there is no first row to name the fields",
    ] {
        assert!(out.lines().any(|l| l == line), "{line}: {out}");
    }
}

/// `std/gzip` folds over a file a piece at a time (SPEC §13.6), each piece
/// going on to a reader of CSV: all the rows, a `Stop`, the limit of all
/// the pieces together, a checksum that is wrong, and a file that is not
/// there.
#[test]
fn std_gzip_folds_over_a_file() {
    let (ok, out, err) = ayu_cli(&["run", "examples/gzip.ayu"]);
    assert!(ok, "{err}");
    for line in [
        "rows: 30001, free: 10000",
        "pieces before the stop: 1",
        "with a limit: Err(the gzip stands for more than 100000 bytes)",
        "changed: Err(the gzip's checksum or length is not that of its data)",
        "written a piece at a time: true",
        "no file: the file's error",
    ] {
        assert!(out.lines().any(|l| l == line), "{line}: {out}");
    }
}

/// A limit of the HTTP server or of a database pool is more than 0: there
/// is no "0 is without limit", so a setting that is missing or misread as
/// 0 fails where it is set instead of taking the limit away (SPEC §13.6).
#[test]
fn std_limits_are_more_than_zero() {
    let dir = std::env::temp_dir().join(format!("ayu-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("limits.ayu");
    // (The number is not written in the program, so the contract is checked
    // when it runs: it is how many arguments follow the setting's name.)
    std::fs::write(
        &file,
        r#"import "std/http"
import "std/db"

pub fn main() with Stdio, Env {
  let given = args()
  let n = given.len() - 1
  let which = given.get(0).unwrap_or("")
  let server = http.server()
  let pool = db.pool(Secret.new("postgres://127.0.0.1/none"))
  if which == "head" {
    let _ = server.head_timeout(Duration.ms(n))
  } else if which == "body" {
    let _ = server.body_timeout(Duration.ms(n))
  } else if which == "write" {
    let _ = server.write_timeout(Duration.ms(n))
  } else if which == "idle" {
    let _ = server.idle_timeout(Duration.ms(n))
  } else if which == "connections" {
    let _ = server.max_connections(n)
  } else if which == "pool" {
    let _ = pool.max_connections(n)
  } else if which == "connect" {
    let _ = pool.connect_timeout(Duration.ms(n))
  } else if which == "statement" {
    let _ = pool.statement_timeout(Duration.ms(n))
  } else if which == "rows" {
    let _ = pool.max_rows(n)
  }
  print("set")
}
"#,
    )
    .unwrap();
    let path = file.to_str().unwrap();
    for which in [
        "head",
        "body",
        "write",
        "idle",
        "connections",
        "pool",
        "connect",
        "statement",
        "rows",
    ] {
        let (ok, out, err) = ayu_cli(&["run", path, "--", which]);
        assert!(
            !ok && err.contains("precondition failed") && err.contains("> 0"),
            "{which}: {out}{err}"
        );
        let (ok, out, err) = ayu_cli(&["run", path, "--", which, "one"]);
        assert!(ok && out.trim() == "set", "{which}: {out}{err}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_type_that_can_hold_a_function_without_any_closure() {
    // Dropping such a value has code that calls through the function table,
    // which the module must have even when the program makes no closure.
    let src = r#"
enum A {
  F(fn(Int) -> Int)
  N(Int)
}

fn total(xs: Array[A]) -> Int {
  var n = 0
  for x in xs {
    match x {
      N(k) => {
        n = n + k
      }
      _ => {}
    }
  }
  n
}

pub fn main() with Stdio {
  print(total([N(1), N(2)]))
}
"#;
    assert_eq!(printed(src), vec![3]);
}

/// A dependency that turns on an experimental feature needs the project to
/// turn it on too, and the error says which dependency uses which (SPEC
/// §13.9); a name the compiler does not know is an error.
#[test]
fn a_project_turns_on_the_experimental_features_of_its_dependencies() {
    use std::path::Path;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("ayu-experimental-{}", std::process::id()));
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
    let dep = mirror.join("github.com/someone/ayu-exp");
    std::fs::create_dir_all(&dep).unwrap();
    git(&dep, &["init", "-q"]);
    write(
        &dep.join("ayu.toml"),
        "[package]\nayu = \"0.1\"\n[experimental]\nfeatures = [\"otel-development\"]\n",
    );
    write(&dep.join("exp.ayu"), "pub fn one() -> Int = 1\n");
    git(&dep, &["add", "-A"]);
    git(&dep, &["commit", "-qm", "v1"]);
    git(&dep, &["tag", "v1.0.0"]);

    let app = base.join("app");
    write(
        &app.join("main.ayu"),
        "import \"github.com/someone/ayu-exp\" as exp\npub fn main() with Stdio {\n  print(\"${exp.one()}\")\n}\n",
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
    let (ok, out) = ayu(&["get", "github.com/someone/ayu-exp"]);
    assert!(ok, "{out}");
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok);
    assert!(
        out.contains("dependencies use experimental features that this project does not turn on: 'otel-development' (used by github.com/someone/ayu-exp); add them to [experimental] features in ayu.toml"),
        "{out}"
    );
    let toml = std::fs::read_to_string(app.join("ayu.toml")).unwrap();
    write(
        &app.join("ayu.toml"),
        &format!("{toml}\n[experimental]\nfeatures = [\"otel-development\"]\n"),
    );
    assert_eq!(ayu(&["run", "main.ayu"]), (true, "1\n".to_string()));
    write(
        &app.join("ayu.toml"),
        &format!("{toml}\n[experimental]\nfeatures = [\"no-such-thing\"]\n"),
    );
    let (ok, out) = ayu(&["run", "main.ayu"]);
    assert!(!ok);
    assert!(
        out.contains(
            "'no-such-thing' is not an experimental feature; the compiler knows otel-development"
        ),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// What `main` returns is the exit status (SPEC §6.1): an `Int` as it is,
/// a `Result[(), String]`'s `Err` on standard error and 1, one out of
/// range an error; another function named on the command line prints its
/// result. Standard input is read a line at a time or whole, and a test has
/// none.
#[test]
fn main_gives_the_exit_status_and_reads_standard_input() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("ayu-exit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |name: &str, src: &str, args: &[&str], input: &str| {
        let file = dir.join(name);
        std::fs::write(&file, src).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg("run")
            .arg(&file)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, out, _) = run(
        "int.ayu",
        "pub fn main() -> Int with Stdio {\n  print(\"hi\")\n  3\n}\n",
        &[],
        "",
    );
    assert_eq!((code, out.as_str()), (Some(3), "hi\n"));
    let (code, _, err) = run("big.ayu", "pub fn main() -> Int = 300\n", &[], "");
    assert_eq!(code, Some(1));
    assert!(
        err.contains("main returned 300, which is not an exit status"),
        "{err}"
    );
    let result = "pub fn main() -> Result[(), String] with Stdio {\n  match read_line() {\n    Some(name) => {\n      print(\"hello ${name}\")\n      Ok(())\n    }\n    None => Err(\"no name given\")\n  }\n}\n";
    let (code, out, _) = run("result.ayu", result, &[], "ayu\r\n");
    assert_eq!((code, out.as_str()), (Some(0), "hello ayu\n"));
    let (code, out, err) = run("result.ayu", result, &[], "");
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert_eq!(err, "no name given\n");
    let (code, out, _) = run(
        "whole.ayu",
        "pub fn main() with Stdio {\n  let first = read_line().unwrap_or(\"?\")\n  print(\"${first}|${read_input()}|${read_line().is_none()}|${stdin_is_terminal()}\")\n}\n",
        &[],
        "one\ntwo\nthree",
    );
    assert_eq!(
        (code, out.as_str()),
        (Some(0), "one|two\nthree|true|false\n")
    );
    let (code, out, _) = run(
        "other.ayu",
        "pub fn seven() -> Int = 7\npub fn main() {}\n",
        &["seven"],
        "",
    );
    assert_eq!((code, out.as_str()), (Some(0), "=> 7\n"));

    let test = dir.join("t_test.ayu");
    std::fs::write(
        &test,
        "test \"no input\" with Stdio {\n  assert_eq((read_line(), read_input(), stdout_is_terminal()), (None, \"\", false))\n}\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["test", test.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `Map.update` searches once and hands `f` the old value unshared, with
/// another of the map's values in its place meanwhile (SPEC §4): the result
/// is the same for the only entry, the first and any other; `f` sees the
/// map as it was when it holds it; and nothing leaks, values being strings.
#[test]
fn update_searches_once_and_changes_nothing_else() {
    let src = r#"
fn mark(old: Option[String]) -> String = old.unwrap_or("new") + "!"

pub fn churn(rounds: Int) -> Int {
  var total = 0
  var round = 0
  while round < rounds {
    // The only entry, then the first, the last and one in between.
    var m: Map[String, String] = Map.new()
    m = m.update("a", mark)
    m = m.update("a", mark)
    m = m.insert("b", "bee").insert("c", "sea").insert("d", "dee")
    m = m.update("a", mark).update("d", mark).update("c", mark).update("e", mark)
    total = total + m.len() + m.get_or("a", "").len() + m.get_or("c", "").len()
    round = round + 1
  }
  total
}

pub fn main() with Stdio {
  var m: Map[String, String] = Map.new()
  m = m.update("a", mark)
  print("${m}")
  m = m.update("a", mark)
  print("${m}")
  m = m.insert("b", "bee").insert("c", "sea").insert("d", "dee")
  m = m.update("a", mark).update("d", mark).update("c", mark).update("e", mark)
  print("${m}")
  // `f` holds the map: it sees the map before the update, whole.
  let seen = m
  let after = m.update("b", fn(old: Option[String]) -> String {
    "${old.unwrap_or("")} of ${seen.len()}: ${seen.get_or("b", "?")} ${seen.get_or("a", "?")}"
  })
  print(after.get_or("b", ""))
  print("${seen}")
  // A map held twice is not changed under the other holder.
  let kept = after
  let changed = after.update("a", mark)
  print("${kept.get_or("a", "")} ${changed.get_or("a", "")}")
  print(churn(3))
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"{"a": "new!"}"#,
            r#"{"a": "new!!"}"#,
            r#"{"a": "new!!!", "b": "bee", "c": "sea!", "d": "dee!", "e": "new!"}"#,
            "bee of 5: bee new!!!",
            r#"{"a": "new!!!", "b": "bee", "c": "sea!", "d": "dee!", "e": "new!"}"#,
            "new!!! new!!!!",
            "45",
        ]
    );
    let wasm = wasm_no_trace(src);
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(20), pages(20_000));
}
