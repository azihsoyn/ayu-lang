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
