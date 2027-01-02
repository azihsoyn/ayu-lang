//! `xs[i]` is `xs.at(i)`, and `xs[i] = v` and `p.x = v` give the variable they
//! start with a value with that part changed (SPEC §5).
mod common;
use common::*;

const SRC: &str = include_str!("data/assign_places.ayu");

/// The program is compared between the two compilers too.
#[test]
fn it_works_where_a_statement_does() {
    for (f, n, want) in [
        ("reading", 0, 139),
        ("reading", 1, 166),
        ("element", 0, 1527),
        ("element", 1, 258),
        ("field", 4, 521),
        ("nested", 0, 71343),
        ("moving", 0, 11),
        ("arms", 7, 123),
        ("checked", 3, 7),
        ("generic", 5, 8),
    ] {
        assert_eq!(call(SRC, f, &[n]), Some(want), "{f}({n})");
    }
}

#[test]
fn the_indexes_come_first_and_once() {
    let main = "pub fn main() with Stdio {\n  print(once(0))\n  print(once(1))\n}\n";
    let out = printed(&format!("{SRC}\n{main}"));
    let out: String = out.iter().map(|v| format!("{v}\n")).collect();
    assert_eq!(
        out,
        "index 0\nindex 1\nvalue\n73\nindex 1\nindex 0\nvalue\n28\n"
    );
}

/// Whether running `f(n)` fails.
fn fails(src: &str, f: &str, n: i64) -> bool {
    ayu::runtime::run(&wasm(src), f, &[n], false).is_err()
}

#[test]
fn an_index_and_a_where_are_checked() {
    assert!(fails(SRC, "checked", 11));
    let src = "pub fn get(i: Int) -> Int {\n  let xs = [1, 2]\n  xs[i]\n}\npub fn put(i: Int) -> Int {\n  var xs = [1, 2]\n  xs[i] = 5\n  xs[0]\n}\n";
    for f in ["get", "put"] {
        assert!(!fails(src, f, 1));
        assert!(fails(src, f, 2));
        assert!(fails(src, f, -1));
    }
}

const TYPES: &str = "struct P { x: Int, y: Int }\nnewtype N = Int\n";

#[test]
fn what_is_refused() {
    for (body, want) in [
        (
            "let p = P { x: 1, y: 2 }\n  p.x = 2",
            "cannot assign to 'p' because it was declared with `let`",
        ),
        (
            "var p = P { x: 1, y: 2 }\n  p.z = 2",
            "struct 'P' has no field 'z'",
        ),
        ("var p = P { x: 1, y: 2 }\n  p.x = \"a\"", "String"),
        (
            "var p = P { x: 1, y: 2 }\n  p.x = {\n    p.y = 3\n    1\n  }",
            "`p` is assigned inside `p.x = ...`",
        ),
        (
            "var xs = [1]\n  xs[0] += {\n    xs = []\n    1\n  }",
            "`xs` is assigned inside `xs[0] += ...`",
        ),
        (
            "var t = (1, 2)\n  t.0 = 2",
            "only a struct's fields are assigned",
        ),
        (
            "var n = N(1)\n  n.0 = 2",
            "only a struct's fields are assigned",
        ),
        (
            "var m: Map[Int, Int] = Map.new()\n  m[1] = 2",
            "`m = m.insert(k, v)` sets one",
        ),
        (
            "let m: Map[Int, Int] = Map.new()\n  let n = m[1]",
            "a Map has no `[]`",
        ),
        ("let s = \"abc\"[0]", "type String has no `[]`"),
        (
            "var s = [1, 2].slice(0, 1)\n  s[0] = 2",
            "a Slice is read only",
        ),
        (
            "var p = P { x: 1, y: 2 }\n  let y = p.x = 2",
            "an assignment is a statement, not a value",
        ),
        (
            "var p = P { x: 1, y: 2 }\n  if p.x = 2 { }",
            "to compare, write `==`",
        ),
        ("let xs = [1]\n  let y = xs [0]", "found '['"),
    ] {
        let err = compile_err(&format!("{TYPES}pub fn main() {{\n  {body}\n}}\n"));
        assert!(err.contains(want), "{body}: {err}");
    }
}

#[test]
fn they_are_formatted() {
    let src = "pub fn f() -> Int {\n  var xs = [[1], [2]]\n  xs[ 0 ][ 1-1 ]=3\n  g(xs)[0]+=\"a\"[0]\n  xs[0][0]\n}\n";
    assert_eq!(
        ayu::fmt::format(src).unwrap(),
        "pub fn f() -> Int {\n  var xs = [[1], [2]]\n  xs[0][1 - 1] = 3\n  g(xs)[0] += \"a\"[0]\n  xs[0][0]\n}\n"
    );
    // Not an index: it stays the error it is.
    let two = "fn f(xs: Array[Int]) -> Int = xs [0]\n";
    assert_eq!(ayu::fmt::format(two).unwrap(), two);
}

