//! `ayu lint`: the built-in rules, their fixes, `@allow` and `[lint]` levels.

use std::path::{Path, PathBuf};

use ayu::lint::{self, Level};

/// A fresh project directory holding `main.ayu` (and `ayu.toml`, if given).
fn project(name: &str, src: &str, toml: Option<&str>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-lint-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ayu"), src).unwrap();
    if let Some(toml) = toml {
        std::fs::write(dir.join("ayu.toml"), toml).unwrap();
    }
    dir
}

/// `(line, col, rule)` of each finding.
fn found(dir: &Path) -> Vec<(usize, usize, &'static str)> {
    lint::lint(dir)
        .unwrap()
        .iter()
        .map(|f| (f.span.line, f.span.col, f.rule.name))
        .collect()
}

/// For a program of another rule's, which writes `x = x + v` as it was written then.
const NO_LONG_FORMS: &str =
    "[lint]\nlong_assign = \"allow\"\nlong_index = \"allow\"\nlong_with = \"allow\"\n";

const SAMPLE: &str = "\
fn helper(x: Int) -> Int = x + 1

fn half(a: Int, b: Int) -> Int = a / 2

fn greet(name: String) -> String with Stdio, Net {
  print(name)
  \"hi ${name}\"
}

fn quiet(x: Int) -> Int with Stdio = x

fn count(n: Int) -> Int {
  var total = 0
  var step = 1
  let unused = 3
  for i in 0..n {
    total += step
  }
  match Some(n) {
    Some(v) => total
    None => 0
  }
}

