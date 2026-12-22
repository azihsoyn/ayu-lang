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

/// A page that listens to a timer, and with `url`, reads its address.
fn page(url: bool) -> String {
    let opened = if url {
        "fn(_, u) { u.path().len() }"
    } else {
        "fn(n, _) { n }"
    };
    format!(
        r#"
import "std/browser"
import "std/html"

fn view(n: Int) -> html.Html[Int] = <p>${{n}} ${{browser.every(1000, fn(n) {{ n + 1 }})}}</p>

pub fn main() -> browser.App[Int] with Dom = browser.page_app(0, view, {opened})
"#
    )
}

/// The case that asked for it: a page that never listens to its address
/// carried all of std/url's parser, through the arm of `hears` for an
/// address.
#[test]
fn a_page_that_does_not_hear_its_address_has_no_url_parser() {
    let dir = std::env::temp_dir().join(format!("ayu-dead-arms-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // As a page is built, with its functions' names.
    let built = |name: &str, url: bool| {
        let app = dir.join(format!("{name}.ayu"));
        std::fs::write(&app, page(url)).unwrap();
        let out = dir.join(name);
        let (app, to) = (app.to_str().unwrap(), out.to_str().unwrap());
        let (ok, _, err) = ayu_cli(&["build", app, "--target", "web", "--debug", "-o", to]);
        assert!(ok, "{err}");
        std::fs::read(out.join(format!("{name}.wasm"))).unwrap()
    };
    assert!(!has_function(&built("still", false), "std/url.parse"));
    assert!(has_function(&built("reads", true), "std/url.parse"));
    let _ = std::fs::remove_dir_all(&dir);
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