/// The answer of what asks the server would come when the variable is no
/// more, so the right side cannot ask; `with` can.
#[test]
fn the_right_side_does_not_ask_the_server() {
    let app = |event: &str| {
        format!(
            "import \"std/browser\"\nimport \"std/html\"\n\nstruct S derives With {{ said: String }}\nstruct T derives With {{ a: S, all: Array[S] }}\n\nfn work() -> String with Net, Spawn, Clock = \"done\"\n\nimpl S {{\n  fn go(self) -> S with Dom {{\n    browser.run(work, S.got)\n    self.with(said: \"going\")\n  }}\n\n  fn got(self, x: String) -> S = self.with(said: x)\n}}\n\nfn next(t: T) -> T with Dom {{\n  var n = t\n  {event}\n  n\n}}\n\nfn view(t: T) -> html.Html[T] = <button onclick=${{next(t)}}>${{t.a.said}}</button>\n\npub fn main() -> browser.App[T] with Dom =\n  browser.page_app(T {{ a: S {{ said: \"-\" }}, all: [] }}, view, fn(t, _) {{ t }})\n"
        )
    };
    let check = |event| ayu::compile(&app(event)).map_err(|e| e.to_string());
    for ok in ["let kept = t.with(a: t.a.go())", "n.a = n.a.got(\"x\")"] {
        assert!(check(ok).is_ok(), "{ok}: {:?}", check(ok).err());
    }
    for bad in ["n.a = n.a.go()", "n.all[0] = n.all[0].go()"] {
        let err = check(bad).expect_err(bad);
        assert!(err.contains("cannot call what needs `Dom`"), "{bad}: {err}");
        let field = if bad.contains("all") { "all" } else { "a" };
        assert!(
            err.contains(&format!("`x.with({field}: ...)`")),
            "{bad}: {err}"
        );
    }
}

/// What other names hold is left as it was.
#[test]
fn a_field_is_written_alone() {
    let main = "pub fn main() with Stdio {\n  one_at_a_time(2)\n}\n";
    let out: Vec<String> = printed(&format!("{SRC}\n{main}"))
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "0.0 -0.5 b1! 2 2",
            "1.0 -0.5 b2! 3 2",
            "2.0 -0.5 b3! 4 2",
            "1.0 -0.5 b1 0 1",
            "2.0 -0.5 b2 1 1",
            "2.0 -0.5 b3!b3! 43 2",
        ]
    );
}

/// An element that nothing else holds is written where it is, in each loop:
/// not one of the 3,000 writes makes another.
#[test]
fn a_field_of_an_element_is_written_without_allocating() {
    let src = r#"
struct Body { x: Float, y: Float, name: String }

pub fn main() with Stdio {
  var bodies = [Body { x: 0.0, y: 1.0, name: "a" }, Body { x: 1.0, y: 2.0, name: "b" }]
  for k in 0..500 {
    for i in 0..bodies.len() {
      bodies[i].y -= 0.5
    }
    for i in 0..bodies.len() {
      bodies[i].x += bodies[i].y
      bodies[i].y += 1.0
    }
  }
  print(bodies[0].y + bodies[1].y)
}
"#;
    let objects = allocated("element", src);
    assert!(objects < 20, "{objects} objects");
}

/// What the right side reads of the array that is written is read before the
/// element is taken out, and what fails first is the same.
#[test]
fn the_right_side_reads_other_parts_of_what_is_written() {
    let main = "pub fn main() with Stdio {\n  print(from_its_own(2))\n}\n";
    let out: Vec<String> = printed(&format!("{SRC}\n{main}"))
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "3.0 0.5 b2b1 0 2 5",
            "3.0 0.5 b2b1 1 2 5",
            "9.0 0.5 b2b1b3 2 2 7",
            "1.0 0.5 b1 0 1 1",
            "193307",
        ]
    );
    let of = |n: i64| {
        let e = ayu::runtime::run(&wasm(SRC), "first_to_fail", &[n], false).unwrap_err();
        format!("{e:?}")
    };
    let line = |text: &str| {
        let at = SRC.lines().position(|l| l.contains(text)).unwrap();
        format!("{}:", at + 1)
    };
    for (n, text, col) in [
        (0, "0 => grid[2][5]", 14),
        (1, "1 => grid[0][5]", 27),
        (2, "2 => bodies[1].at", 16),
        (3, "_ => bodies[0].at", 29),
    ] {
        let (said, place) = (of(n), format!("{}{col}", line(text)));
        assert!(said.contains(&place), "{n}: {said} is not at {place}");
    }
}

/// `grid[i][j] += grid[i - 1][j]` holds the grid twice for no moment in which
/// it is written: nothing is copied.
#[test]
fn a_write_that_reads_the_same_array_copies_nothing() {
    for (name, src, most) in [
        (
            "grid",
            "pub fn main() with Stdio {\n  var g = Array.filled(100, Array.filled(100, 1))\n  for i in 1..100 {\n    for j in 0..100 {\n      g[i][j] += g[i - 1][j]\n    }\n  }\n  print(g[9][9])\n}\n",
            110,
        ),
        (
            "fields",
            "struct P { x: Float, y: Float }\npub fn main() with Stdio {\n  var ps = Array.filled(1000, P { x: 0.0, y: 0.5 })\n  for i in 0..1000 {\n    ps[i].x += ps[999 - i].y\n  }\n  print(ps[3].x)\n}\n",
            1010,
        ),
    ] {
        let objects = allocated(name, src);
        assert!(objects <= most, "{name}: {objects} objects");
    }
}

/// How many objects running `src` allocates.
fn allocated(name: &str, src: &str) -> u64 {
    let dir = std::env::temp_dir().join(format!("ayu-writes-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", "--counts"])
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    said.lines()
        .find_map(|l| l.strip_prefix("counts: "))
        .and_then(|l| l.split(" objects").next())
        .expect("counts")
        .replace(',', "")
        .parse()
        .unwrap()
}