pub fn main() with Stdio, Net {
  print(half(1, 2))
  print(greet(\"a\"))
  print(quiet(1))
  print(count(3))
}
";

#[test]
fn every_rule_finds_its_case() {
    let dir = project("sample", SAMPLE, None);
    assert_eq!(
        found(&dir),
        [
            (1, 1, "unused_function"),
            (3, 17, "unused_parameter"),
            (5, 1, "unused_capability"),
            (10, 1, "unused_capability"),
            (14, 3, "needless_var"),
            (15, 3, "unused_variable"),
            (16, 7, "unused_variable"),
            (20, 10, "unused_variable"),
        ]
    );
}

#[test]
fn fixes_are_applied_until_none_is_left() {
    let dir = project("fix", SAMPLE, None);
    let findings = lint::lint(&dir).unwrap();
    assert_eq!(lint::fix(&findings).unwrap(), 7);
    let fixed = std::fs::read_to_string(dir.join("main.ayu")).unwrap();
    for change in [
        "fn half(a: Int, _b: Int) -> Int",
        "fn greet(name: String) -> String with Stdio {",
        "fn quiet(x: Int) -> Int = x",
        "  let step = 1",
        "  let _unused = 3",
        "  for _i in 0..n {",
        "    Some(_v) => total",
    ] {
        assert!(fixed.contains(change), "{change}\n{fixed}");
    }
    // `main` used `Net` only through `greet`: the next round finds that.
    let findings = lint::lint(&dir).unwrap();
    assert_eq!(lint::fix(&findings).unwrap(), 1);
    let fixed = std::fs::read_to_string(dir.join("main.ayu")).unwrap();
    assert!(fixed.contains("pub fn main() with Stdio {"), "{fixed}");
    assert_eq!(found(&dir), [(1, 1, "unused_function")]);
    // The program still compiles, and is still formatted.
    assert_eq!(ayu::fmt::format(&fixed).unwrap(), fixed);
}

/// The `with` clause is found after the parameters: a function may be called `with`
/// (SPEC §3), and the type of a parameter or of the result may have a clause of its own.
#[test]
fn the_fix_of_an_unused_capability_is_in_its_own_clause() {
    let dir = project(
        "with",
        "fn with(x: Int) -> Int with Net = x\n\nfn twice(f: fn(Int) -> Int with Stdio) -> Int with Stdio, Net = f(f(1))\n\npub fn main() with Stdio, Net {\n  print(with_one())\n  print(twice(fn(n) {\n    print(n)\n    n\n  }))\n}\n\nfn with_one() -> Int with Net = 1\n\nfn made() -> (fn(Int) -> Int with Stdio) with Net = fn(n) { n }\n\nfn bare() -> fn(Int) -> Int with Stdio with Stdio, Net {\n  // with a comment\n  print(1)\n  fn(n) { n }\n}\n\nfn last() -> Int with Stdio, Net = bare()(made()(1))\n",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    lint::fix(&findings).unwrap();
    let fixed = std::fs::read_to_string(dir.join("main.ayu")).unwrap();
    for line in [
        "fn with(x: Int) -> Int = x\n",
        "fn twice(f: fn(Int) -> Int with Stdio) -> Int with Stdio = f(f(1))\n",
        "fn with_one() -> Int = 1\n",
        "fn made() -> (fn(Int) -> Int with Stdio) = fn(n) { n }\n",
        "fn bare() -> fn(Int) -> Int with Stdio with Stdio {\n",
    ] {
        assert!(fixed.contains(line), "{line}\n{fixed}");
    }
}

#[test]
fn allow_turns_rules_off_for_a_function() {
    let dir = project(
        "allow",
        "@allow(unused_parameter, unused_function)\nfn f(a: Int) -> Int = 1\n\nfn g(a: Int) -> Int = 1\n\npub fn main() -> Int = g(1)\n",
        None,
    );
    assert_eq!(found(&dir), [(4, 6, "unused_parameter")]);
    // A method's `@allow` is its own.
    let dir = project(
        "allow-method",
        "struct P {}\n\nimpl P {\n  @allow(unused_variable)\n  fn f(self) -> Int {\n    let x = 1\n    2\n  }\n\n  fn g(self) -> Int {\n    let y = 1\n    2\n  }\n}\n\npub fn main() -> Int = P {}.f() + P {}.g()\n",
        None,
    );
    assert_eq!(found(&dir), [(11, 5, "unused_variable")]);
    let dir = project(
        "allow-typo",
        "@allow(unused_param)\nfn f(a: Int) -> Int = 1\n",
        None,
    );
    let err = lint::lint(&dir).unwrap_err();
    assert!(
        err.contains("`@allow(unused_param)` names no lint rule"),
        "{err}"
    );
}

#[test]
fn the_manifest_sets_levels() {
    let toml = "[package]\nname = \"p\"\n\n[lint]\nunused_variable = \"deny\" # strict\nunused_function = { level = \"allow\" }\n";
    let dir = project(
        "levels",
        "fn f() -> Int {\n  let x = 1\n  2\n}\n",
        Some(toml),
    );
    let findings = lint::lint(&dir).unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].level, Level::Deny);
    let json = lint::json(&findings);
    assert!(
        json.contains(r#""code":"L0001","rule":"unused_variable","severity":"error""#),
        "{json}"
    );
    assert!(
        json.contains(r#""edits":[{"line":2,"col":7,"end_line":2,"end_col":7,"text":"_"}]"#),
        "{json}"
    );

    let dir = project(
        "bad-level",
        "fn main() {}\n",
        Some("[lint]\nunused_variable = \"loud\"\n"),
    );
    assert!(lint::lint(&dir).unwrap_err().contains("ayu.toml:2"));
}

#[test]
fn what_is_not_reported() {
    let dir = project(
        "quiet",
        "\
// Names starting with `_`, stubs with holes, methods, tests, exports and
// code the compiler derives are left alone.
struct P derives Eq, Ord { a: Int }

impl P {
  fn zero(self) -> Int = 0
}

fn later(a: Int) -> Int with Stdio = ?todo

pub fn exported(_unused: Int) -> Int = P { a: 1 }.zero()

test \"t\" {
  assert(P { a: 1 } == P { a: 1 })
}

pub fn main() with Stdio = print(later(1))
",
        None,
    );
    assert_eq!(found(&dir), []);
}

/// `x = x + v` is `x += v`. What is not the same stays as it is: `x - a - b`
/// is `(x - a) - b`, and `x -= a - b` another number (the trap of doing this
/// with a search and replace).
#[test]
fn a_long_assignment_is_written_short() {
    let dir = project(
        "long-assign",
        r#"struct P {}

impl P {
  fn sum(self, xs: Array[Int]) -> Int {
    var x = 0
    for n in xs {
      x = x + n
    }
    x
  }
}

pub fn main() with Stdio {
  var x = 100
  let a = 7
  let b = 2
  x = x - a
  x = x * (a + b)
  x = x / b
  x = x % 1000
  x = x +
    a * b
  x = x - a - b
  x = x + a - b
  x = a + x
  x = (x + a) * b
  x = // the comment stays
    x + a
  x += a
  x = x + {
    x = 1
    a
  }
  var on = true
  on = on && x > 0
  var text = "a"
  text = text + "b"
  print("${x} ${on} ${text} ${P {}.sum([1, 2])}")
}

@allow(long_assign)
pub fn kept(n: Int) -> Int {
  var x = n
  x = x + 1
  x
}

test "in a test, and in a closure" {
  let add = fn(n: Int) -> Int {
    var x = n
    x = x + 1
    x
  }
  assert_eq(add(1), 2)
}
"#,
        None,
    );
    let of = |rows: Vec<(usize, usize, &'static str)>| -> Vec<usize> {
        assert!(rows.iter().all(|r| r.2 == "long_assign"), "{rows:?}");
        rows.iter().map(|r| r.0).collect()
    };
    assert_eq!(of(found(&dir)), [7, 17, 18, 19, 20, 21, 37, 51]);
    let findings = lint::lint(&dir).unwrap();
    assert_eq!(findings[0].message, "`x = x + ...` is `x += ...`");
    assert_eq!(lint::fix(&findings).unwrap(), 8);
    let fixed = std::fs::read_to_string(dir.join("main.ayu")).unwrap();
    for line in [
        "      x += n\n",
        "  x -= a\n",
        "  x *= (a + b)\n",
        "  x /= b\n",
        "  x %= 1000\n",
        "  x +=\n    a * b\n",
        "  x = x - a - b\n",
        "  text += \"b\"\n",
    ] {
        assert!(fixed.contains(line), "{line}\n{fixed}");
    }
    assert_eq!(found(&dir), []);
}

/// `p = p.with(x: v)` is `p.x = v`. Two fields at once, another variable's
/// value and a chain are left alone.
#[test]
fn a_field_is_assigned_by_its_name() {
    let dir = project(
        "long-with",
        r#"struct Span derives With {
  from: Int
  to: Int
} where from <= to

struct Named[T] derives With {
  name: String
  of: T
}

fn wider(s: Span) -> Span {
  var t = s
  t = t.with(to: t.to + 1)
  t = t.with(from: 10, to: 20)
  t = s.with(to: 30)
  t = t.with(from: 1).with(to: 31)
  t = t.with(
    to: 32
  )
  t.to = 33
  t
}

pub fn main() with Stdio {
  var n = Named { name: "a", of: [1] }
  n = n.with(name: "b, (c)") // a note
  n = n.with(of: [n.of[0], 2].map(fn(x: Int) -> Int {
    x + 1
  }))
  n = n.with(name: {
    n = Named { name: "e", of: [3] }
    n.name + "!"
  })
  let other = n.with(name: "d")
  print("${n.name} ${n.of} ${other.name} ${wider(Span { from: 1, to: 2 }).to}")
}
"#,
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    assert!(findings.iter().all(|f| f.rule.name == "long_with"));
    let lines: Vec<usize> = findings.iter().map(|f| f.span.line).collect();
    assert_eq!(lines, [13, 26, 27]);
    assert_eq!(findings[0].message, "`t = t.with(to: ...)` is `t.to = ...`");
    assert_eq!(lint::fix(&findings).unwrap(), lines.len());
    let fixed = std::fs::read_to_string(dir.join("main.ayu")).unwrap();
    for line in [
        "  t.to = t.to + 1\n",
        "  t = t.with(from: 10, to: 20)\n",
        "  n.name = \"b, (c)\" // a note\n",
        "  n.of = [n.of[0], 2].map(fn(x: Int) -> Int {\n    x + 1\n  })\n",
    ] {
        assert!(fixed.contains(line), "{line}in:\n{fixed}");
    }
}

/// `p.x = v` cannot ask the server and `p.with(x: v)` can, so only a `v` that
/// does not ask is reported.
#[test]
fn a_field_the_server_answers_keeps_its_with() {
    let dir = project(
        "long-with-asks",
        r#"import "std/browser"
import "std/html"

struct S derives With { said: String }

struct T derives With { a: S, n: Int }

fn work() -> String = "done"

impl S {
  fn go(self) -> S with Dom {
    browser.run(work, S.got)
    self.with(said: "going")
  }

  fn got(self, x: String) -> S = self.with(said: x)
}

fn next(t: T) -> T with Dom {
  var n = t
  n = n.with(a: t.a.go())
  n = n.with(a: n.a.got("x"))
  n
}

fn view(t: T) -> html.Html[T] = <button onclick=${next(t)}>${t.a.said}</button>

pub fn main() -> browser.App[T] with Dom =
  browser.page_app(T { a: S { said: "-" }, n: 0 }, view, fn(t, _) { t })
"#,
        None,
    );
    assert_eq!(found(&dir), [(22, 3, "long_with")]);
}

/// `xs[i] = xs[i] + v` is `xs[i] += v`, and so for any place. An index that
/// calls a function is left alone: `+=` calls it once.
#[test]
fn a_long_assignment_of_a_part_is_written_short() {
    let dir = project(
        "long-assign-part",
        r#"struct Row {
  n: Int
  cells: Array[Int]
}

fn next(n: Int) -> Int with Stdio {
  print("next")
  n
}

pub fn main() with Stdio {
  var xs = [1, 2, 3]
  var rows = [Row { n: 1, cells: [1, 2] }]
  var row = Row { n: 1, cells: [5] }
  let i = 1
  xs[i] = xs[i] + 10
  xs[xs[0]] = xs[xs[0]] * 2
  xs[i - 1] = xs[i - 1] - i - 1
  xs[i - 1] = xs[i - 1] - (i + 1)
  xs[i] = xs[i - 1] + 1
  xs[i] = 1 + xs[i]
  xs[next(2)] = xs[next(2)] + 1
  xs[i] += 1
  row.n = row.n + 1
  row.n = row.cells[0] + 1
  rows[0].cells[i] = rows[0].cells[i] % 2
  print("${xs} ${row.n} ${rows[0].cells}")
}
"#,
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    assert!(findings.iter().all(|f| f.rule.name == "long_assign"));
    let lines: Vec<usize> = findings.iter().map(|f| f.span.line).collect();
    assert_eq!(lines, [16, 17, 19, 24, 26]);
    assert_eq!(
        findings[0].message,
        "`xs[i] = xs[i] + ...` is `xs[i] += ...`"
    );
    assert_eq!(lint::fix(&findings).unwrap(), lines.len());
    let fixed = std::fs::read_to_string(dir.join("main.ayu")).unwrap();
    for line in [
        "  xs[i] += 10\n",
        "  xs[xs[0]] *= 2\n",
        "  xs[i - 1] = xs[i - 1] - i - 1\n",
        "  xs[i - 1] -= (i + 1)\n",
        "  xs[next(2)] = xs[next(2)] + 1\n",
        "  row.n += 1\n",
        "  rows[0].cells[i] %= 2\n",
    ] {
        assert!(fixed.contains(line), "{line}\n{fixed}");
    }
    assert_eq!(found(&dir), []);
}

/// `xs.at(i)` is `xs[i]` and `xs = xs.set(i, v)` is `xs[i] = v`, of the types
/// that have elements by number.
#[test]
fn an_element_is_written_with_brackets() {
    let dir = project(
        "long-index",
        r#"struct Shelf {
  rows: Array[Int]
}

impl Shelf {
  fn at(self, i: Int) -> Int = self.rows.at(i)
  fn set(self, i: Int, x: Int) -> Shelf = Shelf { rows: self.rows.set(i, x) }
}

fn first(xs: Array[Int]) -> Int
  requires xs.len() > 0 && xs.at(0) > 0
  = xs.at(0)

pub fn main() with Stdio {
  var xs = [1, 2, 3]
  let i = 1
  xs = xs.set(i, 5)
  xs = xs.set(i - 1, xs.at(xs.at(0) - 1) + [7, 8].at(0))
  xs = xs.set(
    i,
    6,
  )
  xs = xs.set(i, {
    xs = [4, 4, 4]
    9
  })
  let ys = xs.set(0, 1)
  xs = xs.set(0, 2).set(1, 3)
  let b = "ab, (c)".to_bytes().subbytes(0, 3).at(1)
  let part = xs.slice(0, 2).at(1)
  let last = xs
    .at(2)
  let noted = xs.at(1 // not here)
  )
  var shelf = Shelf { rows: xs }
  shelf = shelf.set(0, 3)
  let name = ["a", ")", "c"].at("b, )".len() - 3)
  print("${xs.at(0)} ${ys[0]} ${b} ${part} ${last} ${noted} ${shelf.at(0)} ${name} ${first(xs)}")
}

@allow(long_index)
pub fn kept(xs: Array[Int]) -> Int = xs.at(0)

pub fn nested(rows: Array[Array[Int]], words: Array[String]) -> Int {
  var g = rows
  g = g.set(1, g.at(1).set(0, 5))
  var w = words
  w = w.set(0, w.at(0).trim())
  g.len() + w.len()
}
"#,
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    assert!(findings.iter().all(|f| f.rule.name == "long_index"));
    let lines: Vec<usize> = findings.iter().map(|f| f.span.line).collect();
    assert_eq!(
        lines,
        [
            6, 11, 12, 17, 18, 18, 18, 18, 29, 30, 37, 38, 46, 46, 48, 48
        ]
    );
    assert_eq!(findings[3].message, "`xs = xs.set(i, v)` is `xs[i] = v`");
    assert_eq!(lint::fix(&findings).unwrap(), lines.len());
    let fixed = std::fs::read_to_string(dir.join("main.ayu")).unwrap();
    for line in [
        "-> Int = self.rows[i]\n",
        "self.rows.set(i, x)",
        "  requires xs.len() > 0 && xs[0] > 0\n  = xs[0]\n",
        "  xs[i] = 5\n",
        "  g[1] = g[1].set(0, 5)\n",
        "  w[0] = w[0].trim()\n",
        "  xs[i - 1] = xs[xs[0] - 1] + [7, 8][0]\n",
        "  xs = xs.set(\n    i,\n    6,\n  )\n",
        "  xs = xs.set(i, {\n",
        "  let ys = xs.set(0, 1)\n",
        "  xs = xs.set(0, 2).set(1, 3)\n",
        ".subbytes(0, 3)[1]\n",
        "  let part = xs.slice(0, 2)[1]\n",
        "    .at(2)\n",
        "xs.at(1 // not here)\n",
        "  shelf = shelf.set(0, 3)\n",
        "[\"b, )\".len() - 3]\n",
        "${xs[0]} ${ys[0]}",
        "${shelf.at(0)}",
    ] {
        assert!(fixed.contains(line), "{line}\n{fixed}");
    }
    // It is a program still, with nothing left to write shorter.
    assert_eq!(found(&dir), []);
}

/// A function called only from a generic one that nothing instantiates (a
/// package linted alone) is called all the same.
#[test]
fn a_call_from_a_generic_body_counts() {
    let dir = project(
        "generic-caller",
        "\
fn emit(n: Int) -> Int = n * 2

fn unused(n: Int) -> Int = n

pub fn twice[T](x: T, f: fn(T) -> Int) -> Int = emit(f(x))

pub fn main() with Stdio = print(\"hi\")
",
        None,
    );
    assert_eq!(found(&dir), [(3, 1, "unused_function")]);
}

#[test]
fn capabilities_through_packages_count_as_used() {
    // `browser.page_app` needs `Dom`, so `main` uses it.
    let dir = project(
        "dom",
        "import \"std/browser\"\nimport \"std/html\"\n\npub fn main() -> browser.App[Int] with Dom =\n  browser.page_app(0, fn(s: Int) -> html.Html[Int] { html.text(\"${s}\") }, fn(s, _) { s })\n",
        None,
    );
    assert_eq!(found(&dir), []);
}

/// Linear work on what the loop itself makes longer: what `std/yaml` and
/// `std/toml` did before they read a document in linear time.
#[test]
fn work_on_what_a_loop_makes_longer() {
    let src = std::fs::read_to_string("tests/data/perf_lint_grown.ayu").unwrap();
    let dir = project("perf-grown", &src, Some(NO_LONG_FORMS));
    // `fine` searches a list it does not add to, and reverses under a
    // `return`: nothing.
    assert_eq!(
        found(&dir),
        [
            (6, 14, "quadratic_loop"),
            (20, 16, "quadratic_loop"),
            (34, 20, "quadratic_loop"),
        ]
    );
    let findings = lint::lint(&dir).unwrap();
    assert!(
        findings[0]
            .message
            .contains("`find` walks 'fields', which this loop makes longer")
    );
    assert!(findings[1].message.contains("this copies 'out'"));
    assert!(
        findings[2]
            .message
            .contains("`reverse` goes through all of 'seen'")
    );
}

/// The same on arrays, which are searched and gone through as lists are;
/// and a variable that starts again on each turn is not one the loop makes
/// longer.
#[test]
fn work_on_an_array_a_loop_makes_longer() {
    let src = std::fs::read_to_string("tests/data/perf_lint_grown_arrays.ayu").unwrap();
    let dir = project("perf-grown-arrays", &src, None);
    assert_eq!(
        found(&dir),
        [
            (7, 14, "quadratic_loop"),
            (18, 12, "quadratic_loop"),
            (30, 24, "quadratic_loop"),
        ]
    );
    let findings = lint::lint(&dir).unwrap();
    assert!(
        findings[0]
            .message
            .contains("`contains` walks 'fields', which this loop makes longer")
    );
    assert!(findings[1].message.contains("`find` walks 'seen'"));
    assert!(
        findings[2]
            .message
            .contains("`map` goes through all of 'seen'")
    );
}

#[test]
fn performance_rules() {
    let src = std::fs::read_to_string("tests/data/perf_lint.ayu").unwrap();
    let dir = project("perf", &src, Some(NO_LONG_FORMS));
    // `fine` reads its list's length once and indexes an Array: nothing.
    assert_eq!(
        found(&dir),
        [
            (14, 14, "quadratic_loop"),
            (14, 22, "n_plus_one"),
            (19, 57, "n_plus_one"),
            (24, 15, "quadratic_loop"),
            (25, 29, "quadratic_loop"),
        ]
    );
    let findings = lint::lint(&dir).unwrap();
    assert!(findings[1].message.contains("'load' uses Net"));
    assert!(findings[2].message.contains("`map` makes a network call"));
    // `csv` adds to a String with `s = s + ...` in a loop: the string is
    // added to where it is (SPEC §9), so that is not reported.
    assert!(findings.iter().all(|f| !f.message.contains("'s'")));

    // A `while` loop reading a connection is not N+1, and `@allow` keeps a
    // small loop.
    let dir = project(
        "perf-quiet",
        "\
fn drain(c: Conn) -> Int with Net {
  var n = 0
  var going = true
  while going {
    match c.read() {
      Ok(s) => {
        n += s.len()
        going = s != \"\"
      }
      Err(_) => going = false,
    }
  }
  n
}

@allow(quadratic_loop)
fn small(xs: List[Int]) -> String {
  var s = \"\"
  for x in xs {
    s += \"${x}\"
  }
  s
}

pub fn main() with Stdio = print(small([1].to_list()))
",
        None,
    );
    assert_eq!(found(&dir), [(1, 1, "unused_function")]);
}

#[test]
fn sql_made_from_text() {
    let dir = project(
        "unsafe-sql",
        "import \"std/db\"\n\n\
         fn found(name: String) -> db.Sql = db.unsafe_sql(\"select id from customers where name = '\" + name + \"'\")\n\n\
         // The text is a migration's file, which is the program's own.\n\
         @allow(unsafe_sql)\n\
         fn migration(text: String) -> db.Sql = db.unsafe_sql(text)\n\n\
         fn fine(name: String) -> db.Sql = t\"select id from customers where name = ${name}\"\n\n\
         pub fn main() with Stdio {\n  print(\"${found(\"a\").text()} ${migration(\"b\").text()} ${fine(\"c\").text()}\")\n}\n",
        None,
    );
    assert_eq!(found(&dir), [(3, 36, "unsafe_sql")]);
    let findings = lint::lint(&dir).unwrap();
    assert!(
        findings[0]
            .message
            .contains("`db.unsafe_sql` makes SQL from text"),
        "{}",
        findings[0].message
    );
}

#[test]
fn fields_that_nothing_reads() {
    let dir = project(
        "unread-field",
        "\
import \"std/json\"

struct User derives FromJson {
  id: Int
  email: String
  plan: String
  note: Option[String]
}

struct Patch = User omit(id) partial

struct Card = User pick(id, plan)

struct Never = User pick(id, plan)

struct Seen = User pick(id, plan)

struct Shown derives Show {
  a: Int
}

struct Page[T] {
  items: List[T]
  total: Int
  _later: Int
}

pub struct Open {
  a: Int
}

fn changes(p: Patch) -> Int = p.plan.unwrap_or(\"\").len() + p.email.unwrap_or(\"\").len()

pub fn main() with Stdio {
  let user: Result[User, json.Error] = json.read(\"{}\")
  match user {
    Ok(u) => print(\"${Seen.from(u).plan}\")
    Err(_) => {}
  }
  let page = Page { items: [1].to_list(), total: 1, _later: 0 }
  print(\"${page.items.len()} ${Shown { a: 1 }} ${Open { a: 1 }.a}\")
  print(\"${changes(Patch { email: None, plan: None, note: None })}\")
  let _card = Card { id: 1, plan: \"\" }
}
",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    let said: Vec<(usize, usize, &str)> = findings
        .iter()
        .map(|f| (f.span.line, f.span.col, f.message.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            // `Seen.from(u)` is called, so it reads `id` and `plan`;
            // `Patch.from` and `Card.from` are not, and `derives
            // FromJson` reads nothing.
            (5, 3, "field 'email' of 'User' is never read"),
            (7, 3, "field 'note' of 'User' is never read"),
            (
                10,
                1,
                "field 'note' of 'Patch' is never read: it comes from the struct this one is derived from"
            ),
            (
                12,
                1,
                "fields 'id', 'plan' of 'Card' are never read: they come from the struct this one is derived from"
            ),
            // `Never` is not made, so there is nothing in it to read.
            (
                16,
                1,
                "field 'id' of 'Seen' is never read: it comes from the struct this one is derived from"
            ),
            (24, 3, "field 'total' of 'Page' is never read"),
        ]
    );
    assert!(findings.iter().all(|f| f.rule.name == "unread_field"));
    // The project turns it off.
    let dir = project(
        "unread-field-off",
        "struct P {\n  a: Int\n  b: Int\n}\n\npub fn main() with Stdio {\n  print(\"${P { a: 1, b: 2 }.a}\")\n}\n",
        Some("[lint]\nunread_field = \"allow\"\n"),
    );
    assert_eq!(found(&dir), []);
    // Written as reports wrote it before: the same rule.
    let dir = project(
        "unread-field-kebab",
        "struct P {\n  a: Int\n  b: Int\n}\n\npub fn main() with Stdio {\n  print(\"${P { a: 1, b: 2 }.a}\")\n}\n",
        Some("[lint]\nunread-field = \"allow\"\n"),
    );
    assert_eq!(found(&dir), []);
}

/// The fields of a table's struct are its columns, which statements use: they
/// are not reported. Those of a struct that only reads rows still are.
#[test]
fn the_columns_of_a_table_are_not_unread_fields() {
    let dir = project(
        "unread-column",
        "import \"std/db\"\n\n\
         @table(\"orders\")\nstruct Order derives Table, Row {\n  id: Int\n  total: Int\n}\n\n\
         struct Sum derives Row {\n  total: Int\n}\n\n\
         fn f(pool: db.Pool[db.Main]) -> Result[Int, db.Error] with Db {\n  \
           let a: Array[Order] = pool.rows(t\"select id, total from orders\")?\n  \
           let b: Array[Sum] = pool.rows(t\"select total from orders\")?\n  \
           Ok(a.len() + b.len())\n}\n\n\
         pub fn main() with Db, Stdio = match db.open(Secret.new(\"\")) {\n  \
           Ok(pool) => print(\"${f(pool)}\")\n  Err(e) => print(\"${e}\")\n}\n",
        None,
    );
    assert_eq!(found(&dir), [(10, 3, "unread_field")]);
}

/// A row's struct whose query is a table of another one: a column used there reads the
/// field, and the struct of the columns, which the derive writes, is not reported.
#[test]
fn the_columns_of_a_query_read_its_rows_fields() {
    let dir = project(
        "unread-query-column",
        "import \"std/db\"\n\n\
         struct Sum derives Row {\n  who: Int\n  total: Int\n  never: Int\n}\n\n\
         fn sums() -> SumColumns[db.Main] = Sum.as_table(None, db.queried(t\"select 1 as who, 2 as total, 3 as never\", \"s\"))\n\n\
         pub fn main() with Db, Stdio {\n  \
           let rows: Result[Array[Sum], db.Error] = db.open(Secret.new(\"\")).and_then(fn(pool) { pool.rows(t\"select 1\") })\n  \
           print(\"${rows.map(fn(r) { r.len() })} ${sums().who.sql().text()} ${sums().total.sql().text()}\")\n}\n",
        None,
    );
    assert_eq!(found(&dir), [(6, 3, "unread_field")]);
}

/// What a `Secret` held, compared with `==`: as it is, in a `Some`, in a
/// text made with it, and through a `let`.
#[test]
fn a_secret_compared_with_eq() {
    let dir = project(
        "secret-compare",
        "import \"std/hash\"\n\
         import \"std/http\"\n\n\
         fn header(req: http.Request, token: Secret[String]) -> Bool = req.header(\"Authorization\") == Some(\"Bearer \" + token.expose())\n\n\
         fn text(given: String, token: Secret[String]) -> Bool = given != token.expose()\n\n\
         fn kept(given: String, token: Secret[String]) -> Bool {\n  let wanted = token.expose()\n  wanted == given\n}\n\n\
         fn bytes(given: Bytes, key: Secret[Bytes]) -> Bool = key.expose() == given\n\n\
         fn template(given: String, token: Secret[String]) -> Bool = \"Bearer ${token.expose()}\" == given\n\n\
         fn length(token: Secret[String]) -> Bool = token.expose().len() == 0\n\n\
         fn same(given: String, token: Secret[String]) -> Bool = hash.same(token.expose().to_bytes(), given.to_bytes())\n\n\
         fn made() -> String = \"x\" + \"y\"\n\n\
         pub fn main() with Stdio {\n  let t = Secret.new(made())\n  let r = http.request(\"GET\", \"/\")\n  print(\"${header(r, t)} ${text(\"x\", t)} ${kept(\"x\", t)} ${bytes(\"x\".to_bytes(), t.to_bytes())} ${template(\"x\", t)} ${length(t)} ${same(\"x\", t)}\")\n}\n",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    let names: Vec<(usize, &str)> = findings
        .iter()
        .map(|f| (f.span.line, f.rule.name))
        .collect();
    assert_eq!(
        names,
        [
            (4, "timing_compare"),
            (6, "timing_compare"),
            (10, "timing_compare"),
            (13, "timing_compare"),
            (15, "timing_compare"),
        ]
    );
    assert!(
        findings[0]
            .message
            .starts_with("a secret compared with `==` or `!=`")
    );
}

/// A pattern written in the program that `regex.compile` refuses, with
/// its answer: compiled by `std/regex` itself. One made at run time is not
/// looked at, nor one that compiles.
#[test]
fn a_regex_pattern_that_does_not_compile() {
    let dir = project(
        "regex-pattern",
        "import \"std/regex\"\n\n\
         fn digits() -> Bool = regex.compile(\"\\\\d+\").is_ok()\n\n\
         fn twice() -> Bool = regex.compile(\"(\\\\w+) \\\\1\").is_ok()\n\n\
         fn made(x: String) -> Bool = regex.compile(\"${x}(\").is_ok()\n\n\
         @allow(regex_pattern)\n\
         fn meant() -> Bool = regex.compile(\"a{\").is_ok()\n\n\
         pub fn main() with Stdio {\n  print(\"${digits()} ${twice()} ${made(\"a\")} ${meant()} ${regex.compile(\"[é\\\"$\").is_ok()}\")\n}\n",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    let got: Vec<(usize, &str, &str)> = findings
        .iter()
        .map(|f| (f.span.line, f.rule.name, f.message.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (
                5,
                "regex_pattern",
                "`regex.compile` refuses this pattern when the program runs: the pattern is not one std/regex reads, at its byte 6: a back-reference, which cannot be matched in time linear in the text (SPEC §16)"
            ),
            (
                13,
                "regex_pattern",
                "`regex.compile` refuses this pattern when the program runs: the pattern is not one std/regex reads, at its byte 0: a [ without its ]"
            ),
        ]
    );
}

/// `sjis.encode`, which fails on `〜` as a Mac types it: reported where
/// it is called, and not `encode_replacing`, nor a call where the error is
/// meant.
#[test]
fn sjis_encode_without_a_map() {
    let dir = project(
        "sjis-encode",
        "import \"std/sjis\"\n\n\
         fn plain(s: String) -> Bool = sjis.encode(s).is_ok()\n\n\
         fn replaced(s: String) -> Bool = sjis.encode_replacing(s, sjis.look_alikes()).is_ok()\n\n\
         @allow(sjis_encode)\n\
         fn meant(s: String) -> Bool = sjis.encode(s).is_ok()\n\n\
         pub fn main() with Stdio {\n  print(\"${plain(\"a\")} ${replaced(\"a\")} ${meant(\"a\")}\")\n}\n",
        None,
    );
    assert_eq!(found(&dir), [(3, 31, "sjis_encode")]);
}

/// A `Bytes` put in a string that is not printed: reported at the hole,
/// and not a string given straight to `print` or `eprint`, nor
/// `b.to_string()` written out, nor a `Bytes` inside another value.
#[test]
fn bytes_in_text() {
    let dir = project(
        "bytes-in-text",
        "fn key(b: Bytes) -> String = \"cache/${b}\"\n\n\
         fn header(b: Bytes) -> String = \"X-Id: \" + \"${b}!\"\n\n\
         fn meant(b: Bytes) -> String = b.to_string()\n\n\
         fn nested(b: Bytes) -> String = \"${[b]}\"\n\n\
         struct Blob {\n  b: Bytes\n}\n\n\
         impl Show for Blob {\n  fn to_string(self) -> String = \"blob ${self.b}\"\n}\n\n\
         test \"shown\" {\n  assert_eq(\"a\".to_bytes(), \"a\".to_bytes())\n}\n\n\
         @allow(bytes_in_text)\n\
         fn allowed(b: Bytes) -> String = \"${b}\"\n\n\
         pub fn main() with Stdio {\n  let b = \"hi\".to_bytes()\n  print(\"got ${b} and ${b.len()}\")\n  eprint(\"${b}\")\n  print(\"${key(b)} ${header(b)} ${meant(b)} ${nested(b)} ${allowed(b)} ${Blob { b: b }}\")\n  print(\"x\" + \"${b}\")\n}\n",
        None,
    );
    assert_eq!(
        found(&dir),
        [(1, 39, "bytes_in_text"), (3, 47, "bytes_in_text")]
    );
}

/// A statement that is only a value: the second line of `let x = 10` /
/// `  - 3` is a statement of its own.
#[test]
fn unused_value() {
    let dir = project(
        "unused-value",
        "fn f(a: Int) -> Int {\n  let x = a\n    - 3\n  x\n}\n\n\
         fn g(a: Int, b: Bool) -> Int {\n  a + 1\n  !b\n  let y = a -\n    3\n  y\n}\n\n\
         @allow(unused_value)\n\
         fn h(a: Int) -> Int {\n  a\n  a\n}\n\n\
         pub fn main() with Stdio {\n  print(\"${f(1)} ${g(1, true)} ${h(1)}\")\n}\n",
        None,
    );
    assert_eq!(
        found(&dir),
        [
            (3, 5, "unused_value"),
            (8, 5, "unused_value"),
            (9, 3, "unused_value")
        ]
    );
}

/// A test's `case` that takes a tuple: each case is reported at its
/// parameter; one that takes a struct, or nothing, is not.
#[test]
fn a_case_that_takes_a_tuple() {
    let dir = project(
        "tuple-case",
        "struct Region { name: String, fee: Int }\n\n\
         test \"pairs\" {\n  each case {\n    run case((\"JP\", 100))\n  }\n  \
         case \"one\" (p: (String, Int)) {\n    assert_eq(p.1, 100)\n  }\n  \
         case \"two\" (p: (String, Int)) {\n    assert_eq(p.0, \"JP\")\n  }\n}\n\n\
         test \"named\" {\n  each case {\n    run case(Region { name: \"JP\", fee: 100 })\n  }\n  \
         case \"one\" (r: Region) {\n    assert_eq(r.fee, 100)\n    assert_eq(r.name, \"JP\")\n  }\n}\n\n\
         @allow(tuple_case)\n\
         test \"allowed\" {\n  each case {\n    run case((1, 2))\n  }\n  \
         case \"one\" (p: (Int, Int)) {\n    assert_eq(p.0, 1)\n  }\n}\n",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    let got: Vec<_> = findings
        .iter()
        .map(|f| (f.span.line, f.span.col, f.rule.name))
        .collect();
    assert_eq!(got, [(7, 15, "tuple_case"), (10, 15, "tuple_case")]);
    assert_eq!(
        findings[0].message,
        "case \"one\" takes a tuple, `(String, Int)`, whose parts have no names: give it a struct, whose fields say what each value is"
    );
}

/// A type's own function used in place of one a `derives` writes: one of
/// another type is reported, one of the same type (written to replace it) is
/// not, and neither is one that `@allow` says is meant.
#[test]
fn a_function_in_place_of_a_derived_one() {
    let dir = project(
        "derive-replaced",
        "import \"std/db\"\n\n\
         @table(\"s\")\n\
         struct S derives Table, Row { a: Int }\n\n\
         impl S {\n  \
         pub fn table() -> Int = 7\n}\n\n\
         @table(\"t\")\n\
         struct T derives Table, Row { a: Int }\n\n\
         impl T {\n  \
         @allow(derive_replaced)\n  \
         pub fn table() -> Int = 8\n}\n\n\
         pub fn main() with Stdio {\n  \
         print(\"${S.table()} ${T.table()}\")\n}\n",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    let got: Vec<_> = findings
        .iter()
        .map(|f| (f.span.line, f.span.col, f.rule.name))
        .collect();
    assert_eq!(got, [(7, 3, "derive_replaced")]);
    assert_eq!(
        findings[0].message,
        "`S.table` is a name a `derives` of `S` writes too, as `fn() -> std/db.Table[std/db.Main, SColumns]`: this one is used in its place, and the derived one is not there. Give this one another name, or `@allow(derive_replaced)` if it is meant to replace it"
    );
}

/// A `Secret` made of text that the program has in it.
#[test]
fn a_secret_written_in_the_program() {
    let dir = project(
        "secret-in-source",
        "fn token() -> Secret[String] = Secret.new(\"s3cret\")\n\n\
         fn key() -> Secret[Bytes] {\n  let text = \"k3y\"\n  Secret.new(text.to_bytes())\n}\n\n\
         fn given(from: String) -> Secret[String] = Secret.new(from)\n\n\
         fn none() -> Secret[String] = Secret.new(\"\")\n\n\
         // Everyone has it.\n\
         @allow(secret_in_source)\n\
         fn public() -> Secret[String] = Secret.new(\"changeme\")\n\n\
         pub fn main() with Stdio {\n  print(\"${token().expose()} ${key().expose().len()} ${given(\"x\").expose()} ${none().expose()} ${public().expose()}\")\n}\n\n\
         test \"a test makes its own\" {\n  assert_eq(Secret.new(\"t\").expose(), \"t\")\n}\n",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    let names: Vec<(usize, &str)> = findings
        .iter()
        .map(|f| (f.span.line, f.rule.name))
        .collect();
    assert_eq!(names, [(1, "secret_in_source"), (5, "secret_in_source")]);
    assert!(
        findings[0]
            .message
            .starts_with("a secret written in the program")
    );
}

/// `std/hash`: a signature compared with `==`, through `bytes()` or
/// `hex()`, and a key that is written as nothing.
#[test]
fn a_signature_compared_with_eq_and_a_key_that_is_empty() {
    let dir = project(
        "signatures",
        "import \"std/hash\"\n\n\
         fn bytes(key: Secret[Bytes], body: Bytes, sent: Bytes) -> Bool = hash.hmac_sha256(key, body).bytes() == sent\n\n\
         fn hex(key: Secret[Bytes], body: Bytes, sent: String) -> Bool = sent != hash.hmac_sha256(key, body).hex()\n\n\
         fn kept(key: Secret[Bytes], body: Bytes, sent: Bytes) -> Bool {\n  let made = hash.hmac_sha256(key, body).bytes()\n  made == sent\n}\n\n\
         fn none(body: Bytes) -> hash.Hmac = hash.hmac_sha256(Secret.new(Bytes.new()), body)\n\n\
         fn no_text(body: Bytes) -> hash.Hmac = hash.hmac_sha256(Secret.new(\"\".to_bytes()), body)\n\n\
         @allow(timing_compare)\n\
         fn agreed(key: Secret[Bytes], body: Bytes, sent: Bytes) -> Bool = hash.hmac_sha256(key, body).bytes() == sent\n\n\
         fn fine(key: Secret[Bytes], body: Bytes, sent: Bytes) -> Bool = hash.hmac_sha256(key, body).same(sent) && body == sent\n\n\
         @allow(secret_in_source)\n\
         fn key() -> Secret[Bytes] = Secret.new(\"k\".to_bytes())\n\n\
         pub fn main() with Stdio {\n  let b = \"b\".to_bytes()\n  print(\"${bytes(key(), b, b)} ${hex(key(), b, \"s\")} ${kept(key(), b, b)} ${none(b).hex()} ${no_text(b).hex()} ${agreed(key(), b, b)} ${fine(key(), b, b)}\")\n}\n",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    let names: Vec<(usize, &str)> = findings
        .iter()
        .map(|f| (f.span.line, f.rule.name))
        .collect();
    assert_eq!(
        names,
        [
            (3, "timing_compare"),
            (5, "timing_compare"),
            (9, "timing_compare"),
            (12, "empty_key"),
            (14, "empty_key"),
        ]
    );
    assert!(
        findings[0]
            .message
            .contains("`mac.same(signature)` looks at every byte")
    );
    assert!(findings[1].message.contains("`hash.from_hex`"));
    assert!(
        findings[3]
            .message
            .starts_with("the key is empty, so anyone can make this signature")
    );
}

#[test]
fn a_body_for_a_status_that_has_none() {
    let dir = project(
        "http-no-body",
        "import \"std/http\"\n\n\
         fn gone() -> http.Response = http.text(204, \"gone\")\n\n\
         fn same(x: Int) -> http.Response = http.json(304, x)\n\n\
         fn kept() -> http.Response = http.text(204, \"kept\").as_is()\n\n\
         @allow(http_no_body)\n\
         fn agreed() -> http.Response = http.text(204, \"kept\").as_is()\n\n\
         fn fine(status: Int) -> http.Response = if status == 204 { http.empty(204) } else { http.text(status, \"ok\") }\n\n\
         pub fn main() with Stdio {\n  print(\"${gone().status} ${same(1).status} ${kept().status} ${agreed().status} ${fine(200).status}\")\n}\n",
        None,
    );
    // A response kept as it is has both findings: its body, and `as_is`.
    assert_eq!(
        found(&dir),
        [
            (3, 30, "http_no_body"),
            (5, 36, "http_no_body"),
            (7, 30, "http_no_body"),
            (7, 52, "http_no_body"),
        ]
    );
    let findings = lint::lint(&dir).unwrap();
    assert!(
        findings[0]
            .message
            .contains("a 204 has no body in HTTP (RFC 9110), so the one given to `http.text` is not sent (unless the response is marked `as_is()`); make the response with `http.empty(204)`")
    );
    assert!(
        findings[3]
            .message
            .starts_with("`as_is()` sends the response as it is given")
    );
}

/// A struct pattern reads the fields it binds or matches, not those it
/// leaves out with `f: _`; a field it binds and nothing uses is an unused
/// variable, which the fix leaves out with `f: _`.
#[test]
fn struct_patterns_read_the_fields_they_bind() {
    let dir = project(
        "struct-patterns",
        "\
struct Order {
  price: Int
  count: Int
  note: String
  tag: String
  code: Int
}

fn order() -> Order = Order { price: 20, count: 3, note: \"n\", tag: \"t\", code: 1 }

pub fn main() with Stdio {
  let Order { price, count, note: _, tag, code: c } = order()
  print(price * count)
  match order() {
    Order { price: 0, count: _, note: _, tag: _, code: _ } => print(\"free\")
    Order { price: _, count: _, note: _, tag: _, code: _ } => {}
  }
}
",
        None,
    );
    let findings = lint::lint(&dir).unwrap();
    let said: Vec<(usize, usize, &str)> = findings
        .iter()
        .map(|f| (f.span.line, f.span.col, f.message.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (4, 3, "field 'note' of 'Order' is never read"),
            (12, 38, "variable 'tag' is never used"),
            (12, 49, "variable 'c' is never used"),
        ]
    );
    assert_eq!(lint::fix(&findings).unwrap(), 2);
    let fixed = std::fs::read_to_string(dir.join("main.ayu")).unwrap();
    assert!(
        fixed.contains("let Order { price, count, note: _, tag: _, code: _c } = order()"),
        "{fixed}"
    );
    // Now nothing reads `tag` either.
    let messages: Vec<String> = lint::lint(&dir)
        .unwrap()
        .iter()
        .map(|f| f.message.clone())
        .collect();
    assert_eq!(
        messages,
        [
            "field 'note' of 'Order' is never read",
            "field 'tag' of 'Order' is never read"
        ]
    );
}

/// The `.ayu` files directly in `dir`, and the directories under it that
/// hold some (its packages), sorted.
fn ayu_files_and_packages(dir: &Path, files: &mut Vec<PathBuf>, packages: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if std::fs::read_dir(&path)
                .unwrap()
                .any(|e| e.unwrap().path().extension().is_some_and(|x| x == "ayu"))
            {
                packages.push(path.clone());
            }
            ayu_files_and_packages(&path, files, packages);
        } else if path.extension().is_some_and(|x| x == "ayu") {
            files.push(path);
        }
    }
}

/// What `ayu lint` finds in the repository's Ayu code must be what
/// `tests/lint_kept.txt` keeps: a new finding fails, and so does a fixed one
/// that is still listed; `AYU_BLESS=1` writes the file, and its diff is part
/// of the review. A finding is kept without its line and column, so an edit
/// elsewhere in the file leaves it be.
///
/// Linted: each standard package by its import path (`ayu lint std/yaml`),
/// as a program that imports it compiles it, with its names qualified (so its
/// own `read` is no clash with the builtin) and its findings named by its
/// file in the compiler's source; each program in `examples/` and `tour/`;
/// each package in `examples/`, `selfhost/` and `x/`; and the site's apps,
/// `site/controls`, `site/lessons`, `site/play` and `site/bench`.
#[test]
fn repository_lint_findings_are_kept() {
    // Run from the repository root, as `cargo test` does, so that the
    // findings name files by their paths in it.
    let mut std_names: Vec<String> = std::fs::read_dir("src/std")
        .unwrap()
        .filter_map(|e| {
            let path = e.ok()?.path();
            path.is_dir().then_some(())?;
            Some(path.file_name()?.to_str()?.to_string())
        })
        .collect();
    std_names.sort();
    assert!(std_names.contains(&"yaml".to_string()), "{std_names:?}");
    let mut inputs: Vec<PathBuf> = std_names
        .iter()
        .map(|n| PathBuf::from(format!("std/{n}")))
        .collect();
    for dir in ["examples", "tour", "selfhost", "x", "x-cli"] {
        let (mut files, mut packages) = (Vec::new(), Vec::new());
        ayu_files_and_packages(Path::new(dir), &mut files, &mut packages);
        if matches!(dir, "examples" | "tour") {
            // Programs of one file each; a package's files are linted with it.
            inputs.extend(
                files
                    .into_iter()
                    .filter(|f| f.parent() == Some(Path::new(dir))),
            );
        }
        inputs.extend(packages);
    }
    inputs.push(PathBuf::from("site/controls"));
    inputs.push(PathBuf::from("site/lessons"));
    inputs.push(PathBuf::from("site/play"));
    inputs.push(PathBuf::from("site/bench"));
    let mut got = Vec::new();
    for input in &inputs {
        // The compiler's stages in Ayu nest deeper than a test thread's stack.
        let at = input.clone();
        let findings = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || lint::lint(&at))
            .unwrap()
            .join()
            .unwrap()
            .unwrap_or_else(|e| panic!("ayu lint {}: {e}", input.display()));
        for f in findings {
            if let Some(name) = input.to_str().and_then(|i| i.strip_prefix("std/")) {
                assert_eq!(f.file, PathBuf::from(format!("src/std/{name}/{name}.ayu")));
            }
            got.push(format!(
                "{}: {} {}: {}",
                f.file.display(),
                f.rule.code,
                f.rule.name,
                f.message
            ));
        }
    }
    got.sort();
    let path = Path::new("tests/lint_kept.txt");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    if std::env::var_os("AYU_BLESS").is_some() {
        let mut out: Vec<&str> = text.lines().take_while(|l| l.starts_with('#')).collect();
        out.extend(got.iter().map(String::as_str));
        std::fs::write(path, out.join("\n") + "\n").unwrap();
        return;
    }
    let mut gone: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
    let mut new = Vec::new();
    for line in &got {
        match gone.iter().position(|w| w == line) {
            Some(i) => {
                gone.remove(i);
            }
            None => new.push(line.as_str()),
        }
    }
    assert!(
        new.is_empty() && gone.is_empty(),
        "the lint findings in the repository are not those kept in tests/lint_kept.txt \
         (`ayu lint <file or std/name>` shows where; `AYU_BLESS=1 cargo test --test lint` \
         writes the file)\nnew:\n  {}\nno longer found:\n  {}",
        new.join("\n  "),
        gone.join("\n  ")
    );
    let err = lint::lint(Path::new("std/nothing")).unwrap_err();
    assert!(err.contains("there is no standard package"), "{err}");
}

/// A function a contract calls is called: a `requires` and an `ensures`
/// run where the function does.
#[test]
fn a_call_from_a_contract_counts() {
    let dir = project(
        "contract_calls",
        r#"fn small(n: Int) -> Bool = n < 10

fn grown(before: Int, after: Int) -> Bool = after > before

fn unused(n: Int) -> Bool = n > 0

fn next(n: Int) -> Int
  requires small(n)
  ensures grown(n, result)
  = n + 1

pub fn main() -> Int = next(1)
"#,
        None,
    );
    assert_eq!(found(&dir), [(5, 1, "unused_function")]);
}

/// In a package, too: its functions are named with the package's path in
/// the typed program (`std/http:feed`) and as written in the parser's tree
/// (`feed`), and a helper of a generic function there counts as called.
#[test]
fn a_call_from_a_generic_body_counts_in_a_package() {
    let found: Vec<String> = lint::lint(Path::new("std/http"))
        .unwrap()
        .iter()
        .filter(|f| f.rule.name == "unused_function")
        .map(|f| f.message.clone())
        .collect();
    assert_eq!(found, Vec::<String>::new());
}
