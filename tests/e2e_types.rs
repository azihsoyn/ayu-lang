// Types: generics, traits, newtypes, derived traits and JSON, template literals, tuples, and the patterns that take values apart.
mod common;
use common::*;

// ------------------------------------------------------------- generics

#[test]
fn example_generics() {
    assert_eq!(printed(&example("generics")), vec![3, 2, 3, -1, 42, 1]);
}

#[test]
fn generic_instances_are_independent() {
    // `id` is instantiated for Int, Bool and Box[Int]; each needs different Wasm types.
    let src = r#"
struct Box[T] { value: T }
fn id[T](x: T) -> T = x
pub fn f(n: Int) -> Int {
  let b = id(true)
  let bx = id(Box { value: n })
  if b { id(bx.value) * 2 } else { 0 }
}
"#;
    assert_eq!(call(src, "f", &[21]), Some(42));
}

#[test]
fn inference_flows_through_mutation() {
    // `acc` starts as `List[_]` and is resolved by the later assignment.
    let src = r#"
enum List[T] { Nil, Cons(T, List[T]) }
pub fn f() -> Int {
  var acc = Nil
  acc = Cons(5, acc)
  match acc {
    Cons(x, _) => x
    Nil => 0
  }
}
"#;
    assert_eq!(call(src, "f", &[]), Some(5));
}

#[test]
fn unit_type_arguments() {
    let src = r#"
fn is_some[T](o: Option[T]) -> Bool = match o { Some(_) => true, None => false }
pub fn f() -> Bool {
  let o: Option[()] = Some(())
  match o {
    Some(u) => is_some(o)
    None => false
  }
}
"#;
    assert_eq!(call(src, "f", &[]), Some(1));
}

#[test]
fn generic_errors() {
    let opt = "";
    let err = compile_err(&format!("{opt}fn f() {{ let x = None }}"));
    assert!(err.contains("cannot infer the type of 'x'"), "{err}");
    // A type argument nothing decides: the error names the call.
    let parse = "fn parse[T](s: String) -> Option[T] = None\n";
    let err = compile_err(&format!("{parse}fn f() {{\n  let n = parse(\"1\")\n}}"));
    assert!(
        err.ends_with(
            "cannot infer the type of 'n': the call of 'parse' at 3:11 does not decide its type parameter T; add a type annotation"
        ),
        "{err}"
    );
    let err = compile_err(&format!(
        "{parse}fn f() -> Int = match parse(\"1\") {{ Some(x) => x.len(), None => 0 }}"
    ));
    assert!(
        err.contains(
            "must be known here: the call of 'parse' at 2:23 does not decide its type parameter T"
        ),
        "{err}"
    );
    let err = compile_err("fn empty[T]() -> List[T] = Nil\nfn f() -> Int = empty().len()");
    assert!(err.contains("the call of 'empty' at 2:17"), "{err}");
    // A method: its own name.
    let err = compile_err(
        "struct B { x: Int }\nimpl B { fn make[T](self) -> Option[T] = None }\nfn f() { let y = B { x: 1 }.make() }",
    );
    assert!(err.contains("the call of 'make' at"), "{err}");
    let err = compile_err("enum L[T] { N, C(T, L[T]) }\nfn f() -> L[Int] = C(1, C(true, N))");
    assert!(err.contains("expected L[Int], found L[Bool]"), "{err}");
    let err = compile_err("fn bad[T](x: T) -> Int = x + 1");
    assert!(
        err.contains(
            "`+` needs type T to implement trait 'Add'; bound the type parameter: `[T: Add]`"
        ),
        "{err}"
    );
    let err = compile_err(&format!("{opt}fn f(o: Option) -> Int = 0"));
    assert!(
        err.contains("takes 1 type argument(s), but 0 were given"),
        "{err}"
    );
    // A generic `pub` function is for other packages; it is not a module export.
    let wasm = ayu::compile("pub fn id[T](x: T) -> T = x\npub fn one() -> Int = id(1)").unwrap();
    let exports: Vec<String> = wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .filter_map(|p| match p {
            Ok(wasmparser::Payload::ExportSection(r)) => Some(r),
            _ => None,
        })
        .flat_map(|r| r.into_iter().map(|e| e.unwrap().name.to_string()))
        .collect();
    assert!(exports.contains(&"one".to_string()), "{exports:?}");
    assert!(!exports.iter().any(|e| e.contains("id")), "{exports:?}");
    let err = compile_err(
        "struct W[T] { v: T }\nfn grow[T](x: T) -> Int = grow(W { v: x })\npub fn main() -> Int = grow(1)",
    );
    assert!(err.contains("too many generic instantiations"), "{err}");
}

#[test]
fn unit_parameters_do_not_shift_locals() {
    let src = "
fn f(u: (), x: Int) -> Int ensures result > x = x + 1
pub fn main() -> Int { f((), 41) }";
    assert_eq!(call(src, "main", &[]), Some(42));
}

#[test]
fn unit_takes_methods_and_traits() {
    let src = r#"
trait Name { fn name(self) -> String }
impl Name for () { fn name(self) -> String = "nothing" }
impl Name for Int { fn name(self) -> String = "int" }
fn say[T: Name](x: T) -> String = x.name()
pub fn main() -> Int = say(()).len() * 10 + ().name().len() - say(1).len()
"#;
    assert_eq!(call(src, "main", &[]), Some(7 * 10 + 7 - 3));
    let err = compile_err("impl fn(Int) -> Int { fn f(self) -> Int = 1 }");
    assert!(
        err.contains("methods can be defined for named types and () only"),
        "{err}"
    );
}

// ----------------------------------------------------------------- closures

#[test]
fn example_closures() {
    let out: Vec<String> = printed(&example("closures"))
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "110", "120", "130", "item 1", "item 2", "item 3", "6", "8", "30", "12", "hi ayu", "31"
        ]
    );
}

/// A `return` without a value, in a closure whose result nothing else
/// decides, decides it is `()`; a closure that also ends in a value of
/// another type is then a mismatch.
#[test]
fn a_bare_return_makes_a_closure_give_unit() {
    let src = "pub fn main() with Stdio {
  let g = fn(x: Int) with Stdio {
    if x > 0 {
      return
    }
    print(\"small\")
  }
  g(1)
  g(0)
}";
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["small"]);
    let err =
        compile_err("fn f() -> Int {\n  let g = fn(x: Int) { if x > 0 { return }\n 5 }\n  1\n}");
    assert!(
        err.ends_with("type mismatch: expected (), found Int"),
        "{err}"
    );
}

#[test]
fn closure_errors() {
    assert!(
        compile_err("fn h() -> Int { var n = 0; let f = fn() { n }; f() }")
            .contains("a closure cannot use the `var` 'n'")
    );
    assert!(
        compile_err("fn h() -> Int { let f = fn(g) { g(1) }; 0 }")
            .contains("cannot call 'g' before its type is known")
    );
    assert!(
        compile_err("fn h() -> Int { let x = 1; x(2) }")
            .contains("'x' is not a function; it has type Int")
    );
    assert!(
        compile_err("fn h() -> Int { let f = fn(x: Int) -> Int { x }; f(true) }")
            .contains("type mismatch: expected Int, found Bool")
    );
}

#[test]
fn return_inside_a_closure_returns_from_it() {
    let src = "pub fn h() -> Int {
  let f = fn(x: Int) -> Int { if x > 0 { return 1 }; 2 }
  f(5) * 10 + f(-1)
}";
    assert_eq!(call(src, "h", &[]), Some(12));
}

