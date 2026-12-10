//! `TProgram::show_ty`: a type of the checked program, as the source writes it.

/// The types of `f`'s parameters and of what it returns.
fn types_of(src: &str, f: &str) -> (Vec<String>, String) {
    let program = ayu::check(src).unwrap_or_else(|e| panic!("{}", e.message));
    let func = program
        .funcs
        .iter()
        .find(|g| g.name == f)
        .unwrap_or_else(|| panic!("no function {f}"));
    (
        func.params.iter().map(|t| program.show_ty(*t)).collect(),
        program.show_ty(func.ret),
    )
}

#[test]
fn a_type_is_shown_as_it_is_written() {
    let src = r#"
struct Point { x: Int, y: Int }

fn f(a: Array[Int], b: Option[(String, Bool)], c: Map[String, Point], d: fn(Int) -> Float with Stdio) -> Result[Point, String] =
  Err("no")

fn g(h: fn()) {
  h()
}

pub fn main() {}
"#;
    let (params, ret) = types_of(src, "f");
    assert_eq!(
        params,
        [
            "Array[Int]",
            "Option[(String, Bool)]",
            "Map[String, Point]",
            "fn(Int) -> Float with Stdio"
        ]
    );
    assert_eq!(ret, "Result[Point, String]");
    let (params, ret) = types_of(src, "g");
    assert_eq!(params, ["fn()"]);
    assert_eq!(ret, "()");
}
