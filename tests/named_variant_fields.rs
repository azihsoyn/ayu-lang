//! Named fields of a variant (SPEC §5): labelled where a value is built
//! and where it is taken apart, in the order declared. A field the
//! declaration names is always given by name, or by a variable of its name.
mod common;

use ayu::runtime::Value;
use common::printed;

fn check_err(src: &str) -> String {
    match ayu::check(src) {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.to_string(),
    }
}

const DECL: &str = "enum Job { Work(how: String, n: Int), Pause(Int), Rest }\n";

#[test]
fn labels_build_and_take_apart_a_variant() {
    let src = format!(
        "{DECL}{}",
        r#"
pub fn main() with Stdio {
  let jobs = [Work(how: "fast", n: 2), Work(how: "slow", n: 3), Pause(1), Rest]
  for j in jobs {
    match j {
      Work(how: h, n: k) => print(h + k.to_string()),
      Pause(s) => print(s),
      Rest => print("rest"),
    }
  }
  let only = match Work(how: "x", n: 0) { Work(how: h, n: _) => h, _ => "" }
  print(only)
}
"#
    );
    let s = |t: &str| Value::Str(t.into());
    assert_eq!(
        printed(&src),
        vec![s("fast2"), s("slow3"), Value::Int(1), s("rest"), s("x")]
    );
}

#[test]
fn a_label_names_the_field_in_its_place() {
    for (body, want) in [
        (
            "Work(n: 1, how: \"x\")",
            "the fields are given in the order declared",
        ),
        (
            "Work(hw: \"x\", n: 1)",
            "`hw:` is not the name of field 1 of 'Work', which is `how`",
        ),
        ("Pause(secs: 1)", "field 1 of 'Pause' has no name"),
        ("Some(value: 1)", "field 1 of 'Some' has no name"),
        (
            "Work(how: \"x\", 1)",
            "field 2 is `n:`, as in 'Work(how: ..., n: ...)'",
        ),
        (
            "Work(\"x\", 1)",
            "'Work' names its fields, so they are given by name: field 1 is `how:`",
        ),
    ] {
        let src = format!("{DECL}pub fn main() {{\n  let j = {body}\n}}\n");
        let e = check_err(&src);
        assert!(e.contains(want), "{body}: {e}");
    }
}

#[test]
fn a_pattern_labels_its_fields_as_a_value_does() {
    for (pat, want) in [
        (
            "Work(n: k, how: h)",
            "the fields are given in the order declared",
        ),
        ("Work(how: h, k)", "field 2 is `n:`"),
        ("Work(h, k)", "field 1 is `how:`"),
        ("Pause(secs: s)", "field 1 of 'Pause' has no name"),
    ] {
        let src = format!("{DECL}fn f(j: Job) -> Int = match j {{\n  {pat} => 0,\n  _ => 1,\n}}\n");
        let e = check_err(&src);
        assert!(e.contains(want), "{pat}: {e}");
    }
}

#[test]
fn a_variable_of_the_fields_name_names_it() {
    let src = format!(
        "{DECL}{}",
        r#"
pub fn main() with Stdio {
  let how = "fast"
  let n = 2
  let j = Work(how, n)
  match j {
    Work(how, n: k) => print(how + k.to_string()),
    _ => print("other"),
  }
  match Work(how: "slow", n) {
    Work(how: _, n) => print(n),
    _ => print("other"),
  }
}
"#
    );
    assert_eq!(
        printed(&src),
        vec![Value::Str("fast2".into()), Value::Int(2)]
    );
}

#[test]
fn derived_impls_label_the_fields_they_name() {
    let src = r#"
enum Shape derives Eq, Ord, Hash, Show { Circle(r: Int), Rect(w: Int, h: Int) }
pub fn main() with Stdio {
  print((Circle(r: 1) == Circle(r: 1)).to_string())
  print(Rect(w: 1, h: 2).compare(Rect(w: 1, h: 3)))
  print(Rect(w: 1, h: 2).shown())
}
"#;
    assert_eq!(
        printed(src),
        vec![
            Value::Str("true".into()),
            Value::Int(-1),
            Value::Str("Rect(1, 2)".into())
        ]
    );
}
