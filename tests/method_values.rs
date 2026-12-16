//! A type's function or method as a value, `Type.name` (SPEC §5): the
//! closure that calls it, with the value it is called on first. What goes
//! wrong with the same thing elsewhere is tested by name.
mod common;
use common::*;

fn lines(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

const POINT: &str = r#"
struct Point {
  x: Int
  y: Int
}

impl Point {
  fn new(x: Int, y: Int) -> Point = Point { x: x, y: y }
  fn sum(self) -> Int = self.x + self.y
  fn moved(self, by: Int) -> Point = Point { x: self.x + by, y: self.y }
  fn scaled(self, *, by: Int) -> Point = Point { x: self.x * by, y: self.y * by }
}
"#;

#[test]
fn a_function_and_a_method_of_a_type_are_values() {
    let src = format!(
        "{POINT}
fn apply(f: fn(Int, Int) -> Point, x: Int) -> Point = f(x, x * 10)

pub fn main() with Stdio {{
  let make = Point.new
  let sum = Point.sum
  let moved = Point.moved
  print(sum(make(1, 2)))
  print(sum(moved(make(1, 2), 5)))
  print(apply(Point.new, 3).sum())
  print([make(1, 1), make(2, 2)].map(Point.sum).fold(0, fn(a: Int, b: Int) -> Int {{ a + b }}))
}}
"
    );
    assert_eq!(lines(&src), ["3", "8", "33", "6"]);
}

/// A labelled parameter is labelled in the call the value makes, and the
/// value itself is called by position, as any function value is.
#[test]
fn a_labelled_parameter_is_passed_by_position() {
    let src = format!(
        "{POINT}
pub fn main() with Stdio {{
  let scaled = Point.scaled
  print(scaled(Point.new(1, 2), 3).sum())
}}
"
    );
    assert_eq!(lines(&src), ["9"]);
}

#[test]
fn a_builtin_types_methods_are_values() {
    let src = r#"
pub fn main() with Stdio {
  print([" a ", "b "].map(String.trim).join(","))
  print([1, -2].map(Int.abs).map(Int.to_string).join("+"))
  let split: fn(String, String) -> Array[String] = String.split
  print(split("a,b,c", ",").len())
  let len: fn(Array[Int]) -> Int = Array.len
  print(len([1, 2, 3]))
}
"#;
    assert_eq!(lines(src), ["a,b", "1+2", "3", "3"]);
}

/// A trait's default function, with `Self` the type named: the case that
/// asked for this, a table of pages' `parse` (std/url).
#[test]
fn a_traits_function_is_a_value_of_the_type_named() {
    let src = r#"
import "std/url"

enum Page derives Eq, Show, Route {
  @route("/")
  Home
  @route("/todos/:id")
  Todo(id: Int)
}

fn open(parse: fn(url.Url) -> Option[Page], s: String) -> String = match url.parse(s) {
  Ok(u) => "${parse(u)}"
  Err(_) => "no address"
}

pub fn main() with Stdio {
  print(open(Page.parse, "http://x/todos/4"))
  print(open(Page.parse, "http://x/nowhere"))
}
"#;
    assert_eq!(lines(src), ["Some(Todo(4))", "None"]);
}

/// In a generic function, `T.name` is the function of `T`'s bound.
#[test]
fn a_type_parameters_method_is_a_value() {
    let src = r#"
fn shown[T: Show](xs: Array[T]) -> String = xs.map(T.to_string).join(" ")

pub fn main() with Stdio {
  print(shown([1, 2]))
}
"#;
    assert_eq!(lines(src), ["1 2"]);
}

/// TypeScript's `arr.map(obj.method)` loses `this`. Here the receiver is
/// the first argument, so there is nothing to lose, and each element is
/// the receiver of its own call.
#[test]
fn the_receiver_is_not_lost_when_a_method_is_passed() {
    let src = format!(
        "{POINT}
pub fn main() with Stdio {{
  let points = [Point.new(1, 2), Point.new(3, 4)]
  print(points.map(Point.sum).map(Int.to_string).join(\" \"))
}}
"
    );
    assert_eq!(lines(&src), ["3 7"]);
}

/// Swift's `String.trimmed` is curried: a function of the string that gives
/// a function of the rest. Here it is one function of all its arguments.
#[test]
fn a_method_value_is_not_curried() {
    let src = format!(
        "{POINT}
pub fn main() {{
  let f: fn(Point) -> fn(Int) -> Point = Point.moved
}}
"
    );
    assert!(
        compile_err(&src).contains("type mismatch"),
        "{}",
        compile_err(&src)
    );
}

/// `p.sum` without the call would read as the call: it is not a value.
#[test]
fn a_method_with_its_receiver_bound_is_not_a_value() {
    let src = format!(
        "{POINT}
pub fn main() {{
  let p = Point.new(1, 2)
  let f = p.sum
}}
"
    );
    assert!(
        compile_err(&src).contains("has no field 'sum'"),
        "{}",
        compile_err(&src)
    );
}

#[test]
fn what_cannot_be_known_asks_for_a_type() {
    let err = compile_err(&format!(
        "{POINT}
pub fn main() {{
  let f = Point.nothing
}}
"
    ));
    assert!(
        err.contains("type Point has no method or function 'nothing'"),
        "{err}"
    );
    let err = compile_err("pub fn main() {\n  let f = Array.len\n}\n");
    assert!(
        err.contains("the type arguments of Array are not known")
            && err.contains("let f: fn(Array[Int]) -> R = Array.len"),
        "{err}"
    );
}

/// A constructor without fields named as its type is that constant, as it
/// was: `Mode.x` reads a field of the value `Mode`, not a function of the
/// type.
#[test]
fn a_constant_named_as_its_type_is_still_the_constant() {
    let src = "enum Mode {\n  Mode\n  Other\n}\n\nimpl Mode {\n  fn name(self) -> String = \"m\"\n}\n\npub fn main() {\n  let f = Mode.name\n}\n";
    assert!(
        compile_err(src).contains("is an enum; use `match` to read its fields"),
        "{}",
        compile_err(src)
    );
}

/// A newtype's constructor is named as its type, and takes a value: its
/// methods are values all the same.
#[test]
fn a_newtypes_methods_are_values() {
    let src = r#"
newtype Meters = Int

impl Meters {
  fn doubled(self) -> Int = self.0 * 2
}

pub fn main() with Stdio {
  print([Meters(1), Meters(4)].map(Meters.doubled).map(Int.to_string).join(" "))
}
"#;
    assert_eq!(lines(src), ["2 8"]);
}

/// The value is the closure written out, so it is expanded in place where
/// that one is: no call of it is left in `map`'s copy.
#[test]
fn a_method_value_costs_what_its_closure_costs() {
    let src = format!(
        "{POINT}
pub fn written(n: Int) -> Int {{
  var xs: Array[Int] = []
  for i in 0..n {{
    xs = xs.push(i - 3)
  }}
  xs.map(fn(x: Int) -> Int {{ x.abs() }}).fold(0, fn(a: Int, b: Int) -> Int {{ a + b }})
}}

pub fn named(n: Int) -> Int {{
  var xs: Array[Int] = []
  for i in 0..n {{
    xs = xs.push(i - 3)
  }}
  xs.map(Int.abs).fold(0, fn(a: Int, b: Int) -> Int {{ a + b }})
}}
"
    );
    for n in [0, 1, 10] {
        assert_eq!(call(&src, "named", &[n]), call(&src, "written", &[n]));
    }
}
