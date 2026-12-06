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
    total = total + step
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
        json.contains(r#""code":"L0001","rule":"unused-variable","severity":"error""#),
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

#[test]
fn capabilities_through_packages_count_as_used() {
    // `html.app` needs `Dom`, so `main` uses it.
    let dir = project(
        "dom",
        "import \"std/html\"\n\npub fn main() -> html.App[Int, Int] with Dom =\n  html.app(0, fn(s: Int, m: Int) -> Int { s + m }, fn(s: Int) -> html.Html[Int] { html.text(\"${s}\") })\n",
        None,
    );
    assert_eq!(found(&dir), []);
}

/// Linear work on what the loop itself makes longer: what `std/yaml` and
/// `std/toml` did before they read a document in linear time.
#[test]
fn work_on_what_a_loop_makes_longer() {
    let src = std::fs::read_to_string("tests/data/perf_lint_grown.ayu").unwrap();
    let dir = project("perf-grown", &src, None);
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

#[test]
fn performance_rules() {
    let src = std::fs::read_to_string("tests/data/perf_lint.ayu").unwrap();
    let dir = project("perf", &src, None);
    // `fine` reads its list's length once and indexes an Array: nothing.
    assert_eq!(
        found(&dir),
        [
            (14, 14, "quadratic_loop"),
            (14, 22, "n_plus_one"),
            (19, 57, "n_plus_one"),
            (24, 15, "quadratic_loop"),
            (25, 29, "quadratic_loop"),
            (37, 5, "quadratic_loop"),
        ]
    );
    let findings = lint::lint(&dir).unwrap();
    assert!(findings[1].message.contains("'load' uses Net"));
    assert!(findings[2].message.contains("`map` makes a network call"));
    assert!(
        findings[5]
            .message
            .contains("`s = s + ...` copies all of 's'")
    );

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
        n = n + s.len()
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
    s = s + \"${x}\"
  }
  s
}

pub fn main() with Stdio = print(small([1]))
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
  let page = Page { items: [1], total: 1, _later: 0 }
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