/// `newtype` makes a type of its own from another, with its constructor,
/// `.0`, patterns, methods and derives; at run time it is the value it wraps.
#[test]
fn newtypes_are_distinct_types_with_the_values_they_wrap() {
    let src = r#"
newtype UserId = Int derives Eq, Ord, Hash, Show
newtype Name = String derives Eq, Show
newtype Meters = Float
newtype Ids = Array[UserId]

struct User { id: UserId, name: Name }

impl UserId {
  fn next(self) -> UserId = UserId(self.0 + 1)
}

fn total(xs: Array[Meters]) -> Float {
  var t = 0.0
  for m in xs { t = t + m.0 }
  t
}

fn describe(id: UserId) -> String = match id {
  UserId(0) => "root"
  UserId(n) => "user ${n}"
}

pub fn main() with Stdio {
  let u = User { id: UserId(41).next(), name: Name("ayu") }
  print("${u.id} ${u.name}")
  print(describe(UserId(0)))
  print(describe(u.id))
  print("${u.id == UserId(42)} ${u.id < UserId(50)}")
  var m: Map[UserId, String] = Map.new()
  m = m.insert(u.id, "x")
  print("${m.get(UserId(42))}")
  print("${total([Meters(1.5), Meters(2.0)])}")
  let UserId(raw) = u.id
  print("${raw}")
  let o: Option[UserId] = Some(UserId(7))
  match o { Some(UserId(k)) => print("${k}"), None => print("none") }
  let ids = Ids([UserId(1), UserId(2)])
  let inner = ids.0
  let second = inner.at(1)
  print("${inner.len()} ${second}")
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"UserId(42) Name("ayu")"#,
            "root",
            "user 42",
            "true true",
            r#"Some("x")"#,
            "3.5",
            "42",
            "7",
            "2 UserId(2)"
        ]
    );
    for (src, error) in [
        (
            "newtype U = Int\npub fn f(x: Int) -> U = x\n",
            "expected U, found Int",
        ),
        (
            "newtype U = Int\npub fn f(u: U) -> Int = u + 1\n",
            "`+` needs type U to implement trait 'Add'",
        ),
        (
            "newtype U = Int\npub fn f(u: U) -> Int = u.1\n",
            "'U' is a newtype; `.0` reads the value it wraps, and it has no field '1'",
        ),
        (
            "newtype N = Option[N]\n",
            "newtype 'N' contains itself: as the Option[N] it wraps, it would have no end; make it an enum, `enum N { N(Option[N]) }`",
        ),
        (
            "newtype W[T] = Option[T]\nnewtype N = W[N]\n",
            "newtype 'N' contains itself",
        ),
        ("newtype H = fn(H) -> Int\n", "newtype 'H' contains itself"),
        (
            "newtype W[T] = W[Option[T]]\n",
            "make it an enum, `enum W[T] { W(W[Option[T]]) }`",
        ),
        (
            "newtype Ids[T] = Array[T]\npub fn f(a: Ids[Int]) -> Ids[String] = a\n",
            "expected Ids[String], found Ids[Int]",
        ),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// A newtype takes type parameters as an enum does, and is still the value it
/// wraps once checked: `Ids[UserId]` is an `Array[Int]`. One that contains
/// itself is refused, since that type would have no end; `newtype Q = P[Q]`
/// is fine where `P` drops its argument.
#[test]
fn newtypes_take_type_parameters() {
    let src = r#"
newtype Ids[T] = Array[T] derives Eq, Show
newtype Pair[A, B] = (A, B)
newtype UserId = Int derives Eq, Show
newtype Tag[T] = Int
newtype Self = Tag[Self]

impl[T] Ids[T] {
  fn count(self) -> Int = self.0.len()
}

fn first[T](ids: Ids[T]) -> Option[T] = ids.0.get(0)

pub fn main() with Stdio {
  let ids = Ids([UserId(3), UserId(4)])
  print("${ids} ${ids.count()} ${first(ids)}")
  let Pair((n, s)) = Pair((1, "a"))
  print("${n} ${s}")
  let words: Ids[String] = Ids(["x"])
  print("${words == Ids(["x"])} ${first(words)} ${Self(Tag(7)).0.0}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "Ids([UserId(3), UserId(4)]) 2 Some(UserId(3))",
            "1 a",
            r#"true Some("x") 7"#
        ]
    );
}

#[test]
fn traits_impls_and_bounds() {
    let src = r#"
trait Describe {
  fn describe(self) -> String
  fn shout(self) -> String = self.describe() + "!"
}

struct Point { x: Int, y: Int }

impl Point {
  fn origin() -> Point = Point { x: 0, y: 0 }
  fn plus(self, other: Self) -> Self = Point { x: self.x + other.x, y: self.y + other.y }
}

impl Describe for Point {
  fn describe(self) -> String = "point ${self.x},${self.y}"
}

enum Shape { Circle(Int), Square(Int) }

impl Describe for Shape {
  fn describe(self) -> String = match self {
    Circle(r) => "circle ${r}"
    Square(s) => "square ${s}"
  }
  fn shout(self) -> String = "SHAPE"
}

struct Box[T] { item: T }

impl[T: Describe] Describe for Box[T] {
  fn describe(self) -> String = "box of " + self.item.describe()
}

fn all[T: Describe](xs: List[T]) -> String = xs.map(fn(x: T) -> String { x.describe() }).join("; ")

pub fn main() with Stdio {
  let p = Point.origin().plus(Point { x: 1, y: 2 })
  print(p.describe())
  print(p.shout())
  print(Circle(3).shout())
  print(Box { item: Square(2) }.shout())
  print(all([Point { x: 1, y: 1 }, p].to_list()))
  print(all([Box { item: p }].to_list()))
}
"#;
    assert_eq!(
        lines(src),
        [
            "point 1,2",
            "point 1,2!",
            "SHAPE",
            "box of square 2!",
            "point 1,1; point 1,2",
            "box of point 1,2"
        ]
    );
}

#[test]
fn operators_and_interpolation_use_eq_ord_and_show() {
    let src = r#"
struct Card { rank: Int, suit: String }

impl Eq for Card { fn eq(self, o: Card) -> Bool = self.rank == o.rank && self.suit == o.suit }
impl Ord for Card { fn compare(self, o: Card) -> Int = self.rank.compare(o.rank) }
impl Show for Card { fn to_string(self) -> String = "${self.rank}${self.suit}" }

fn largest[T: Ord](xs: List[T], first: T) -> T = xs.fold(first, fn(m: T, x: T) -> T { m.max(x) })

fn sort[T: Ord](xs: List[T]) -> List[T] = match xs {
  Nil => Nil
  Cons(p, rest) => append_all(sort(rest.filter(fn(x: T) -> Bool { x < p })), Cons(p, sort(rest.filter(fn(x: T) -> Bool { x >= p }))))
}

fn append_all[T](xs: List[T], ys: List[T]) -> List[T] = match xs {
  Nil => ys
  Cons(x, rest) => Cons(x, append_all(rest, ys))
}

pub fn main() with Stdio {
  let hand = [Card { rank: 10, suit: "♠" }, Card { rank: 3, suit: "♥" }, Card { rank: 12, suit: "♦" }].to_list()
  print("${hand}")
  print("${sort(hand)}")
  print("max ${largest(hand, Card { rank: 0, suit: "" })}")
  print("${hand.get(1)} ${hand.get(9)}")
  print("${[1, 2].to_list() == [1, 2].to_list()} ${[1, 2].to_list() != [1, 3].to_list()} ${Some("a") == Some("a")} ${[[1].to_list(), [2, 3].to_list()].to_list()}")
  print("${"apple" < "banana"} ${"b" < "a"} ${[1, 2].to_list() < [1, 3].to_list()} ${"é" > "e"}")
  print("${Card { rank: 3, suit: "♥" } == Card { rank: 3, suit: "♥" }} ${3.min(5)} ${"x".max("y")}")
  let r: Result[Int, String] = Err("bad")
  print("${r} ${sort(["pear", "fig", "apple"].to_list())}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "[10♠, 3♥, 12♦]",
            "[3♥, 10♠, 12♦]",
            "max 12♦",
            "Some(3♥) None",
            "true true true [[1], [2, 3]]",
            "true false true true",
            "true 3 y",
            r#"Err("bad") ["apple", "fig", "pear"]"#
        ]
    );
}

/// A method belongs to the impl block it is written in, even where another
/// block starts at the same line and column: one of the prelude's, or one in
/// another file of the package.
#[test]
fn impl_blocks_are_told_apart_by_place() {
    let line = ayu::PRELUDE
        .lines()
        .position(|l| l.starts_with("impl Eq for Int "))
        .expect("the prelude implements Eq for Int");
    let src = format!(
        "struct Foo {{ x: Int }}\n{}impl Show for Foo {{ fn to_string(self) -> String = \"foo\" }}\npub fn main() with Stdio {{ print(Foo {{ x: 1 }}.to_string()) }}",
        "\n".repeat(line - 1)
    );
    assert_eq!(lines(&src), ["foo"]);

    let root = std::env::temp_dir().join(format!("ayu-impl-place-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "shapes/a.ayu",
        "impl Show for Square { fn to_string(self) -> String = \"square\" }\npub struct Square { side: Int }\n",
    );
    write(
        "shapes/b.ayu",
        "impl Eq for Square { fn eq(self, other: Square) -> Bool = self.side == other.side }\n",
    );
    write(
        "main.ayu",
        "import \"shapes\"\npub fn main() with Stdio {\n  let s = shapes.Square { side: 1 }\n  print(s.to_string())\n  print(if s == s { \"same\" } else { \"different\" })\n}\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build);
    std::fs::remove_dir_all(&root).unwrap();
    let out: Vec<String> = run(&ayu::generate(&program.unwrap()), "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(out, ["square", "same"]);
}

#[test]
fn trait_errors() {
    let base = r#"
trait Describe {
  fn describe(self) -> String
  fn shout(self) -> String = self.describe() + "!"
}
struct P { x: Int }
"#;
    let err = |rest: &str| compile_err(&format!("{base}{rest}"));
    assert!(
        err("impl Describe for P {}")
            .contains("the impl of trait 'Describe' for type P is missing the method 'describe'")
    );
    assert!(err("impl Describe for P { fn describe(self) -> Int = 1 }")
        .contains("method 'describe' does not match its declaration in trait 'Describe': expected `fn describe(self) -> String`"));
    assert!(
        err(r#"impl Describe for P { fn describ(self) -> String = "" }"#)
            .contains("trait 'Describe' has no method 'describ'; it has 'describe', 'shout'")
    );
    assert!(err("impl Describe for P { fn describe(self) -> String = \"\" }\nimpl Describe for P { fn describe(self) -> String = \"\" }")
        .contains("trait 'Describe' is already implemented for type P (line 7)"));
    assert!(err("fn f[T](x: T) -> String = x.describe()").contains(
        "type T has no method 'describe'; to call it, bound the type parameter: `[T: Describe]`"
    ));
    assert!(err("fn f[T: Describe](x: T) -> String = x.describe()\npub fn main() { let _ = f(P { x: 1 }) }")
        .contains("type P does not implement trait 'Describe', which 'f' needs for T; add `impl Describe for P { ... }`"));
    assert!(
        err("fn f[T: Describe](x: T) -> String = x.describe()\nfn g[U](x: U) -> String = f(x)")
            .contains("add the bound to this function's type parameter: `[U: Describe]`")
    );
    assert!(
        err("pub fn main() { let _ = P { x: 1 } == P { x: 2 } }")
            .contains("`==` needs type P to implement trait 'Eq'")
    );
    assert!(
        err("pub fn main() { let _ = P { x: 1 } < P { x: 2 } }")
            .contains("`<` needs type P to implement trait 'Ord'")
    );
    assert!(err("fn g[T: Nope](x: T) = ()").contains("unknown trait 'Nope'"));
    assert!(
        err("impl P { fn a(self) = ()\n fn a(self) = () }")
            .contains("method 'a' is defined twice for type P")
    );
    assert!(
        err("fn f(p: P) = p.nope()")
            .contains("type P has no method 'nope'; methods are defined in `impl P { ... }`")
    );
    assert!(
        err("fn f(p: P) -> String = p.describe()")
            .contains("trait 'Describe' has it: add `impl Describe for P { ... }`")
    );
    assert!(err("fn f(self: Int) = ()").contains("`self` is the first parameter of a method"));
}

#[test]
fn traits_across_packages() {
    let dir = std::env::temp_dir().join(format!("ayu-traits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("shapes")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("shapes/s.ayu"),
        r#"
pub trait Area {
  fn area(self) -> Float
  fn bigger(self, than: Float) -> Bool = self.area() > than
}

pub struct Sq { side: Float }

impl Area for Sq { fn area(self) -> Float = self.side * self.side }
impl Show for Sq { fn to_string(self) -> String = "Sq(${self.side})" }
impl Sq { pub fn unit() -> Sq = Sq { side: 1.0 } }

struct Hidden { x: Int }
pub fn total[T: Area](xs: List[T]) -> Float = xs.fold(0.0, fn(a: Float, s: T) -> Float { a + s.area() })
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ayu"),
        r#"
import "shapes"

struct Disc { r: Float }
impl shapes.Area for Disc { fn area(self) -> Float = 3.0 * self.r * self.r }

fn show_all[T: shapes.Area + Show](xs: List[T]) -> String = xs.map(fn(x: T) -> String { "${x}=${x.area()}" }).join(" ")

pub fn main() with Stdio {
  let sq = shapes.Sq { side: 2.0 }
  print("${sq} ${sq.area()} ${sq.bigger(3.0)} ${shapes.Sq.unit()}")
  print(shapes.total([Disc { r: 1.0 }, Disc { r: 2.0 }].to_list()))
  print(show_all([sq, shapes.Sq.unit()].to_list()))
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["run", dir.join("main.ayu").to_str().unwrap()]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "Sq(2.0) 4.0 true Sq(1.0)\n15.0\nSq(2.0)=4.0 Sq(1.0)=1.0\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn generic_traits_one_type_implements_one_twice() {
    let src = format!(
        r#"{GENERIC_TRAITS}
fn both[H: Hole[Part], K: Hole[Html]](x: H, y: K) -> String = x.hole().text + y.hole().tag
fn labelled[H: Hole[Part] + Show](x: H) -> String = "${{x}}: ${{x.hole().text}}"

pub fn main() with Stdio {{
  print(as_part(1).text)
  print(as_html(2).tag)
  print(both(3, 4))
  print(as_part([1, 2].to_list()).text)
  print(labelled(5))
  let p: Part = 6.hole()
  print(p.text)
  let hs: List[Html] = 7.twice()
  print(hs.map(fn(h: Html) -> String {{ h.tag }}).join(""))
}}
"#
    );
    assert_eq!(
        lines(&src),
        ["p1", "<2>", "p3<4>", "1+2", "5: p5", "p6", "<7><7>"]
    );
}

#[test]
fn generic_traits_static_functions_and_bounds_with_arguments() {
    let src = r#"
struct Part { text: String }
struct Sql { text: String }
struct Html { s: String }

trait Make[P] { fn make(pieces: List[String], parts: List[P]) -> Self }
trait Hole[P] { fn hole(self) -> P }

impl Make[Part] for Sql {
  fn make(pieces: List[String], parts: List[Part]) -> Sql =
    Sql { text: pieces.join("?") + " " + parts.map(fn(p: Part) -> String { p.text }).join(",") }
}
impl Make[Html] for Html {
  fn make(pieces: List[String], parts: List[Html]) -> Html =
    Html { s: pieces.join("") + parts.map(fn(p: Html) -> String { p.s }).join("") }
}
impl Hole[Part] for Int { fn hole(self) -> Part = Part { text: "${self}" } }
impl Hole[Html] for Int { fn hole(self) -> Html = Html { s: "<${self}>" } }
impl Hole[Part] for Sql { fn hole(self) -> Part = Part { text: "(${self.text})" } }

// `P` is decided by the bounds: by the impl of `Make` for `T`.
fn render[T: Make[P], P, H: Hole[P]](pieces: List[String], holes: List[H]) -> T =
  T.make(pieces, holes.map(fn(h: H) -> P { h.hole() }))

pub fn main() with Stdio {
  let q: Sql = render(["a", "b"].to_list(), [1, 2].to_list())
  print(q.text)
  let h: Html = render(["x"].to_list(), [3].to_list())
  print(h.s)
  let nested: Sql = render(["n"].to_list(), [q].to_list())
  print(nested.text)
  print(Sql.make(["z"].to_list(), [Part { text: "w" }].to_list()).text)
}
"#;
    assert_eq!(lines(src), ["a?b 1,2", "x<3>", "n (a?b 1,2)", "z w"]);
}

/// What one bound decides of a call's type arguments is known to the others,
/// whatever the order in which the function lists them.
#[test]
fn bounds_decide_in_any_order() {
    for generics in [
        "A: Arg[V], V: Nul[String, Never, N], N: Done[String, Out], Out",
        "Out, N: Done[String, Out], V: Nul[String, Never, N], A: Arg[V]",
        "N: Done[String, Out], A: Arg[V], Out, V: Nul[String, Never, N]",
    ] {
        let src = format!(
            "{}fn low[{generics}]{}",
            r#"
struct Box[T] { v: T }
struct Never {}
struct Maybe {}
trait Nul[V, B, A] {}
impl[N] Nul[String, N, N] for String {}
impl[V, N] Nul[V, N, Maybe] for Option[V] {}
trait Done[R, Out] { fn out(_n: Option[Self], r: R) -> Out }
impl[R] Done[R, R] for Never { fn out(_n: Option[Never], r: R) -> R = r }
impl[R] Done[R, Option[R]] for Maybe { fn out(_n: Option[Maybe], r: R) -> Option[R] = Some(r) }
trait Arg[T] { fn arg(self) -> String }
impl[T] Arg[T] for Box[T] { fn arg(self) -> String = "x" }
fn open[T](b: Box[T]) -> T = b.v
"#,
            r#"(a: A) -> Box[Out] {
  let n: Option[N] = None
  Box { v: N.out(n, a.arg()) }
}
pub fn main() with Stdio {
  let s = Box { v: "s" }
  let n: Box[Option[String]] = Box { v: None }
  print(open(low(s)))
  print(open(low(n)).unwrap_or("none"))
}
"#
        );
        assert_eq!(lines(&src), ["x", "x"], "{generics}");
    }
}

/// What an impl asks of its own type parameters is checked where a call
/// needs the impl, not in the impl's body.
#[test]
fn what_an_impl_asks_is_checked_at_the_call() {
    const DECLS: &str = r#"trait Arg[T] { fn arg(self) -> String }
impl Arg[Int] for Int { fn arg(self) -> String = "${self}" }
trait RoundArgs[R] { fn round_args(self) -> String }
impl[A: Arg[X], X, B: Arg[Int]] RoundArgs[A] for (A, B) {
  fn round_args(self) -> String = self.0.arg() + "," + self.1.arg()
}
fn round[A: RoundArgs[R], R](a: A) -> String = a.round_args()
trait Name { fn name(self) -> String }
impl Name for Int { fn name(self) -> String = "int" }
impl[T: Name] Name for List[T] {
  fn name(self) -> String = self.map(fn(x: T) -> String { x.name() }).join(" ")
}
fn named[T: Name](x: T) -> String = x.name()
struct Box[T] { v: T }
trait Make[R] { fn make() -> R }
trait Text[N] { fn text(self) -> String }
impl[N] Text[N] for String { fn text(self) -> String = self }
fn low[A: Text[N], N: Make[Out], Out](_a: A) -> Box[Out] = Box { v: N.make() }
"#;
    let err = |rest: &str| compile_err(&format!("{DECLS}{rest}"));
    let at = DECLS.lines().count() + 1;
    for (call, col, want) in [
        (
            "pub fn main() { let _ = round((1, \"2\")) }",
            25,
            "type String does not implement trait 'Arg[Int]', so (Int, String) does not implement 'RoundArgs[Int]', which 'round' needs for A; add `impl Arg[Int] for String { ... }`",
        ),
        (
            "pub fn main() { let _ = named(Cons(Cons(\"a\", Nil), Nil)) }",
            25,
            "type String does not implement trait 'Name', so List[List[String]] does not implement 'Name', which 'named' needs for T; add `impl Name for String { ... }`",
        ),
        (
            "fn f[T](x: T) -> String = named(Cons(x, Nil))",
            27,
            "type T does not implement trait 'Name', so List[T] does not implement 'Name', which 'named' needs for T; add the bound to this function's type parameter: `[T: Name]`",
        ),
        // Not "cannot infer the type of 'x'".
        (
            "pub fn main() { let x = low(1) }",
            25,
            "type Int does not implement trait 'Text[_]', which 'low' needs for A",
        ),
    ] {
        let e = err(call);
        assert!(e.contains(&format!("{at}:{col}: {want}")), "{e}");
    }
    assert_eq!(
        lines(&format!(
            "{DECLS}pub fn main() with Stdio {{ print(round((1, 2)))\n print(named(Cons(Cons(3, Nil), Nil))) }}"
        )),
        ["1,2", "int"]
    );
}

/// The error says what the trait's doc comment says first, and tells to add
/// an impl only where the trait or the type is the program's.
#[test]
fn an_unmet_bound_says_what_the_trait_is() {
    const DECLS: &str = r#"import "std/json"
/// Has a name.
/// And more of it.
trait Named { fn name(self) -> String }
struct P { x: Int }
fn f[T: Named](x: T) -> String = x.name()
fn same[T: Eq](a: T, b: T) -> Bool = a == b
"#;
    for (call, want) in [
        (
            "f(1)",
            "type Int does not implement trait 'Named', which 'f' needs for T; add `impl Named for Int { ... }` ('Named': Has a name.)",
        ),
        (
            "f(fn() -> Int { 1 })",
            "type fn() -> Int does not implement trait 'Named', which 'f' needs for T ('Named': Has a name.)",
        ),
        (
            "same(P { x: 1 }, P { x: 1 })",
            "type P does not implement trait 'Eq', which 'same' needs for T; add `impl Eq for P { ... }`",
        ),
        (
            "fn(a: json.Shape) -> Bool { same(a, a) }",
            "type std/json.Shape does not implement trait 'Eq', which 'same' needs for T",
        ),
    ] {
        let e = compile_err(&format!("{DECLS}pub fn main() {{ let _ = {call} }}"));
        assert_eq!(
            e.lines()
                .next()
                .unwrap_or("")
                .split_once(": ")
                .map(|(_, m)| m),
            Some(want),
            "{e}"
        );
    }
}

/// `R` is said by the bound of the impl alone, at any depth.
#[test]
fn an_impls_bounds_decide_type_arguments() {
    assert_eq!(
        lines(
            r#"
struct Box[T] { value: T }
trait Item[R] { fn item(self) -> R }
impl Item[String] for Int { fn item(self) -> String = "n${self}" }
trait Args[R] { fn args(self) -> R }
impl[T: Item[R], R] Args[R] for Box[T] { fn args(self) -> R = self.value.item() }
fn round[X: Args[R], R](x: X) -> Option[R] = Some(x.args())
pub fn main() with Stdio {
  let a = round(Box { value: 1 })
  let b = round(Box { value: Box { value: 2 } })
  print(a.unwrap_or("none"))
  print(b.unwrap_or("none"))
}
impl[T: Args[R], R] Item[R] for Box[T] { fn item(self) -> R = self.value.args() }
impl Args[String] for Int { fn args(self) -> String = "deep ${self}" }
"#
        ),
        ["n1", "deep 2"]
    );
}

#[test]
fn generic_trait_errors() {
    let err = |rest: &str| compile_err(&format!("{GENERIC_TRAITS}{rest}"));
    // more than one impl fits, and nothing says which
    assert!(err("pub fn main() with Stdio { let x = 5.hole()\n print(\"\") }").contains(
        "the method 'hole' is ambiguous: type Int implements trait 'Hole' more than one way ('Hole[Part]' (line 10), 'Hole[Html]' (line 11)); say which with a type annotation, or call it from a function bounded by the one you mean, such as `[T: Hole[Part]]`"
    ));
    assert!(
        err("fn f[H: Hole[P], P](x: H) -> P = x.hole()\npub fn main() { let _ = f(3) }").contains(
            "the call of 'f' is ambiguous: type Int implements trait 'Hole' more than one way"
        )
    );
    assert!(
        err("fn f[H: Hole[Part] + Hole[Html]](x: H) { let _ = x.hole() }")
            .contains("the method 'hole' is ambiguous: type H implements trait 'Hole' more than one way ('Hole[Part]', 'Hole[Html]')")
    );
    // no impl fits
    assert!(err("pub fn main() { let _ = as_part(true) }").contains(
        "type Bool does not implement trait 'Hole[Part]', which 'as_part' needs for H; add `impl Hole[Part] for Bool { ... }`"
    ));
    assert!(
        err("pub fn main() { let _ = as_html([1]) }")
            .contains("type Array[Int] does not implement trait 'Hole[Html]'")
    );
    assert!(
        err("fn f[T](x: T) -> Part = as_part(x)")
            .contains("add the bound to this function's type parameter: `[T: Hole[Part]]`")
    );
    assert!(err("fn f[T](x: T) -> Part = x.hole()").contains(
        "type T has no method 'hole'; to call it, bound the type parameter: `[T: Hole[P]]`"
    ));
    // the same arguments twice
    assert!(
        err("impl Hole[Part] for Int { fn hole(self) -> Part = Part { text: \"\" } }")
            .contains("trait 'Hole[Part]' is already implemented for type Int (line 10)")
    );
    // the impl's signature, with the trait's arguments
    assert!(err("impl Hole[Int] for Bool { fn hole(self) -> Bool = true }").contains(
        "method 'hole' does not match its declaration in trait 'Hole[Int]': expected `fn hole(self) -> Int`"
    ));
    assert!(
        err("impl Hole[Int] for Bool {}")
            .contains("the impl of trait 'Hole[Int]' for type Bool is missing the method 'hole'")
    );
    // how many arguments
    assert!(
        err("fn f[H: Hole](x: H) = ()")
            .contains("trait 'Hole' takes 1 type argument(s), but 0 were given")
    );
    assert!(
        err("fn f[H: Hole[Int, Int]](x: H) = ()")
            .contains("trait 'Hole' takes 1 type argument(s), but 2 were given")
    );
    assert!(
        err("impl Hole for Bool { fn hole(self) -> Int = 1 }")
            .contains("trait 'Hole' takes 1 type argument(s), but 0 were given")
    );
    assert!(
        err("fn f[T: Show[Int]](x: T) = ()")
            .contains("trait 'Show' takes 0 type argument(s), but 1 were given")
    );
    assert!(err("fn f[H: Hole[Nope]](x: H) = ()").contains("unknown type 'Nope'"));
}

#[test]
fn generic_traits_across_packages() {
    let dir = std::env::temp_dir().join(format!("ayu-generic-traits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tmpl")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("tmpl/t.ayu"),
        r#"
pub struct Part { text: String }
pub trait Hole[P] { fn hole(self) -> P }
impl Hole[Part] for Int { fn hole(self) -> Part = Part { text: "${self}" } }
pub fn part[H: Hole[Part]](x: H) -> String = x.hole().text
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ayu"),
        r#"
import "tmpl"

struct Html { s: String }
impl tmpl.Hole[Html] for Int { fn hole(self) -> Html = Html { s: "<${self}>" } }
impl tmpl.Hole[tmpl.Part] for Bool { fn hole(self) -> tmpl.Part = tmpl.Part { text: "${self}" } }

fn html[H: tmpl.Hole[Html]](x: H) -> String = x.hole().s

pub fn main() with Stdio {
  print("${tmpl.part(1)} ${html(2)} ${tmpl.part(true)}")
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["run", dir.join("main.ayu").to_str().unwrap()]);
    assert!(ok, "{err}");
    assert_eq!(out, "1 <2> true\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn template_literals() {
    let src = format!(
        r#"{TEMPLATES}
fn find(active: Bool, id: Int) -> Sql {{
  let only: Sql = if active {{ t" and active" }} else {{ t"" }}
  t"select * from users where id = ${{id}}${{only}}"
}}

fn noisy(n: Int) -> Int with Stdio {{
  print("hole ${{n}}")
  n
}}

fn wrap[T: Template[Part]](x: Int) -> T = t"(${{x}})"

fn page(n: Int) -> Html = t"<p>${{n}}</p>"

pub fn main() with Stdio {{
  print(render(find(true, 5)))
  print(render(find(false, 6)))
  print(render(t""))
  print(render(t"select 1"))
  print(render(t"select ${{noisy(1)}}, ${{noisy(2)}} from ${{"users"}}"))
  print(render(t"tab\t\${{x}} \"q\" ${{3}}"))
  print(page(7).s)
  let q: Sql = wrap(8)
  print(render(q))
  let each = [1, 2].map(fn(n: Int) -> Sql {{ t"n = ${{n}}" }})
  print(each.map(render).join("; "))
  let t = 3
  let f = fn(t: Int) -> Int {{ t + 1 }}
  print("${{t + 1}} ${{f(t)}}")
}}
"#
    );
    assert_eq!(
        lines(&src),
        [
            "select * from users where id = ? and active [5]",
            "select * from users where id = ? [6]",
            " []",
            "select 1 []",
            "hole 1",
            "hole 2",
            "select ?, ? from 'users' [1, 2]",
            "tab\t${x} \"q\" ? [3]",
            "<p><b>7</b></p>",
            "(?) [8]",
            "n = ? [1]; n = ? [2]",
            "4 4",
        ]
    );
}

/// The typed program keeps each template literal as written (for a later
/// `ayu check --db`): its text, its holes' types and the type it makes.
#[test]
fn template_literals_are_kept_in_the_typed_program() {
    use ayu::types::TyKind;
    let src = format!(
        "{TEMPLATES}\nfn find(id: Int, name: String) -> Sql = t\"select * from users where id = ${{id}} and name = ${{name}}\""
    );
    let p = ayu::check(&src).unwrap();
    let f = p.funcs.iter().find(|f| f.name == "find").unwrap();
    let [t] = f.templates.as_slice() else {
        panic!("{:?}", f.templates)
    };
    assert_eq!(
        t.pieces,
        ["select * from users where id = ", " and name = ", ""]
    );
    let named = |ty| match p.types.kind(ty) {
        TyKind::Adt(a, _) => p.adts[*a].name.clone(),
        other => format!("{other:?}"),
    };
    assert_eq!(named(t.ty), "Sql");
    assert_eq!(named(t.part), "Part");
    assert_eq!(
        t.holes
            .iter()
            .map(|h| format!("{:?}", p.types.kind(*h)))
            .collect::<Vec<_>>(),
        ["Int", "Str"]
    );
}

#[test]
fn template_literal_errors() {
    let err = |body: &str| {
        compile_err(&format!(
            "{TEMPLATES}\npub fn main() with Stdio {{\n{body}\n}}\n"
        ))
    };
    // never a String, either way
    assert!(err("let s: String = t\"x\"").contains(
        "a t\"...\" literal makes a value of a type that implements Template, not a String; for text use \"...\""
    ));
    assert!(err("let q: Sql = \"x\"").contains(
        "type mismatch: expected Sql, found String; a Sql is made by a t\"...\" literal, never from a String"
    ));
    assert!(err("print(t\"x\")").contains(
        "type Int does not implement trait 'Template', which a t\"...\" literal makes a value of"
    ));
    // a hole whose type has no impl
    assert!(err("let q: Sql = t\"a ${true}\"").contains(
        "type Bool does not implement trait 'Hole[Part]', which a hole of a t\"...\" literal of type Sql needs; add `impl Hole[Part] for Bool { ... }`"
    ));
    assert!(err("let h: Html = t\"a ${\"x\"}\"").contains(
        "type String does not implement trait 'Hole[Esc]', which a hole of a t\"...\" literal of type Html needs"
    ));
    assert!(err("let q: Sql = t\"a ${Secret.new(1)}\"").contains(
        "type Secret[Int] does not implement trait 'Hole[Part]', which a hole of a t\"...\" literal of type Sql needs: a Secret is never shown, printed or written as JSON; take the value out with `.expose()` where it is needed"
    ));
    // nothing says which type
    assert!(
        err("let q = t\"a\"")
            .contains("cannot tell which type this t\"...\" literal makes; add a type annotation")
    );
    assert!(
        err("let q: Sql = t\"${t\"x\"}\"")
            .contains("cannot tell which type this t\"...\" literal makes")
    );
    // `from_template` by hand
    let by_hand = "a Template value is made only by a t\"...\" literal, so that its text is what the program wrote; to build one from a String, use the package's own escape hatch (such as `db.unsafe_sql`)";
    assert!(err("let q = Sql.from_template([\"a\"], [])").contains(by_hand));
    assert!(err("let f = fn(s: String) -> Sql { Sql.from_template([s], []) }").contains(by_hand));
    assert!(
        compile_err(&format!(
            "{TEMPLATES}\nfn make[T: Template[Part]](s: String) -> T = T.from_template([s], [])"
        ))
        .contains(by_hand)
    );
    assert!(
        compile_err(&format!(
            "{TEMPLATES}\nimpl Show for Sql {{ fn to_string(self) -> String = Sql.from_template([self.text], []).text }}"
        ))
        .contains(by_hand)
    );
    assert!(
        compile_err("fn f() -> LogMessage = LogMessage.from_template_named([\"a\"], [], [])")
            .contains(by_hand)
    );
    // A literal gives arrays: an impl that takes lists does not fit the
    // trait, and a trait of the program's own that takes them is not one a
    // literal can call.
    assert!(
        compile_err(
            "struct Q { n: Int }\nimpl Template[Int] for Q {\n  fn from_template(pieces: List[String], parts: List[Int]) -> Q = Q { n: parts.len() }\n}\npub fn main() -> Int = 0"
        )
        .contains("does not match its declaration in trait 'Template[Int]': expected `fn from_template(Array[String], Array[Int]) -> Q`")
    );
    assert!(
        compile_err(
            "trait Template[P] { fn from_template(pieces: List[String], parts: List[P]) -> Self }\ntrait Hole[P] { fn hole(self) -> P }\nstruct Q { n: Int }\nimpl Template[Int] for Q {\n  fn from_template(pieces: List[String], parts: List[Int]) -> Q = Q { n: parts.len() }\n}\nimpl Hole[Int] for Int { fn hole(self) -> Int = self }\nfn f() -> Q = t\"a ${1}\""
        )
        .contains("a t\"...\" literal needs the prelude's traits Template and Hole, but this program defines a trait of one of those names in another shape")
    );
}

#[test]
fn example_traits() {
    assert_eq!(
        lines(&example("traits")),
        [
            "hand:   [Q♦, 3♥, 10♠]",
            "sorted: [3♥, 10♠, Q♦]",
            "points: 23",
            "Q♦ beats 3♥: true",
            r#"["apple", "fig", "pear"] true Some(3)"#,
            "[HighCard(13), Pair(2), Pair(9), Flush]"
        ]
    );
}

#[test]
fn derived_eq_ord_and_show() {
    let src = r#"
struct Card derives Eq, Ord, Show { rank: Int, suit: String }
enum Shape derives Eq, Ord, Show { Dot, Circle(Float), Rect(w: Float, h: Float) }
struct Pair[A, B] derives Eq, Show { a: A, b: B }
enum Tree[T] derives Eq, Ord, Show { Leaf, Node(Tree[T], T, Tree[T]) }
enum One derives Eq, Ord, Show { Only(Int) }
struct Empty derives Eq, Ord, Show {}

pub fn main() with Stdio {
  let c = Card { rank: 3, suit: "♥" }
  print("${c} ${c == Card { rank: 3, suit: "♥" }} ${c < Card { rank: 3, suit: "♠" }} ${c != c}")
  print("${[Dot, Circle(1.5), Rect(w: 2.0, h: 3.0)].to_list()} ${Circle(1.0) < Rect(w: 0.0, h: 0.0)} ${Rect(w: 1.0, h: 2.0) < Rect(w: 1.0, h: 1.0)} ${Dot == Dot}")
  print("${Pair { a: 1, b: Some("x") }} ${Pair { a: [1].to_list(), b: 'c' } == Pair { a: [1].to_list(), b: 'c' }}")
  let t = Node(Leaf, 2, Node(Leaf, 3, Leaf))
  print("${t} ${t == t} ${t < Node(Leaf, 2, Leaf)} ${Only(1) < Only(2)} ${Empty {}} ${Empty {} == Empty {}}")
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"Card { rank: 3, suit: "♥" } true false false"#,
            "[Dot, Circle(1.5), Rect(2.0, 3.0)] true false true",
            r#"Pair { a: 1, b: Some("x") } true"#,
            "Node(Leaf, 2, Node(Leaf, 3, Leaf)) true false true Empty true"
        ]
    );
    assert!(
        compile_err("struct P { x: Int }\nstruct Q derives Eq { p: P }")
            .contains("2:18: `==` needs type P to implement trait 'Eq'")
    );
    assert!(
        compile_err("struct Q derives Show { f: fn() -> Int }")
            .contains("1:18: cannot turn a function (fn() -> Int) into text")
    );
    assert!(compile_err("struct Q derives Clone { x: Int }").contains(
        "cannot derive 'Clone'; what can be derived is Eq, Ord, Hash, Show, Json, FromJson, ToJson, Xml, FromXml, ToXml, Args, Route, Database, Table, Row and With"
    ));
    assert!(compile_err("struct Q derives Eq, Eq { x: Int }").contains("'Eq' is derived twice"));
    // `With`: a copy with some fields replaced, for any field's type, in a
    // generic struct too; the types are the struct's own, imports and all.
    assert_eq!(
        printed(
            "import \"std/json\" as j\nstruct B[T] derives With { a: T, p: (Int, String), c: j.Value, f: fn(T) -> T }\npub fn main() with Stdio {\n  let b = B { a: 1, p: (1, \"x\"), c: j.Int(1), f: fn(x: Int) -> Int { x } }\n  let c = b.with(a: 2, p: (3, \"y\"), c: j.String(\"v\"), f: fn(x: Int) -> Int { x * 10 })\n  let g = c.f\n  print(\"${c.a} ${c.p} ${j.write(c.c)} ${g(c.a)}\")\n}"
        )
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>(),
        [r#"2 (3, "y") "v" 20"#]);
    // A struct with a capability variable: the copy may do what the value did,
    // and no more than its type says.
    let job = "struct Job[T, e] derives With { name: String, run: fn(T) -> T with e }\nfn said(n: Int) -> Int with Stdio {\n  print(\"${n}\")\n  n * 2\n}\n";
    assert_eq!(
        printed(&format!(
            "{job}pub fn main() with Stdio {{\n  let j = Job {{ name: \"a\", run: said }}\n  let k = j.with(name: \"b\").with(run: fn(n: Int) -> Int with Stdio {{ said(n + 1) }})\n  let n = (k.run)(1)\n  print(\"${{k.name}} ${{n}}\")\n}}"
        ))
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>(),
        ["2", "b 4"]
    );
    let e = compile_err(&format!(
        "{job}fn pure(j: Job[Int]) -> Int = (j.run)(1)\nfn f(j: Job[Int, Stdio]) -> Int = pure(j.with(name: \"b\"))"
    ));
    assert!(
        e.contains("expected Job[Int, ], found Job[Int, Stdio]"),
        "{e}"
    );
    let e = compile_err(&format!(
        "{job}fn f(j: Job[Int]) -> Job[Int] = j.with(run: said)"
    ));
    assert!(
        e.contains("the capability variables of 'Job.with(run: ...)'"),
        "{e}"
    );
    // The other traits hold whatever the variable stands for.
    assert_eq!(
        printed(
            "import \"std/json\"\nstruct Hook[T, e] derives Show, Eq, Ord, Hash, Json { name: T }\nfn named[e](name: String, f: fn() -> () with e) -> Hook[String, e] = Hook { name: name }\nfn hi() with Stdio { print(\"hi\") }\npub fn main() with Stdio {\n  let h = named(\"a\", hi)\n  print(\"${h} ${h == h} ${h < h} ${Map.new().insert(h, 1).get_or(h, 0)} ${json.write(h)}\")\n}"
        )
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>(),
        [r#"Hook { name: "a" } true false 1 {"name":"a"}"#]
    );
    assert!(compile_err("enum E derives With { A }").contains(
        "1:16: `With` is derived for a struct, whose fields `x.with(field: value)` changes"
    ));
    // A `with_a` of the program's own is a function as any other.
    assert_eq!(
        call(
            "struct S derives With { a: Int, b: Int }\nimpl S { fn with_a(self, a: Int) -> S = S { a: a * 10, b: self.b } }\npub fn f() -> Int { let s = S { a: 1, b: 2 }.with_a(3).with(b: 4)\n s.a + s.b }",
            "f",
            &[]
        ),
        Some(34)
    );
    // Each value sees `x` as it was, and they are worked out as written.
    assert_eq!(
        printed(
            "struct P derives With { a: Int, b: Int, c: Int }\nfn said(n: Int) -> Int with Stdio {\n  print(\"${n}\")\n  n\n}\npub fn main() with Stdio {\n  let p = P { a: 1, b: 2, c: 3 }\n  let q = p.with(b: said(p.a), a: said(p.b))\n  print(\"${q.a} ${q.b} ${q.c}, ${p.a} ${p.b}\")\n}"
        )
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>(),
        ["1", "2", "2 1 3, 1 2"]
    );
    for (call, says) in [
        ("s.with(a: \"x\")", "expected Int, found String"),
        ("s.with(aa: 1)", "S has no field 'aa'; its fields are a, b"),
        ("s.with(a: 1, a: 2)", "`a:` is given twice"),
        (
            "s.with(a: 1, 2)",
            "`with` takes each value by the name of its field",
        ),
        ("s.with()", "`with()` changes nothing"),
        ("s.with_a(1)", "write `x.with(a: ...)`"),
        (
            "s.with(b: T { a: 1 }.with(a: 2).a)",
            "needs `struct T derives With`",
        ),
        ("s.with(b: 1.with(a: 2))", "Int has none"),
        ("with(a: 1)", "alone is of `self`"),
    ] {
        let e = compile_err(&format!(
            "struct S derives With {{ a: Int, b: Int }}\nstruct T {{ a: Int }}\nfn f(s: S) -> S = {call}"
        ));
        assert!(e.contains(says) && !e.contains('?'), "{call}: {e}");
    }
    assert!(
        compile_err("struct S { a: Int }\nimpl S { fn with(self, *, a: Int) -> S = S { a: a } }")
            .contains("name this function something else")
    );
    // With `derives Table`, the program's `table` is used, and the derived
    // `as`, which does not call it, still works.
    assert_eq!(
        printed(
            "import \"std/db\"\n@table(\"orders\")\nstruct Order derives Table, Row { id: Int }\nimpl Order { fn table() -> Int = 7 }\npub fn main() with Stdio {\n  let o = Order.as(\"o\")\n  let _ = o\n  print(Order.table())\n}"
        )
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>(),
        ["7"]
    );
    // A trait's methods are not given way: they are written together.
    assert!(
        compile_err("struct S derives Show { a: Int }\nimpl Show for S { fn to_string(self) -> String = \"s\" }")
            .contains("trait 'Show' is already implemented for type S")
    );
    // The value given has the field's type.
    assert!(
        compile_err("struct S derives With { a: Int }\nfn f(s: S) -> S = s.with(a: \"x\")")
            .contains("type mismatch: expected Int, found String")
    );
    assert!(
        compile_err(
            "struct Q derives Eq { x: Int }\nimpl Eq for Q { fn eq(self, o: Q) -> Bool = true }"
        )
        .contains("trait 'Eq' is already implemented for type Q (line 1)")
    );
}

#[test]
fn derived_json() {
    // The package is found by its path, whatever the file calls it, and the
    // impl's own names do not meet the program's (`json`, `value`, `name`).
    let out = lines(
        "import \"std/json\" as j\n\
         enum Kind derives Eq, Show, Json { Plain, Sized(Int), Named(name: String, value: Option[Int]) }\n\
         struct Box[T] derives Eq, Show, Json { json: T, value: List[Kind], name: Option[String] }\n\
         pub fn main() with Stdio {\n\
           let b = Box { json: 1, value: [Plain, Sized(2), Named(name: \"n\", value: None)].to_list(), name: None }\n\
           print(j.write(b))\n\
           let back: Result[Box[Int], j.Error] = j.read(j.write(b))\n\
           print(\"${back == Ok(b)}\")\n\
           let bad: Result[Box[Int], j.Error] = j.read(\"{\\\"json\\\": 1, \\\"value\\\": [{\\\"type\\\": \\\"Big\\\"}]}\")\n\
           print(\"${bad}\")\n\
         }",
    );
    assert_eq!(
        out,
        [
            r#"{"json":1,"value":[{"type":"Plain"},{"type":"Sized","value":2},{"type":"Named","value":{"name":"n","value":null}}],"name":null}"#,
            "true",
            r#"Err(value[0].type: expected "Plain", "Sized" or "Named", found another String)"#,
        ]
    );
    // An endpoint and a server are made by `std/http`, not by hand.
    let by_hand =
        |body: &str| compile_err(&format!("import \"std/http\"\n{body}\npub fn main() {{}}"));
    assert!(by_hand(
        "fn e() -> http.Endpoint[(), Int] = http.Endpoint { method: \"GET\", path: \"/x\", status: 204 }"
    )
    .contains("'std/http.Endpoint' cannot be built outside its package \"std/http\": it is opaque"));
    assert!(by_hand("fn p(e: http.Endpoint[(), Int]) -> String = e.path").contains("opaque"));
    assert!(by_hand("fn s(s: http.Server) -> Int = s.port").contains("opaque"));
    // `Json` is two traits: a type may be only read, or only written.
    let only = |derives: &str, body: &str| {
        compile_err(&format!(
            "import \"std/json\"\nimport \"std/http\"\nstruct Login derives {derives} {{ password: String }}\n{body}"
        ))
    };
    assert!(
        only(
            "FromJson",
            "pub fn leak(l: Login) -> http.Response = http.json(200, l)"
        )
        .contains(
            "type Login does not implement trait 'std/json.ToJson', which 'std/http.json' needs"
        )
    );
    assert!(
        only(
            "ToJson",
            "pub fn back(s: String) -> Result[Login, json.Error] = json.read(s)"
        )
        .contains(
            "type Login does not implement trait 'std/json.FromJson', which 'std/json.read' needs"
        )
    );
    // A secret is read and never written: what holds one has no `ToJson`.
    let holds = |derives: &str| {
        compile_err(&format!(
            "import \"std/json\"\nstruct Login derives {derives} {{ password: Secret[String] }}\npub fn main() {{}}"
        ))
    };
    assert!(holds("Json").contains("Secret"), "{}", holds("Json"));
    assert!(compile(
        "import \"std/json\"\nstruct Login derives FromJson { password: Secret[String], email: PII[String] }\npub fn main() {}"
    )
    .is_ok());
    assert!(only("Json, ToJson", "").contains("3:28: 'ToJson' is derived twice"));
    assert!(only("FromJson, Json", "").contains("3:32: 'Json' is derived twice"));
    assert_eq!(
        lines(
            "import \"std/json\"\nstruct In derives FromJson, Show { a: Int }\nstruct Out derives ToJson { a: Int }\n\
             pub fn main() with Stdio {\n  let x: Result[In, json.Error] = json.read(\"{\\\"a\\\": 1}\")\n  print(\"${x}\")\n  print(json.write(Out { a: 2 }))\n}"
        ),
        ["Ok(In { a: 1 })", "{\"a\":2}"]
    );
    assert!(compile_err("struct Q derives Json { x: Int }").contains(
        "1:18: `Json` is the trait of the standard package: to derive it, add `import \"std/json\"`"
    ));
    assert!(
        compile_err("import \"std/json\"\nstruct P { x: Int }\nstruct Q derives Json { p: P }")
            .contains("3:18: type P does not implement trait 'std/json.ToJson'")
    );
}

#[test]
fn json_attributes() {
    // A field and a constructor under another name, and a type that refuses
    // the keys it does not know.
    let src = r##"
import "std/json"

@json(strict)
struct Todo derives Eq, Show, Json {
  id: Int
  @json(name: "created_at")
  created: String
  @json(name: "a \"b\" \\ $c \${d}")
  odd: Option[Int]
}

@json(strict)
struct Nothing derives Json {}

struct Loose derives Json {
  @json(name: "ID")
  id: Int
}

enum Status derives Eq, Show, Json {
  @json(name: "in_progress")
  InProgress
  Done
}

enum Shape derives Eq, Show, Json {
  @json(name: "dot")
  Dot
  @json(name: "circle \"c\"")
  Circle(Float)
  Rect(Float, Float)
}

// No keys but its own, in its object and in a constructor's named values.
@json(strict)
enum Part derives Eq, Show, Json {
  Note(body: String)
  Line
  Pair(Int, Int)
}

// Without `strict`, other keys are not read.
enum Lax derives Eq, Show, Json {
  Memo(body: String)
}

fn out[T: json.ToJson + PIIFree](r: Result[T, json.Error]) -> String = match r {
  Ok(x) => json.write(x),
  Err(e) => "error ${e}",
}

pub fn main() with Stdio {
  let t = Todo { id: 1, created: "now", odd: Some(2) }
  print(json.write(t))
  let back: Result[Todo, json.Error] = json.read(json.write(t))
  print("${back == Ok(t)}")
  let old: Result[Todo, json.Error] = json.read("{\"id\": 1, \"created\": \"x\"}")
  print(out(old))
  let more: Result[List[Todo], json.Error] = json.read("[{\"id\": 1, \"created_at\": \"x\", \"colour\": 1}]")
  print(out(more))
  let array: Result[Todo, json.Error] = json.read("[1]")
  print(out(array))
  let nothing: Result[Nothing, json.Error] = json.read("{\"a b\": 1}")
  print(out(nothing))
  let none: Result[Nothing, json.Error] = json.read("{}")
  print(out(none))
  let loose: Result[Loose, json.Error] = json.read("{\"ID\": 1, \"id\": 2, \"x\": 3}")
  print(out(loose))
  let missing: Result[Loose, json.Error] = json.read("{\"id\": 2}")
  print(out(missing))
  print(json.write([InProgress, Done].to_list()))
  let all: Result[List[Status], json.Error] = json.read("[\"in_progress\", \"Done\"]")
  print("${all == Ok([InProgress, Done].to_list())}")
  let own: Result[List[Status], json.Error] = json.read("[\"InProgress\"]")
  print(out(own))
  let shapes = [Dot, Circle(1.5), Rect(1.0, 2.0)].to_list()
  print(json.write(shapes))
  let same: Result[List[Shape], json.Error] = json.read(json.write(shapes))
  print("${same == Ok(shapes)}")
  let shape: Result[Shape, json.Error] = json.read("{\"type\": \"Dot\"}")
  print(out(shape))
  let parts: Result[List[Part], json.Error] = json.read("[{\"type\": \"Note\", \"value\": {\"body\": \"a\"}}, {\"type\": \"Line\"}, {\"type\": \"Pair\", \"value\": [1, 2]}]")
  print(out(parts))
  let prop: Result[List[Part], json.Error] = json.read("[{\"type\": \"Note\", \"value\": {\"body\": \"a\", \"colour\": \"red\"}}]")
  print(out(prop))
  let beside: Result[Part, json.Error] = json.read("{\"type\": \"Line\", \"size\": 2}")
  print(out(beside))
  let lax: Result[Lax, json.Error] = json.read("{\"type\": \"Memo\", \"value\": {\"body\": \"a\", \"colour\": \"red\"}, \"size\": 2}")
  print(out(lax))
}
"##;
    assert_eq!(
        lines(src),
        [
            r#"{"id":1,"created_at":"now","a \"b\" \\ $c ${d}":2}"#,
            "true",
            "error created: not a field of Todo",
            "error [0].colour: not a field of Todo",
            "error expected an object, found an array",
            r#"error ["a b"]: not a field of Nothing"#,
            "{}",
            r#"{"ID":1}"#,
            "error ID: the field is missing",
            r#"["in_progress","Done"]"#,
            "true",
            r#"error [0]: expected "in_progress" or "Done", found another String"#,
            r#"[{"type":"dot"},{"type":"circle \"c\"","value":1.5},{"type":"Rect","value":[1.0,2.0]}]"#,
            "true",
            r#"error type: expected "dot", "circle \"c\"" or "Rect", found another String"#,
            r#"[{"type":"Note","value":{"body":"a"}},{"type":"Line"},{"type":"Pair","value":[1,2]}]"#,
            "error [0].value.colour: not a field of Note",
            "error size: not a field of Part",
            r#"{"type":"Memo","value":{"body":"a"}}"#,
        ]
    );
    // What `@json` may say is checked where it is written.
    let errors = [
        (
            "@json(name: \"p\")\nstruct P derives Json { x: Int }",
            r#"2:7: `@json` before a struct takes `strict`, `omit_none` and `names: "..."`, not 'name'; `name: "..."` goes before a field or a constructor"#,
        ),
        (
            "@json(strict: true)\nstruct P derives Json { x: Int }",
            "2:7: `strict` takes no value: `@json(strict)`",
        ),
        (
            "@json(strict)\n@json(strict)\nstruct P derives Json { x: Int }",
            "3:7: 'strict' is given twice",
        ),
        (
            "@json(omit_none)\nenum E derives Json { A }",
            "2:7: `omit_none` is for a struct and its fields",
        ),
        (
            "struct P derives Json {\n  @json(strict)\n  x: Int\n}",
            r#"3:9: `@json` before a field takes `name: "..."` and `omit_none`, not 'strict'"#,
        ),
        (
            "enum E derives Json {\n  @json(name: 1)\n  A\n}",
            r#"3:9: `name` takes a string: `@json(name: "created_at")`"#,
        ),
        (
            "struct P derives Json {\n  @json(name: \"a\\tb\")\n  x: Int\n}",
            "3:9: a name in the JSON cannot hold a control character",
        ),
        (
            "struct P derives Json {\n  y: Int\n  @json(name: \"y\")\n  x: Int\n}",
            r#"4:9: two fields are "y" in the JSON: 'y' and 'x'"#,
        ),
        (
            "enum E derives Json {\n  @json(name: \"B\")\n  A\n  B\n}",
            r#"3:9: two constructors are "B" in the JSON: 'A' and 'B'"#,
        ),
    ];
    for (src, message) in errors {
        let found = compile_err(&format!("import \"std/json\"\n{src}"));
        assert!(found.contains(message), "{src}: {found}");
    }
    // Two with one name in Ayu are the type checker's to report, as they are
    // for a type that does not derive `Json`.
    for (src, message) in [
        ("struct P { a: Int, a: Bool }", "1:20: duplicate field 'a'"),
        ("enum E { A, A }", "1:13: constructor 'A' is defined twice"),
        (
            "import \"std/json\"\nstruct P derives Json { a: Int, a: Bool }",
            "2:33: duplicate field 'a'",
        ),
        (
            "import \"std/json\"\nenum E derives Json { A, A }",
            "2:26: constructor 'A' is defined twice",
        ),
    ] {
        let found = compile_err(src);
        assert!(found.contains(message), "{src}: {found}");
    }
}

#[test]
fn json_omit_none() {
    // `omit_none` before a struct is for each of its fields that is an
    // `Option`, and before a field for that one: a `None` is left out, and
    // read back as it always was.
    let src = r##"
import "std/json"

@json(omit_none)
struct A derives Eq, Show, Json {
  id: Int
  note: Option[String]
  @json(name: "n")
  count: Option[Int]
}

@json(strict)
struct B derives Eq, Show, Json {
  @json(omit_none)
  a: Option[Int]
  b: Option[Int]
  @json(omit_none, name: "c d")
  c: Option[List[Int]]
}

pub fn main() with Stdio {
  print(json.write([A { id: 1, note: None, count: None }, A { id: 2, note: Some("x"), count: Some(0) }].to_list()))
  let b = B { a: None, b: None, c: None }
  print(json.write(b))
  let back: Result[B, json.Error] = json.read(json.write(b))
  print("${back == Ok(b)}")
  print(json.write(B { a: Some(1), b: Some(2), c: Some([].to_list()) }))
}
"##;
    assert_eq!(
        lines(src),
        [
            r#"[{"id":1},{"id":2,"note":"x","n":0}]"#,
            r#"{"b":null}"#,
            "true",
            r#"{"a":1,"b":2,"c d":[]}"#,
        ]
    );
    let errors = [
        (
            "struct P derives Json {\n  @json(omit_none)\n  a: Int\n}",
            "3:9: `omit_none` is for a field whose type is written `Option[...]`",
        ),
        (
            "@json(omit_none: true)\nstruct P derives Json { a: Int }",
            "2:7: `omit_none` takes no value: `@json(omit_none)`",
        ),
        (
            "@json(omit_none)\nenum E derives Json { A }",
            "2:7: `omit_none` is for a struct and its fields",
        ),
        (
            "enum E derives Json {\n  @json(omit_none)\n  A(Option[Int])\n}",
            r#"3:9: `@json` before a constructor takes `name: "..."`, not 'omit_none'"#,
        ),
        (
            "@json(omit)\nstruct P derives Json { a: Int }",
            r#"2:7: `@json` before a struct takes `strict`, `omit_none` and `names: "..."`, not 'omit'; `name: "..."` goes before a field or a constructor"#,
        ),
        (
            "struct P derives Json {\n  @json(omit)\n  a: Int\n}",
            r#"3:9: `@json` before a field takes `name: "..."` and `omit_none`, not 'omit'"#,
        ),
    ];
    for (src, message) in errors {
        let found = compile_err(&format!("import \"std/json\"\n{src}"));
        assert!(found.contains(message), "{src}: {found}");
    }
}

#[test]
fn json_names_rule() {
    // `names` before a type is the rule for the names of its fields or its
    // constructors in the JSON; a `name` of their own comes first.
    let src = r##"
import "std/json"

@json(names: "camelCase", omit_none)
struct A derives Eq, Show, Json {
  created_at: String
  v2_api_url: Option[Int]
  @json(name: "ID")
  user_id: Int
  _x__y_: Int
}

@json(names: "PascalCase")
struct B derives Json { created_at: Int, x: Int }

@json(names: "kebab-case")
struct C derives Json { created_at: Int, x9y: Int }

@json(names: "SCREAMING_SNAKE_CASE")
struct D derives Json { created_at: Int }

@json(names: "snake_case")
enum E derives Eq, Show, Json {
  InProgress
  HTTPServer
  Sha256Sum
  @json(name: "DONE")
  Done
  X
}

@json(names: "kebab-case")
enum F derives Json { InFlight(Int), ABTest }

@json(names: "camelCase")
enum G derives Json { GoingOn, ABTest2, HTTPServer2Go }

@json(names: "SCREAMING_SNAKE_CASE")
enum H derives Json { StillOn, Ok2 }

pub fn main() with Stdio {
  let a = A { created_at: "t", v2_api_url: None, user_id: 3, _x__y_: 1 }
  print(json.write(a))
  let back: Result[A, json.Error] = json.read(json.write(a))
  print("${back == Ok(a)}")
  print(json.write(B { created_at: 1, x: 2 }))
  print(json.write(C { created_at: 1, x9y: 2 }))
  print(json.write(D { created_at: 1 }))
  let es = [InProgress, HTTPServer, Sha256Sum, Done, X].to_list()
  print(json.write(es))
  let eb: Result[List[E], json.Error] = json.read(json.write(es))
  print("${eb == Ok(es)}")
  let bad: Result[E, json.Error] = json.read("\"InProgress\"")
  print("${bad}")
  print(json.write([InFlight(1), ABTest].to_list()))
  let g: List[G] = [GoingOn, ABTest2, HTTPServer2Go].to_list()
  print(json.write(g))
  let h: List[H] = [StillOn, Ok2].to_list()
  print(json.write(h))
}
"##;
    assert_eq!(
        lines(src),
        [
            r#"{"createdAt":"t","ID":3,"xY":1}"#,
            "true",
            r#"{"CreatedAt":1,"X":2}"#,
            r#"{"created-at":1,"x9y":2}"#,
            r#"{"CREATED_AT":1}"#,
            r#"["in_progress","http_server","sha256_sum","DONE","x"]"#,
            "true",
            r#"Err(expected "in_progress", "http_server", "sha256_sum", "DONE" or "x", found another String)"#,
            r#"[{"type":"in-flight","value":1},{"type":"ab-test"}]"#,
            r#"["goingOn","abTest2","httpServer2Go"]"#,
            r#"["STILL_ON","OK2"]"#,
        ]
    );
    let errors = [
        (
            "@json(names: \"camel\")\nstruct P derives Json { a: Int }",
            r#"2:7: `names` takes a rule: "camelCase", "PascalCase", "snake_case", "kebab-case" or "SCREAMING_SNAKE_CASE""#,
        ),
        (
            "struct P derives Json {\n  @json(names: \"camelCase\")\n  a: Int\n}",
            r#"3:9: `@json` before a field takes `name: "..."` and `omit_none`, not 'names'"#,
        ),
        (
            "@json(names: \"camelCase\")\nstruct P derives Json { a_b: Int, a__b: Int }",
            r#"2:7: two fields are "aB" in the JSON: 'a_b' and 'a__b'"#,
        ),
        (
            "@json(names: \"camelCase\")\nstruct P derives Json {\n  a_b: Int\n  @json(name: \"aB\")\n  c: Int\n}",
            r#"5:9: two fields are "aB" in the JSON: 'a_b' and 'c'"#,
        ),
        (
            "@json(x)\nenum E derives Json { A }",
            r#"2:7: `@json` before an enum takes `strict` and `names: "..."`, not 'x'; `name: "..."` goes before a field or a constructor"#,
        ),
    ];
    for (src, message) in errors {
        let found = compile_err(&format!("import \"std/json\"\n{src}"));
        assert!(found.contains(message), "{src}: {found}");
    }
}

#[test]
fn tuples() {
    let src = r#"
fn divmod(a: Int, b: Int) -> (Int, Int) = (a / b, a % b)
fn swap[A, B](p: (A, B)) -> (B, A) = match p { (a, b) => (b, a) }
pub fn main() with Stdio {
  let (q, r) = divmod(17, 5)
  print("${q} ${r}")
  let p = (("x", 1), 2.5, true)
  print("${p} ${p.0.1} ${p.1} ${swap((1, "one"))}")
  print("${(1, 2) == (1, 2)} ${(1, "b") < (1, "c")} ${(2, "a") < (1, "z")}")
  print(match (q > 2, r) {
    (true, 0) => "a"
    (true, _) => "b"
    (false, _) => "c"
  })
  let m = Map.from_list([("b", 2), ("a", 1), ("b", 3)].to_list())
  print("${m} ${m.entries()}")
  print("${[1, 2, 3].to_list().zip(["x", "y"].to_list())} ${["p", "q"].to_list().enumerate()}")
  let ((a, b), c) = ((1, 2), 3)
  print(a + b + c)
}
"#;
    assert_eq!(
        lines(src),
        [
            "3 2",
            r#"(("x", 1), 2.5, true) 1 2.5 ("one", 1)"#,
            "true true false",
            "b",
            r#"{"a": 1, "b": 3} [("a", 1), ("b", 3)]"#,
            r#"[(1, "x"), (2, "y")] [(0, "p"), (1, "q")]"#,
            "6",
        ]
    );
}

#[test]
fn tuple_errors() {
    let err = compile_err("fn f() -> (Int, String) = 1");
    assert!(err.contains("expected (Int, String), found Int"), "{err}");
    let err = compile_err("fn f(p: (Int, Int)) -> Int = p.2");
    assert!(
        err.contains("a tuple of type (Int, Int) has the fields 0 to 1, not '2'"),
        "{err}"
    );
    let err = compile_err("fn f() -> Int { let (a, b, c) = (1, 2); a }");
    assert!(
        err.contains("a pattern for a tuple of 3 elements, but the value has type (Int, Int)"),
        "{err}"
    );
    let err = compile_err("fn f() = (1, 2, 3, 4, 5, 6, 7)");
    assert!(err.contains("a tuple has at most 6 elements"), "{err}");
}

#[test]
fn trait_functions_on_type_parameters() {
    // A trait's function without `self`, called on a type parameter, on
    // `Self` in a default, and on a named type through the default.
    let src = "
trait Make {
  fn make(n: Int) -> Self
  fn twice(n: Int) -> Self = Self.make(n * 2)
}

struct Box { v: Int }

impl Make for Box {
  fn make(n: Int) -> Box = Box { v: n }
}

impl Make for Int {
  fn make(n: Int) -> Int = n + 100
}

fn build[T: Make](n: Int) -> T = T.make(n)

fn both[T: Make](n: Int) -> List[T] = [T.make(n), T.twice(n)].to_list()

pub fn main() with Stdio {
  let b: Box = build(1)
  let i: Int = build(2)
  let xs: List[Box] = both(3)
  let ys: List[Int] = both(4)
  print(\"${b.v} ${i} ${xs.map(fn(x: Box) -> Int { x.v })} ${ys} ${Box.twice(5).v}\")
}
";
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["1 102 [3, 6] [104, 108] 10"]);
    let err =
        compile_err("trait Make {\n  fn make(n: Int) -> Self\n}\nfn f[T](n: Int) -> T = T.make(n)");
    assert!(
        err.contains("type parameter T has no function 'make'; to call it, bound the type parameter: `[T: Make]`"),
        "{err}"
    );
}

/// A parameter may be a pattern that matches every value: a tuple, `_`, or a
/// one-constructor enum; so may a `let`.
#[test]
fn parameters_and_lets_take_patterns() {
    let src = std::fs::read_to_string("tests/data/param_patterns.ayu").unwrap();
    assert_eq!(call(&src, "main", &[]), Some(16));
    let e = compile_err("fn f(Some(x): Option[Int]) -> Int = x\n");
    assert!(
        e.contains(
            "1:6: a parameter's pattern must match every value, and this one does not match None"
        ),
        "{e}"
    );
    let e = compile_err("fn f((a, b): Int) -> Int = a\n");
    assert!(e.contains("a pattern for a tuple of 2 elements"), "{e}");
}

/// An array pattern takes an array or a slice apart by its length: it
/// matches what the same test written with `len` and `at` matches, binds a
/// part without copying it, and the arms must take every length.
#[test]
fn array_patterns_take_an_array_or_a_slice_apart() {
    let src = std::fs::read_to_string("tests/data/array_patterns.ayu").unwrap();
    assert_eq!(
        lines(&src),
        [
            "1 2 [3] 4 5",
            "1a",
            "second 2",
            "1 left",
            "-1 7",
            "1 [2, 3] [99, 2, 3]",
        ]
    );
    // Every array of up to 6 elements out of three values (1 + 3 + ... + 3^6),
    // and each of its parts that end where it ends (len + 1 of them).
    let arrays: i64 = (0..=6).map(|len| 3i64.pow(len)).sum();
    let parts: i64 = (0..=6)
        .map(|len| 3i64.pow(len) * (i64::from(len) + 1))
        .sum();
    assert_eq!(call(&src, "agree", &[]), Some(arrays + parts));
    let expected: i64 = (0..2000i64).map(|i| i * 7 % 13).sum();
    assert_eq!(call(&src, "summed", &[2000]), Some(expected));
    // Taking the rest does not copy it.
    assert_linear(&wasm(&src), "summed", 500);
    let f = |arms: &str| {
        compile_err(&format!(
            "fn f(a: Array[Int]) -> Int = match a {{ {arms} }}\n"
        ))
    };
    for (arms, error) in [
        // The lengths no arm takes.
        (
            "[] => 0, [x] => x",
            "non-exhaustive match: not covered: [_, _, ..]",
        ),
        (
            "[x, y, ..] => x + y, [] => 0",
            "non-exhaustive match: not covered: [_]",
        ),
        ("[_, _, _, ..] => 0", "not covered: [], [_], [_, _]"),
        (
            "[x] => x, [_, _, _] => 3",
            "not covered: [], [_, _], [_, _, _, _, ..]",
        ),
        // An arm that may not match, or has a guard, takes no length.
        ("[] => 0, [0, ..] => 1", "not covered: [_, ..]"),
        ("[] => 0, [x, ..] if x > 0 => 1", "not covered: [_, ..]"),
        ("[.., 0] => 0, [] => 1", "not covered: [_, ..]"),
        // An arm after those that take every length.
        (
            "[] => 0, [x, ..] => x, [y] => y",
            "1:63: this arm is never reached",
        ),
        ("all => all.len(), [] => 0", "this arm is never reached"),
        // `[..]` takes every length, as `_` does.
        ("[] => 0, [..] => 1, [x] => x", "this arm is never reached"),
        ("[..] => 1, _ => 2", "this arm is never reached"),
        ("[..a, x, ..b] => x", "an array pattern has one `..` part"),
        (
            "[x, .._] => x, [] => 0",
            "expected a name for the part, as in `..rest`, or `..` alone",
        ),
        (
            "[] => 0, Some(x) => 1, _ => 2",
            "expected an array pattern, as the other arms are",
        ),
        (
            "[\"a\", ..] => 0, _ => 1",
            "1:41: expected a pattern of type Int, found a string",
        ),
    ] {
        let e = f(arms);
        assert!(e.contains(error), "{arms}: {e}");
    }
    for (src, error) in [
        (
            "fn f(a: List[Int]) -> Int = match a { [] => 0, [x, ..] => x }",
            "an array pattern matches an Array or a Slice, found List[Int]; a List is taken apart with `Cons(first, rest)` and `Nil`",
        ),
        (
            "fn f(a: Option[Array[Int]]) -> Int = match a { Some([]) => 0, _ => 1 }",
            "an array pattern is an arm of a `match` on an array or a slice",
        ),
        (
            "fn f(a: Array[Int]) -> Int { let [x] = a\n x }",
            "expected a variable name, found '['",
        ),
        (
            "fn f([x, ..]: Array[Int]) -> Int = x",
            "expected a parameter name, found '['",
        ),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
    // A comma may follow the last element, and `[..]` is any array.
    let commas = "fn f(a: Array[Int]) -> Int = match a { [x, y,] => x + y, [x, ..rest,] => x + rest.len(), [..] => 0 - 1 }\npub fn main() -> Int = f([3, 4]) * 100 + f([5, 6, 7]) * 10 + f(Array.new())\n";
    assert_eq!(call(commas, "main", &[]), Some(700 + 70 - 1));
    // A program's own `Slice` is not the prelude's.
    let own = "struct Slice { grams: Int }\nfn first(a: Array[Int]) -> Int = match a { [] => 0, [x, ..rest] => x + rest.len() }\npub fn main() -> Int = first([5, 6, 7]) + Slice { grams: 40 }.grams\n";
    assert_eq!(call(own, "main", &[]), Some(47));
}

// ------------------------------------------------------- struct patterns

/// `let Point { x, y } = p` and `Point { x: 0, y }` in a match: a struct
/// taken apart, naming every field.
#[test]
fn struct_patterns_take_a_struct_apart() {
    let src = r#"
struct Point { x: Int, y: Int }
struct Line { from: Point, to: Point, label: String }
struct Page[T] { items: List[T], total: Int }

fn norm(Point { x, y }: Point) -> Int = x * x + y * y

fn axis(p: Option[Point]) -> String = match p {
  Some(Point { x: 0, y: 0 }) => "origin",
  Some(Point { x: 0, y }) => "on the y axis at ${y}",
  Some(Point { x, y: 0 }) => "on the x axis at ${x}",
  Some(Point { x: _, y: _ }) => "elsewhere",
  None => "nowhere",
}

pub fn main() with Stdio {
  let p = Point { x: 3, y: 4 }
  let Point { x, y: why } = p
  print("${x} ${why} ${norm(p)}")
  let Line { from: Point { x: x1, y: y1 }, to, label } = Line { from: p, to: Point { x: 1, y: 2 }, label: "l" }
  print("${x1} ${y1} ${to.x} ${label}")
  for Point { x, y } in [Point { x: 1, y: 2 }, Point { x: 5, y: 6 }].to_list() {
    print("${x + y}")
  }
  for (n, Point { x, y: _ }) in [(10, Point { x: 1, y: 2 })].to_list() {
    print("${n + x}")
  }
  let f = fn(Point { x, y }: Point) -> Int { x - y }
  print("${f(Point { x: 9, y: 2 })}")
  for q in [Some(Point { x: 0, y: 0 }), Some(Point { x: 0, y: 7 }), Some(Point { x: 2, y: 0 }), Some(p), None].to_list() {
    print(axis(q))
  }
  let Page { items, total } = Page { items: ["a", "b"].to_list(), total: 2 }
  print("${items} ${total}")
  let Page { items: nums, total: _ } = Page { items: [1].to_list(), total: 1 }
  print("${nums}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "3 4 25",
            "3 4 1 l",
            "3",
            "11",
            "11",
            "7",
            "origin",
            "on the y axis at 7",
            "on the x axis at 2",
            "elsewhere",
            "nowhere",
            r#"["a", "b"] 2"#,
            "[1]",
        ]
    );
}

/// A struct pattern names every field: one left out is an error that lists
/// them, and so are a field named twice, one the struct does not have, and
/// `..`.
#[test]
fn struct_patterns_name_every_field() {
    let with = |pat: &str| {
        compile_err(&format!(
            "struct Point {{ x: Int, y: Int, z: Int }}\nfn f(p: Point) -> Int {{\n  let {pat} = p\n  0\n}}\n"
        ))
    };
    for (pat, error) in [
        (
            "Point { x }",
            "3:7: this pattern for 'Point' does not name its fields 'y', 'z': a struct pattern names every field; write `y: _, z: _` for one left out on purpose",
        ),
        (
            "Point { x, y }",
            "does not name its field 'z': a struct pattern names every field; write `z: _`",
        ),
        (
            "Point { x, y, z, w }",
            "3:24: struct 'Point' has no field 'w'; its fields are x, y, z",
        ),
        (
            "Point { x, y: x, z, x: _ }",
            "3:27: field 'x' is named twice in this pattern",
        ),
        (
            "Point { x, y: a, z: a }",
            "'a' is bound twice in this pattern",
        ),
        (
            "Point { x, .. }",
            "3:18: a struct pattern names every field, so that a field added to the struct is an error here rather than ignored: there is no `..`; name every field, with `f: _` for one left out on purpose",
        ),
        ("Pointe { x, y, z }", "unknown struct 'Pointe'"),
        (
            "Point { x: Some(a), y, z }",
            "constructor 'Some' belongs to Option, but the value has type Int",
        ),
    ] {
        let e = with(pat);
        assert!(e.contains(error), "{pat}: {e}");
    }
    let e = compile_err(
        "struct A { x: Int }\nstruct B { x: Int }\nfn f(a: A) -> Int = match a { B { x } => x }\n",
    );
    assert!(
        e.contains("a pattern for the struct 'B', but the value has type A"),
        "{e}"
    );
    let e = compile_err("fn f(o: Option[Int]) -> Int = match o { Some { x } => x, None => 0 }\n");
    assert!(e.contains("'Some' is not a struct"), "{e}");
    // A `let` or `for` pattern must match every value.
    let e = compile_err(
        "struct P { a: Option[Int], b: Int }\nfn f(p: P) -> Int {\n  let P { a: Some(n), b } = p\n  n + b\n}\n",
    );
    assert!(
        e.contains("non-exhaustive match: not covered: P { a: None, b: _ }"),
        "{e}"
    );
    let e = compile_err(
        "struct P { a: Option[Int], b: Int }\nfn f(ps: List[P]) {\n  for P { a: Some(n), b } in ps { }\n}\n",
    );
    assert!(
        e.contains("a `for` pattern must match every element"),
        "{e}"
    );
}

/// Exhaustiveness looks inside struct patterns, and its witness is one.
#[test]
fn struct_patterns_in_exhaustive_matches() {
    let src = "struct S { a: Bool, b: Option[Int] }\nfn f(s: S) -> Int = match s {\n  S { a: true, b: _ } => 1\n  S { a: false, b: Some(n) } => n\n}\n";
    let e = compile_err(src);
    assert!(
        e.contains("non-exhaustive match: not covered: S { a: false, b: None }"),
        "{e}"
    );
    let src = "struct S { a: Bool, b: Bool }\nfn f(o: Option[S]) -> Int = match o {\n  Some(S { a: true, b }) => 1\n  None => 0\n}\n";
    let e = compile_err(src);
    assert!(
        e.contains("not covered: Some(S { a: false, b: true })"),
        "{e}"
    );
    let src = "struct S { a: Bool, b: Bool }\npub fn f(x: Int, y: Int) -> Int = match (S { a: x > 0, b: y > 0 }) {\n  S { a: true, b: true } => 1\n  S { a: true, b: false } => 2\n  S { a: false, b: _ } => 3\n}\n";
    assert_eq!(call(src, "f", &[1, -1]), Some(2));
    assert_eq!(call(src, "f", &[-1, 1]), Some(3));
}

/// A struct of another package: taken apart by its name with the package's,
/// unless it is opaque or has a private field.
#[test]
fn struct_patterns_across_packages() {
    let root = std::env::temp_dir().join(format!("ayu-struct-patterns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "db/db.ayu",
        "pub struct Row[T] { id: Int, value: T }\npub opaque struct Conn { fd: Int }\npub struct User { name: String, private hash: Int }\n\
         pub fn row(id: Int) -> Row[String] = Row { id: id, value: \"v${id}\" }\n\
         pub fn conn() -> Conn = Conn { fd: 3 }\n\
         pub fn user() -> User = User { name: \"x\", hash: 1 }\n",
    );
    write(
        "main.ayu",
        "import \"db\"\npub fn main() -> Int {\n  let db.Row { id, value } = db.row(4)\n  match db.row(5) {\n    db.Row { id: 5, value: v } => id + v.len() + value.len()\n    db.Row { id: _, value: _ } => 0\n  }\n}\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    assert_eq!(
        run(&ayu::generate(&program), "main", &[], false).unwrap().0,
        Some(8)
    );
    for (body, error) in [
        (
            "pub fn main() -> Int {\n  let db.Conn { fd } = db.conn()\n  fd\n}",
            "'db.Conn' cannot be taken apart outside its package \"db\": it is opaque, so its fields are hidden; use its methods",
        ),
        (
            "pub fn main() -> Int {\n  let db.User { name, hash: _ } = db.user()\n  name.len()\n}",
            "'db.User' cannot be taken apart outside its package \"db\": its field 'hash' is private",
        ),
    ] {
        write("main.ayu", &format!("import \"db\"\n{body}\n"));
        let Err(e) = load(&root.join("main.ayu"), ayu::Mode::Build) else {
            panic!("{body}: expected an error")
        };
        assert!(e.contains(error), "{body}: {e}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// An `Err(e)` inside a struct pattern binds the error with its provenance.
#[test]
fn struct_patterns_keep_an_errors_provenance() {
    let src = r#"struct Job { name: String, result: Result[Int, String] }

fn fail() -> Result[Int, String] = Err("boom")

fn run() -> Result[Int, String] {
  let n = fail()?
  Ok(n)
}

pub fn main() with Stdio {
  match (Job { name: "a", result: run() }) {
    Job { name, result: Ok(n) } => print("${name} ${n}"),
    Job { name, result: Err(e) } => log_error(t"${name} ${e}"),
  }
}
"#;
    let src = src.replace("with Stdio", "with Stdio, Log");
    let (out, _) = run_logs("struct-pattern", &src, &[], &[]);
    let line = timeless(out.trim());
    assert!(
        line.ends_with(r#""err.trace":["main.ayu:3 fail","main.ayu:6 run"],"err.notes":[]}"#),
        "{line}"
    );
}

#[test]
fn json_read_partial_only_grows() {
    // Every first part of a streamed answer, by character: each value read
    // is the last one or more of it, never less, and a part shows once its
    // fields are all there.
    let src = r##"
import "std/json"

enum Tone derives Show, Json {
  Calm
  Loud
}

@json(strict)
enum Widget derives Show, Json {
  Note(body: String, tone: Tone)
  Column(children: Array[Widget])
}

pub fn main() with Stdio {
  let full = "{\"type\": \"Column\", \"value\": {\"children\": [{\"type\": \"Note\", \"value\": {\"tone\": \"Calm\", \"body\": \"Hi, 世界\"}}, {\"type\": \"Note\", \"value\": {\"body\": \"Bye\", \"tone\": \"Loud\"}}]}}"
  let b = full.to_bytes()
  var last = ""
  var i = 0
  while i <= b.len() {
    match b.subbytes(0, i).decode_utf8() {
      Some(text) => {
        let so_far: Option[Widget] = json.read_partial(text)
        let shown = "${so_far}"
        if shown != last {
          print(shown)
          last = shown
        }
      }
      None => {}
    }
    i = i + 1
  }
}
"##;
    assert_eq!(
        lines(src),
        [
            "None",
            "Some(Column([]))",
            "Some(Column([Note(\"\", Calm)]))",
            "Some(Column([Note(\"H\", Calm)]))",
            "Some(Column([Note(\"Hi\", Calm)]))",
            "Some(Column([Note(\"Hi,\", Calm)]))",
            "Some(Column([Note(\"Hi, \", Calm)]))",
            "Some(Column([Note(\"Hi, 世\", Calm)]))",
            "Some(Column([Note(\"Hi, 世界\", Calm)]))",
            "Some(Column([Note(\"Hi, 世界\", Calm), Note(\"Bye\", Loud)]))",
        ]
    );
    // A string cut inside an escape, a number or a word not yet ended, a
    // key with no value: left out until they are whole.
    let src = r##"
import "std/json"

struct P derives Show, Json {
  name: String
  n: Option[Int]
}

pub fn main() with Stdio {
  for t in ["{\"name\": \"a\\", "{\"name\": \"a\\u00", "{\"name\": \"a\\u00e9", "{\"name\": \"x\", \"n\": 1", "{\"name\": \"x\", \"n\": 12,", "{\"name\": \"x\", \"n\": tr", "{\"name\": \"x\", \"n\"", "{\"na"] {
    let p: Option[P] = json.read_partial(t)
    print("${p}")
  }
}
"##;
    assert_eq!(
        lines(src),
        [
            "Some(P { name: \"a\", n: None })",
            "Some(P { name: \"a\", n: None })",
            "Some(P { name: \"aé\", n: None })",
            "Some(P { name: \"x\", n: None })",
            "Some(P { name: \"x\", n: Some(12) })",
            "Some(P { name: \"x\", n: None })",
            "Some(P { name: \"x\", n: None })",
            "None",
        ]
    );
    // Text that is not JSON (a model's answer may be anything) is no value,
    // not a failure.
    let src = r##"
import "std/json"

pub fn main() with Stdio {
  for t in [":", "]]]", "}{:,", "{\"a\": [}", ",,,", "nul", "\\u", "[\"\\uD83D"] {
    let v: Option[json.Value] = json.read_partial(t)
    print("${v}")
  }
}
"##;
    assert_eq!(lines(src), ["None"; 8]);
}

#[test]
fn json_parse_numbers_words_and_fields() {
    // What `json.parse` reads at the edges of its short ways: whole numbers
    // up to 18 digits and past them, a leading zero, `-0`; `true`, `false`
    // and `null` cut short; a field named twice among few fields and among
    // many (past 8, where a table takes over the check).
    let src = r##"
import "std/json"

fn show(t: String) -> String = match json.parse(t) {
  Ok(v) => json.write(v)
  Err(e) => "error: ${e.message}"
}

pub fn main() with Stdio {
  let many = "{\"a\":1,\"b\":2,\"c\":3,\"d\":4,\"e\":5,\"f\":6,\"g\":7,\"h\":8,\"i\":9,\"j\":10"
  for t in ["7", "-12", "-0", "0", "123456789012345678", "-999999999999999999", "9223372036854775807", "-9223372036854775808", "9223372036854775808", "1.5", "1e3", "01", "-", "[1,2]", "[true,false,null]", "tru", "nul", "falsy", "{\"a\":1,\"a\":2}", many + "}", many + ",\"a\":0}", many + ",\"j\":0}", many + ",\"i\":0,\"k\":1}"] {
    print(show(t))
  }
}
"##;
    assert_eq!(
        lines(src),
        [
            "7",
            "-12",
            "0",
            "0",
            "123456789012345678",
            "-999999999999999999",
            "9223372036854775807",
            "-9223372036854775808",
            "error: 1:1: the whole number is past what an Int holds, and a Float would round it: send it as text",
            "1.5",
            "1000.0",
            "error: 1:1: a number cannot start with 0",
            "error: 1:2: expected a digit",
            "[1,2]",
            "[true,false,null]",
            "error: 1:1: expected a value",
            "error: 1:1: expected a value",
            "error: 1:1: expected a value",
            "error: 1:8: the field \"a\" is in this object twice",
            "{\"a\":1,\"b\":2,\"c\":3,\"d\":4,\"e\":5,\"f\":6,\"g\":7,\"h\":8,\"i\":9,\"j\":10}",
            "error: 1:63: the field \"a\" is in this object twice",
            "error: 1:63: the field \"j\" is in this object twice",
            "error: 1:63: the field \"i\" is in this object twice",
        ]
    );
}

#[test]
fn json_fields_named_twice_among_names_that_hash_alike() {
    // Past 8 fields, std/json finds a name it has seen in a table by a hash
    // of the name's length and three of its bytes, which is not keyed. Here
    // every name has the same hash (`a?m?z`: one length, and the same
    // first, middle and last bytes), so each search walks past all the
    // others; past 32 of them it gives up and the names go into a `Map`.
    // Objects of 1 to 48 fields read whole, and with any of their names
    // written again at the end, or again with an escape (`\u0061` for
    // `a`), are refused.
    let src = r##"
import "std/json"

fn name(k: Int) -> String {
  let digits = "abcdefghijklmnopqrstuvwxyz0123456789"
  let x = digits.substring(k % 36, k % 36 + 1)
  let y = digits.substring(k / 36, k / 36 + 1)
  "a${x}m${y}z"
}

fn object(n: Int, again: String) -> String {
  var t = "{"
  var k = 0
  while k < n {
    t = t + (if k > 0 { "," } else { "" }) + "\"" + name(k) + "\":" + "${k}"
    k = k + 1
  }
  t + again + "}"
}

pub fn main() -> Int {
  var wrong = 0
  var n = 1
  while n <= 48 {
    if json.parse(object(n, "")).is_err() { wrong = wrong + 1 }
    if json.parse(object(n, ",\"amzzz\":0")).is_err() { wrong = wrong + 1 }
    var j = 0
    while j < n {
      let twice = ",\"" + name(j) + "\":0"
      let escaped = ",\"\\u0061" + name(j).substring(1, 5) + "\":0"
      for again in [twice, escaped] {
        match json.parse(object(n, again)) {
          Ok(_) => wrong = wrong + 1
          Err(e) => if !e.message.contains("\"" + name(j) + "\" is in this object twice") { wrong = wrong + 1 }
        }
      }
      j = j + 1
    }
    n = n + 1
  }
  wrong
}
"##;
    let typed = ayu::check(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(&typed, ayu::codegen::Options::default());
    let got = ayu::runtime::run(&wasm, "main", &[], false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0;
    assert_eq!(got, Some(0));
}

#[test]
fn json_parse_numbers_with_a_point() {
    // A number with a point and no exponent is read on from the point while
    // its digits fit an Int; the rest, and the mistakes, the long way.
    let src = r##"
import "std/json"

fn show(t: String) -> String = match json.parse(t) {
  Ok(v) => json.write(v)
  Err(e) => "error: ${e.message}"
}

pub fn main() with Stdio {
  for t in ["-65.613616999999977", "0.000123", "-0.0", "0.0", "1.", "1.e5", "01.5", "0.12345678901234567890123", "123456789012345678.5", "12345678901234567.25", "1.5e2", "-.5", "2.5x", "[0.5,-1.25]"] {
    print(show(t))
  }
}
"##;
    assert_eq!(
        lines(src),
        [
            "-65.61361699999998",
            "0.000123",
            "-0.0",
            "0.0",
            "error: 1:3: expected a digit after '.'",
            "error: 1:3: expected a digit after '.'",
            "error: 1:1: a number cannot start with 0",
            "0.12345678901234568",
            "1.2345678901234568e17",
            "1.2345678901234568e16",
            "150.0",
            "error: 1:2: expected a digit",
            "error: 1:4: unexpected text after the value",
            "[0.5,-1.25]",
        ]
    );
}

#[test]
fn json_numbers_read_eight_digits_at_a_time_as_one_at_a_time() {
    // After the point, std/json reads 8 digits at once while they all count.
    // Fractions of every length up to 20 after whole parts of 1 to 3
    // digits read as `to_float` reads them; and with a byte just outside
    // the digits (`/` is one below `0`, `:` one above `9`) or a letter at
    // every place after the point, the text is refused, as it must be.
    let src = r##"
import "std/json"

fn digits(seed: Int, n: Int) -> String {
  var t = ""
  var x = seed
  var k = 0
  while k < n {
    x = (x * 1103515245 + 12345) % 2147483648
    t = t + "${x / 65536 % 10}"
    k = k + 1
  }
  t
}

pub fn main() -> Int {
  var wrong = 0
  var whole = 1
  while whole <= 3 {
    var n = 1
    while n <= 20 {
      let t = digits(whole * 100 + n, whole) + "." + digits(n, n)
      let first = if t.starts_with("0") { "7" + t.substring(1, t.len()) } else { t }
      match json.parse(first) {
        Ok(json.Float(x)) => if Some(x) != first.to_float() { wrong = wrong + 1 }
        _ => wrong = wrong + 1
      }
      // A wrong byte at every place after the point.
      let point = first.find(".").unwrap_or(0)
      var at = point + 1
      while at < first.len() {
        for c in ["/", ":", "a"] {
          let bad = first.substring(0, at) + c + first.substring(at + 1, first.len())
          if json.parse(bad).is_ok() { wrong = wrong + 1 }
        }
        at = at + 1
      }
      n = n + 1
    }
    whole = whole + 1
  }
  wrong
}
"##;
    assert_eq!(call(src, "main", &[]), Some(0));
}

#[test]
fn json_read_straight_is_read_through_a_value() {
    // `json.read` reads a type that derives `Json` straight from the text,
    // and gives up to `parse` and `from_json` on anything else: what it
    // gives is what they give, value or error, whatever the text, but for
    // what the numbers, strings and names of a value it skips are, which
    // only `read_bytes` checks for now.
    let src = r##"
import "std/json"

struct Tag derives Eq, Show, Json {
  name: String
}

struct Item derives Eq, Show, Json {
  id: Int
  label: String
  score: Float
  on: Bool
  tags: Array[Tag]
  note: Option[String]
  nested: Option[Item]
}

@json(strict)
struct Point derives Eq, Show, Json {
  x: Int
  y: Int
}

struct Empty derives Eq, Show, Json {}

fn same[T: json.FromJson + Show](t: String, straight: Result[T, json.Error]) -> String {
  let through: Result[T, json.Error] = match json.parse(t) {
    Ok(v) => json.from(v)
    Err(e) => Err(e)
  }
  let a = "${straight}"
  let b = "${through}"
  if a == b { a } else { "DIFFERENT: ${a} / ${b}" }
}

pub fn main() with Stdio {
  let items = [
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [{\"name\": \"x\"}]}",
    " { \"tags\" : [ ] , \"on\" : false , \"score\" : 1.5 , \"label\" : \"\\u00e9\\n\" , \"id\" : -3 } ",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [], \"note\": null, \"other\": [1, {\"z\": null}]}",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [], \"note\": \"n\", \"nested\": {\"id\": 2, \"label\": \"b\", \"score\": 0, \"on\": true, \"tags\": []}}",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true}",
    "{\"id\": 1, \"id\": 2, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": []}",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [], \"o\": 1, \"o\": 2}",
    "{\"id\": 1.5, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": []}",
    "{\"id\": 1, \"label\": 7, \"score\": 2, \"on\": true, \"tags\": []}",
    "{\"id\": 1, \"label\": \"a\", \"score\": \"2\", \"on\": true, \"tags\": []}",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": null, \"tags\": []}",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [{\"name\": 1}]}",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [],}",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": []} x",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [], \"other\": [1,]}",
    "{\"id\": 1 \"label\": \"a\"}",
    // Names with escapes, cut short, or not ASCII: compared as their text.
    "{\"\\u0069d\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": []}",
    "{\"i\": 1, \"idd\": 2, \"id\": 3, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": []}",
    "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [], \"é\": 1, \"\\u00e9\": 2}",
    "{\"id\": 1, \"lab\\u0065l\": \"a\", \"label\": \"b\", \"score\": 2, \"on\": true, \"tags\": []}",
    "[1]",
    "",
  ]
  for t in items {
    let r: Result[Item, json.Error] = json.read(t)
    print(same(t, r))
  }
  for t in ["{\"\\u0078\": 1, \"y\": 2}", "{\"xx\": 1, \"y\": 2}", "{\"x\": 1, \"y\": 2}", "{\"y\": 2, \"x\": 1}", "{\"x\": 1, \"y\": 2, \"z\": 3}", "{\"x\": 1}"] {
    let r: Result[Point, json.Error] = json.read(t)
    print(same(t, r))
  }
  for t in ["{}", " { } ", "{\"a\": 1}", "{\"a\": 1, \"a\": 1}", "[]"] {
    let r: Result[Empty, json.Error] = json.read(t)
    print(same(t, r))
  }
  // Nested deeper than `parse` follows: refused the same way.
  var deep = "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [], \"nested\": "
  var close = "}"
  for _ in 0..210 {
    deep = deep + "{\"id\": 1, \"label\": \"a\", \"score\": 2, \"on\": true, \"tags\": [], \"nested\": "
    close = close + "}"
  }
  let d: Result[Item, json.Error] = json.read(deep + "null" + close + close)
  let r = same(deep + "null" + close + close, d)
  print(r.substring(0, 60))
  let ok: Result[Array[Option[Float]], json.Error] = json.read("[1, null, 2.5, -0]")
  print("${ok}")
  // Ints read straight at their first digits, and every other way they are
  // written: leading zeros, 17, 18 and 19 digits, past an Int, a fraction, an
  // exponent, a sign alone.
  for t in ["0", "-0", "7", "-12", "012", "-012", "12345678901234567", "-12345678901234567", "123456789012345678", "9223372036854775807", "-9223372036854775808", "9223372036854775808", "1.0", "1e2", "1E2", "-", "--1", "5x", " 5 ", "[1]"] {
    let r: Result[Int, json.Error] = json.read(t)
    print(same(t, r))
  }
}
"##;
    let out = lines(src);
    assert!(
        out.iter().all(|l| !l.starts_with("DIFFERENT")),
        "{}",
        out.join("\n")
    );
    assert_eq!(out.len(), 55, "{}", out.join("\n"));
    assert_eq!(
        out[35..44],
        [
            "Ok(0)",
            "Ok(0)",
            "Ok(7)",
            "Ok(-12)",
            "Err(1:1: a number cannot start with 0)",
            "Err(1:2: a number cannot start with 0)",
            "Ok(12345678901234567)",
            "Ok(-12345678901234567)",
            "Ok(123456789012345678)",
        ]
    );
    assert!(
        out[0].starts_with(
            "Ok(Item { id: 1, label: \"a\", score: 2.0, on: true, tags: [Tag { name: \"x\" }]"
        ),
        "{}",
        out[0]
    );
    assert!(out[2].starts_with("Ok("), "{}", out[2]);
    assert!(out[3].contains("nested: Some(Item { id: 2"), "{}", out[3]);
    assert_eq!(out[4], "Err(tags: the field is missing)");
    assert!(out[5].contains("twice"), "{}", out[5]);
    assert!(out[6].contains("twice"), "{}", out[6]);
    assert!(out[16].starts_with("Ok(Item { id: 1,"), "{}", out[16]);
    assert!(out[17].starts_with("Ok(Item { id: 3,"), "{}", out[17]);
    assert!(
        out[18].contains("\"é\" is in this object twice"),
        "{}",
        out[18]
    );
    assert!(
        out[19].contains("\"label\" is in this object twice"),
        "{}",
        out[19]
    );
    assert_eq!(
        out[11],
        "Err(tags[0].name: expected a String, found an Int)"
    );
    assert_eq!(out[24], "Ok(Point { x: 1, y: 2 })");
    assert_eq!(out[22], "Ok(Point { x: 1, y: 2 })");
    assert_eq!(out[23], "Err(xx: not a field of Point)");
    assert_eq!(out[25], "Ok(Point { x: 1, y: 2 })");
    assert_eq!(out[26], "Err(z: not a field of Point)");
    assert_eq!(out[28], "Ok(Empty)");
    assert_eq!(out[30], "Ok(Empty)");
    assert!(
        out[33].contains("nested deeper than 200 levels"),
        "{}",
        out[33]
    );
    assert_eq!(out[34], "Ok([Some(1.0), None, Some(2.5), Some(0.0)])");
}

#[test]
fn json_written_straight_is_written_through_a_value() {
    // `json.write` and `json.pretty` write a type that derives `Json`
    // straight into bytes (`write_json`), without a `Value` in between:
    // what they write is what writing its `Value` writes.
    let src = r##"
import "std/json"

struct Tag derives Json {
  name: String
  weight: Float
}

struct Box[T] derives Json {
  held: T
  @json(name: "all of them")
  many: Array[T]
}

@json(omit_none)
struct Item derives Json {
  id: Int
  label: String
  on: Bool
  tags: Array[Tag]
  note: Option[String]
  nested: Option[Item]
  counts: Map[String, Int]
  raw: json.Value
  boxed: Box[Option[Int]]
  maybe: Option[Option[Int]]
}

struct Kept derives Json {
  note: Option[String]
  @json(omit_none)
  gone: Option[Int]
}

struct Empty derives Json {}

fn same[T: json.ToJson + PIIFree](x: T) -> String {
  let a = json.write(x)
  let b = json.write(json.value(x))
  let c = json.pretty(x)
  let d = json.pretty(json.value(x))
  if a != b { "DIFFERENT: ${a} / ${b}" } else if c != d { "DIFFERENT: ${c} / ${d}" } else { a }
}

pub fn main() with Stdio {
  let plain = Item {
    id: -3, label: "a\"b\\c\n\t\u{1}é", on: true, tags: [], note: None, nested: None,
    counts: Map.new(), raw: json.Null, boxed: Box { held: None, many: [] }, maybe: None,
  }
  let full = Item {
    id: 1, label: "", on: false,
    tags: [Tag { name: "x", weight: 0.1 }, Tag { name: "y", weight: 0.0 / 0.0 }],
    note: Some("n"), nested: Some(plain),
    counts: Map.new().insert("b", 2).insert("a", 1),
    raw: json.Array([json.Object([]), json.Int(7)]),
    boxed: Box { held: Some(4), many: [None, Some(5)] }, maybe: Some(None),
  }
  print(same(plain))
  print(same(full))
  print(same([full, plain]))
  print(same(Kept { note: None, gone: None }))
  print(same(Kept { note: Some("k"), gone: Some(1) }))
  print(same(Empty {}))
  print(same([Empty {}, Empty {}]))
  print(same(Some(Box { held: Empty {}, many: [Empty {}] })))
  let none: Option[Empty] = None
  print(same(none))
}
"##;
    let out = lines(src);
    assert!(
        out.iter().all(|l| !l.starts_with("DIFFERENT")),
        "{}",
        out.join("\n")
    );
    assert_eq!(out.len(), 9, "{}", out.join("\n"));
    assert_eq!(
        out[0],
        r#"{"id":-3,"label":"a\"b\\c\n\t\u0001é","on":true,"tags":[],"counts":{},"raw":null,"boxed":{"held":null,"all of them":[]}}"#
    );
    assert!(out[1].contains(r#""weight":null"#), "{}", out[1]);
    // `Some(None)` is null, so it is left out as `None` is.
    assert!(!out[1].contains("maybe"), "{}", out[1]);
    assert_eq!(out[3], r#"{"note":null}"#);
    assert_eq!(out[5], "{}");
    assert_eq!(out[8], "null");
}

// std/json writes an Int's digits and a short text into its bytes itself,
// and copies a long text that needs no escape whole: each way gives what
// the text says, the ends of Int and every escape included.
#[test]
fn json_writes_numbers_and_text_each_way() {
    let src = r##"
import "std/json"

struct T derives Json {
  a: Int
  s: String
}

pub fn main() with Stdio {
  let long = "a text longer than thirty-two bytes, with no escape in it"
  print(json.write([
    T { a: 0, s: "" },
    T { a: -9223372036854775807 - 1, s: "q\"\\\n\r\t\u{1}\u{1f}é" },
    T { a: 9223372036854775807, s: long },
    T { a: -10, s: "${long} \"and\" one" },
    T { a: 1000000, s: "x" },
  ]))
  print(json.write(json.Int(-7)))
}
"##;
    assert_eq!(
        lines(src),
        vec![
            r#"[{"a":0,"s":""},{"a":-9223372036854775808,"s":"q\"\\\n\r\t\u0001\u001fé"},{"a":9223372036854775807,"s":"a text longer than thirty-two bytes, with no escape in it"},{"a":-10,"s":"a text longer than thirty-two bytes, with no escape in it \"and\" one"},{"a":1000000,"s":"x"}]"#,
            "-7",
        ]
    );
}

/// `Type.name(...)` where the type has no such function says so, of a
/// struct, an enum or a newtype alike; a constructor without fields
/// named as its enum is a value.
#[test]
fn a_type_without_the_function_says_so() {
    for (src, want) in [
        (
            "struct P { x: Int }\nfn f() -> Int = P.nothing()",
            "type P has no function 'nothing'",
        ),
        (
            "enum C { R, G }\nfn f() -> Int = C.nothing()",
            "type C has no function 'nothing'",
        ),
        (
            "newtype U = Int\nfn f() -> Int = U.nothing()",
            "type U has no function 'nothing'",
        ),
    ] {
        let err = compile_err(src);
        assert!(err.ends_with(want), "{err}");
    }
    let unit =
        "enum Unit derives Show { Unit }\npub fn main() with Stdio { print(Unit.to_string()) }";
    assert!(compile(unit).is_ok());
}

/// A `to_string` that takes more than `self` is not what text uses: text
/// says so, and `assert_eq` shows no values by it. Both had called it
/// with `self` alone, and the compiler crashed.
#[test]
fn a_to_string_with_arguments_is_not_shown() {
    let p = "struct P { x: Int }
impl P {
  pub fn to_string(self, n: Int) -> String = \"p${n}\"
}
";
    let err = compile_err(&format!("{p}fn f(p: P) -> String = \"${{p}}\""));
    assert!(
        err.ends_with("cannot turn a P into text: its to_string takes 1 argument(s) besides self; text uses `fn to_string(self) -> String`"),
        "{err}"
    );
    let tested = format!(
        "{p}impl Eq for P {{\n  fn eq(self, other: P) -> Bool = true\n}}\ntest \"t\" {{\n  assert_eq(P {{ x: 1 }}, P {{ x: 2 }})\n}}"
    );
    assert!(compile(&tested).is_ok());
}

/// A method called on a function says a function is called, not where
/// methods are defined: no `impl` is written for a function type.
#[test]
fn a_method_of_a_function_says_it_is_called() {
    let err = compile_err("fn f(h: fn(Int) -> Int) -> Int = h.len()");
    assert!(
        err.ends_with("type fn(Int) -> Int has no method 'len'; a function has no methods: it is called, as `f(...)`"),
        "{err}"
    );
}
