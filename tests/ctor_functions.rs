// A constructor with fields used as a value is the function that makes one
// (SPEC §5): `xs.map(Typed)`, `html.on_input(Typed)`.
mod common;
use common::*;

#[test]
fn a_constructor_is_a_function_of_its_fields() {
    let src = r#"
enum Shape {
  Circle(Int)
  Rect(w: Int, h: Int)
  Empty
}

fn area(s: Shape) -> Int = match s {
  Circle(r) => 3 * r * r
  Rect(w, h) => w * h
  Empty => 0
}

fn apply(f: fn(Int, Int) -> Shape, a: Int, b: Int) -> Shape = f(a, b)

pub fn f() -> Int {
  // One field, through a generic function that expects `fn(Int) -> T`.
  let circles = [1, 2].map(Circle)
  // Named fields are still taken by position.
  let rect = apply(Rect, 4, 5)
  // A constructor without fields is still a value.
  let none = Empty
  circles.fold(0, fn(acc: Int, s: Shape) -> Int { acc + area(s) }) + area(rect) + area(none)
}
"#;
    assert_eq!(call(src, "f", &[]), Some(3 + 12 + 20));
}

#[test]
fn a_generic_constructor_takes_its_types_from_where_it_is_used() {
    let src = r#"
pub fn f() -> Int {
  let nested = Some(3).map(Some)
  let wrap: fn(Int) -> Result[Int, String] = Ok
  let made = [1, 2, 3].map(Some).len()
  match (nested, wrap(4)) {
    (Some(Some(n)), Ok(m)) => n + m + made
    _ => 0
  }
}
"#;
    assert_eq!(call(src, "f", &[]), Some(3 + 4 + 3));
    // With nothing to say which `T`, the compiler asks; it does not guess.
    let err = compile_err("pub fn f() -> Int {\n  let g = Some\n  0\n}\n");
    assert!(err.contains("add a type annotation"), "{err}");
}

#[test]
fn a_constructor_value_is_called_in_a_capability_context() {
    // A function type with capabilities takes a constructor, which uses none.
    let src = r#"
enum M {
  T(String)
}

fn run(f: fn(String) -> M with Stdio) -> M with Stdio = f("a")

pub fn f() -> Int with Stdio = match run(T) {
  T(s) => s.len()
}
"#;
    assert_eq!(call(src, "f", &[]), Some(1));
}

#[test]
fn an_opaque_constructor_is_not_a_value_outside_its_package() {
    let dir = std::env::temp_dir().join(format!("ayu-ctor-opaque-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("wait")).unwrap();
    std::fs::write(
        dir.join("wait/wait.ayu"),
        "pub opaque enum Wait { After(Int) }\n",
    )
    .unwrap();
    let main = dir.join("main.ayu");
    std::fs::write(
        &main,
        "import \"wait\"\npub fn f() -> fn(Int) -> wait.Wait = wait.After\n",
    )
    .unwrap();
    let (ok, _, err) = ayu_cli(&["check", main.to_str().unwrap()]);
    assert!(!ok && err.contains("opaque"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_event_takes_a_constructor_as_its_function() {
    // `html.on_input(Typed)`: what was typed becomes the message.
    let src = r#"
import "std/html"

enum Msg derives Eq, Show {
  Typed(String)
}

fn view(s: String) -> html.Html[Msg] = html.input([html.value(s), html.on_input(Typed)])

test "the input sends what was typed" {
  match view("") {
    html.Element(_, attrs, _) => {
      var sent: Option[Msg] = None
      for a in attrs {
        match a {
          html.OnInput(make) => {
            sent = Some(make("milk"))
          }
          _ => {}
        }
      }
      assert_eq(sent, Some(Typed("milk")))
    }
    html.Text(_) => assert(false)
  }
}
"#;
    let results = tests(src);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].failure, None);
}

#[test]
fn a_constructor_of_another_package_is_a_value_too() {
    let src = r#"
import "std/json"

pub fn f() -> Int = json.write(json.Array(["a", "b"].map(json.String))).len()
"#;
    // `["a","b"]`
    assert_eq!(call(src, "f", &[]), Some(9));
}

#[test]
fn a_constructor_without_its_fields_is_explained() {
    // Where a value is expected, the error says to give the fields.
    let err = compile_err(
        "enum Msg {\n  Typed(String)\n}\npub fn f() -> Int {\n  let m: Msg = Typed\n  0\n}\n",
    );
    assert!(
        err.contains("found fn(String) -> Msg; this is a function that makes a Msg: give it its 1 argument(s)"),
        "{err}"
    );
    // Where another function type is expected, the error is about the field.
    let err = compile_err(
        "enum Msg {\n  Typed(String)\n}\npub fn f() -> Int {\n  let g: fn(Int) -> Msg = Typed\n  0\n}\n",
    );
    assert!(err.contains("expected String, found Int"), "{err}");
    assert!(!err.contains('$'), "{err}");
}
