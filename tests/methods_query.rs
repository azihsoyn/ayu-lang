//! `TProgram::methods_of`: the methods a value of a type has, for `ayu lsp`'s
//! completion after `x.` and the prelude's reference.

use ayu::types::{TyKind, Types};

fn program() -> ayu::typeck::TProgram {
    ayu::check(
        "struct P { x: Int }\nimpl P {\n  fn twice(self) -> Int = self.x * 2\n  fn scaled(self, by: Int, *, plus: Int) -> P = P { x: self.x * by + plus }\n  fn origin() -> P = P { x: 0 }\n}\nimpl Show for P { fn to_string(self) -> String = \"P\" }\npub fn main() {}\n",
    )
    .unwrap()
}

#[test]
fn a_built_in_type_has_the_methods_the_error_lists() {
    let p = program();
    let string = p.methods_of(Types::STRING);
    let names: Vec<&str> = string.iter().map(|m| m.name.as_str()).collect();
    for want in ["len", "split", "to_string"] {
        assert!(names.contains(&want), "{want} in {names:?}");
    }
    // The prelude's, with `self` first and their types.
    let with_sig: Vec<&str> = string
        .iter()
        .filter_map(|m| m.signature.as_deref())
        .collect();
    assert!(
        with_sig
            .iter()
            .any(|s| s.starts_with("fn ") && s.contains("(self")),
        "{with_sig:?}"
    );
    assert!(
        with_sig.iter().all(|s| !s.contains("string_")),
        "{with_sig:?}"
    );
    assert!(
        p.methods_of(Types::INT)
            .iter()
            .any(|m| m.name == "to_string")
    );
    // Every built-in type is there, and the same set the error lists.
    let Err(err) = ayu::check("pub fn main() { let s = \"a\"\n let _ = s.no_such() }") else {
        panic!("checks")
    };
    let err = err.to_string();
    for m in &string {
        assert!(err.contains(&m.call), "{} not in {err}", m.call);
    }
}

#[test]
fn a_struct_has_its_impls_methods() {
    let p = program();
    let adt = p.adts.iter().position(|a| a.name == "P").unwrap();
    let ty = p.types.clone().intern(TyKind::Adt(adt, Vec::new()));
    let ms = p.methods_of(ty);
    let shown: Vec<(&str, &str, Option<&str>)> = ms
        .iter()
        .map(|m| (m.name.as_str(), m.call.as_str(), m.signature.as_deref()))
        .collect();
    assert!(
        shown.contains(&("twice", "twice()", Some("fn twice(self) -> Int"))),
        "{shown:?}"
    );
    assert!(
        shown.contains(&(
            "scaled",
            "scaled(by, plus: ...)",
            Some("fn scaled(self, by: Int, *, plus: Int) -> P")
        )),
        "{shown:?}"
    );
    assert!(shown.iter().any(|m| m.0 == "to_string"), "{shown:?}");
    // `P.origin()` is not called on a value.
    assert!(!shown.iter().any(|m| m.0 == "origin"), "{shown:?}");
}

/// The functions the compiler builds in that a program calls are builtins
/// by name, and a program calls each as it is listed.
#[test]
fn the_builtin_functions_are_builtins() {
    let names = ayu::typeck::builtin_names();
    let listed = ayu::typeck::builtin_functions();
    assert!(listed.iter().any(|f| f.name == "print"));
    for f in &listed {
        assert!(
            names.contains(&f.name.as_str()),
            "{} is not a builtin",
            f.name
        );
        assert!(f.call.starts_with(&format!("{}(", f.name)), "{}", f.call);
    }
}
