//! The arm of a `match` on a standard package's variant that nothing the
//! program can run builds is left out, with what only it called
//! (`crate::dead_arms`); every variant something builds keeps its arm.
mod common;
use common::*;

/// Whether the module has a function named `name`.
fn has_function(wasm: &[u8], name: &str) -> bool {
    use wasmparser::{KnownCustom, Name, Parser, Payload};
    for payload in Parser::new(0).parse_all(wasm) {
        if let Ok(Payload::CustomSection(c)) = payload
            && let KnownCustom::Name(reader) = c.as_known()
        {
            for sub in reader {
                if let Ok(Name::Function(map)) = sub {
                    for naming in map {
                        if naming.unwrap().name == name {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

/// A page that listens to a timer, and with `.url`, to its address.
fn page(url: bool) -> String {
    let listens = if url {
        ".url(fn(u: url.Url) -> Msg { Opened(u.path()) })"
    } else {
        ""
    };
    format!(
        r#"
import "std/browser"
import "std/html"
import "std/url"

enum Msg {{
  Tick
  Opened(String)
}}

fn update(n: Int, msg: Msg) -> (Int, Array[browser.Cmd[Msg]]) = match msg {{
  Tick => (n + 1, [])
  Opened(_) => (0, [])
}}

fn view(n: Int) -> html.Html[Msg] = html.p([], [html.text("${{n}}")])

pub fn main() -> browser.App[Int, Msg] with Dom =
  browser.program((0, []), update, view).subs(fn(n: Int) -> Array[browser.Sub[Msg]] {{ [browser.every(1000, Tick)] }}){listens}
"#
    )
}

/// The case that asked for it: a page that never listens to its address
/// carried all of std/url's parser, through the arm of `hears` for an
/// address.
#[test]
fn a_page_that_does_not_hear_its_address_has_no_url_parser() {
    assert!(!has_function(&wasm_no_trace(&page(false)), "std/url.parse"));
    assert!(has_function(&wasm_no_trace(&page(true)), "std/url.parse"));
}

/// Every variant std/json's `parse` builds reaches its arm, in the
/// program's own `match` and in std/json's: they are built where the text
/// is read, when the program runs, not where the program names them.
#[test]
fn a_variant_built_only_by_a_standard_package_keeps_its_arm() {
    let src = r#"
import "std/json"

fn kind(v: json.Value) -> String = match v {
  json.Null => "null"
  json.Bool(_) => "bool"
  json.Int(_) => "int"
  json.Float(_) => "float"
  json.String(_) => "string"
  json.Array(_) => "array"
  json.Object(_) => "object"
}

pub fn main() with Stdio {
  for text in ["null", "true", "1", "1.5", "\"a\"", "[1]", "{\"a\": 1}"] {
    match json.parse(text) {
      Ok(v) => print(kind(v))
      Err(e) => print(e.message)
    }
  }
}
"#;
    let got: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        got,
        ["null", "bool", "int", "float", "string", "array", "object"]
    );
}

/// A variant built only in an arm of another (here, only once a value of
/// the first is matched) is followed through it, and one built only in a
/// closure, through the closure.
#[test]
fn a_variant_built_in_a_reached_arm_or_closure_keeps_its_arm() {
    let src = r#"
import "std/json"

fn wrap(v: json.Value) -> json.Value = match v {
  json.Int(n) => json.Array([json.String("${n}")])
  other => other
}

fn kind(v: json.Value) -> String = match v {
  json.Array(xs) => "array of ${xs.len()}"
  json.String(s) => "string ${s}"
  json.Int(_) => "int"
  _ => "other"
}

pub fn main() with Stdio {
  let make = fn(n: Int) -> json.Value { json.Int(n) }
  print(kind(wrap(make(3))))
  match wrap(make(4)) {
    json.Array(xs) => print(kind(xs.at(0)))
    _ => print("no")
  }
}
"#;
    let got: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(got, ["array of 1", "string 4"]);
}
