//! `const name: Type = value` (SPEC §6, "Constants").

mod common;

fn run(src: &str) -> String {
    common::printed(src)
        .iter()
        .map(|v| format!("{v}\n"))
        .collect()
}

fn error(src: &str) -> String {
    match ayu::check(src) {
        Ok(_) => panic!("compiles:\n{src}"),
        Err(e) => e.message,
    }
}

#[test]
fn constants_read_without_parentheses_and_build_on_each_other() {
    let out = run(r#"
const max_rows: Int = 1000
const page: Int = max_rows / 4
const sizes: Array[Int] = [page, page * 2, max_rows]
const name: String = "rows"
const on: Bool = !false && page > 3
const origin: Option[Int] = Some(-1)

pub fn main() with Stdio {
  print(page)
  print("${sizes} ${name} ${on} ${origin}")
}
"#);
    assert_eq!(out, "250\n[250, 500, 1000] rows true Some(-1)\n");
}

#[test]
fn a_constant_is_a_constant_expression() {
    let e = error("fn f() -> Int = 1\nconst x: Int = f()\npub fn main() {}");
    assert!(e.contains("worked out by the compiler"), "{e}");
    let e = error("const x: Int = if true { 1 } else { 2 }\npub fn main() {}");
    assert!(e.contains("worked out by the compiler"), "{e}");
    let e = error("fn f() -> Int = 1\nconst x: Int = f\npub fn main() {}");
    assert!(e.contains("worked out by the compiler"), "{e}");
}

#[test]
fn a_constant_says_its_type_and_is_not_called() {
    let e = error("const x = 1\npub fn main() {}");
    assert!(e.contains("a constant says its type"), "{e}");
    let e = error("const x: Int = 1\npub fn main() -> Int = x()");
    assert!(e.contains("'x' is a constant: write `x`"), "{e}");
    let e = error("const x: Int = \"one\"\npub fn main() {}");
    assert!(e.contains("String"), "{e}");
}

#[test]
fn a_constant_worked_out_from_itself_is_an_error() {
    let e = error("const a: Int = b + 1\nconst b: Int = a\npub fn main() {}");
    assert!(e.contains("is worked out from itself"), "{e}");
}

#[test]
fn const_is_reserved_and_names_are_snake_case() {
    let e = error("pub fn main() {\n  let const = 1\n}");
    assert!(e.contains("reserved"), "{e}");
    let e = error("const MaxRows: Int = 1\npub fn main() {}");
    assert!(e.contains("snake_case"), "{e}");
}

#[test]
fn another_package_reads_a_public_constant_as_package_dot_name() {
    let root = std::env::temp_dir().join(format!("ayu-const-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "limits/limits.ayu",
        "pub const max_rows: Int = 1000\nconst hidden: Int = 1\npub const half: Int = max_rows / 2 + hidden\n",
    );
    write(
        "main.ayu",
        "import \"limits\"\npub fn main() with Stdio {\n  print(limits.max_rows + limits.half)\n}\n",
    );
    let program = ayu::check_path(&root.join("main.ayu"), ayu::Mode::Build, &mut Vec::new())
        .unwrap_or_else(|e| panic!("{}", e.message));
    let (_, host) = ayu::runtime::run(&ayu::generate(&program), "main", &[], false).unwrap();
    let out: Vec<String> = host.output.iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["1501"]);
    write(
        "main.ayu",
        "import \"limits\"\npub fn main() -> Int = limits.hidden\n",
    );
    let e = ayu::check_path(&root.join("main.ayu"), ayu::Mode::Build, &mut Vec::new())
        .err()
        .expect("a private constant is hidden");
    assert!(e.message.contains("hidden"), "{}", e.message);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn constants_made_of_literals_are_static_and_still_values() {
    let out = run(r#"
struct Point derives Show {
  x: Int
  y: Int
}

enum Shape derives Show {
  Dot(Point)
  Line(Point, Point)
}

const big: Int = 2 * 8
const names: Array[String] = ["a", "b", "c"]
const grid: Array[Array[Int]] = [[1, 2], [3, -4 * 2]]
const origin: Point = Point { x: 0, y: -1 }
const shapes: Array[Shape] = [Dot(origin), Line(origin, Point { x: 10 / 3, y: 10 % 3 })]
const flags: Array[Bool] = [true, !true]

pub fn main() with Stdio {
  // A changed copy leaves the constant as it was.
  let more = names.push("d")
  let set = names.set(0, "z")
  print("${names} ${more} ${set}")
  let corner = grid.at(1).at(1)
  print("${grid} ${corner} ${origin.y}")
  print("${shapes}")
  print("${flags} ${big}")
  var total = 0
  for _ in 0..1000 {
    total = total + grid.at(0).at(1) + names.len()
  }
  print(total)
}
"#);
    assert_eq!(
        out,
        "[\"a\", \"b\", \"c\"] [\"a\", \"b\", \"c\", \"d\"] [\"z\", \"b\", \"c\"]\n\
         [[1, 2], [3, -8]] -8 -1\n\
         [Dot(Point { x: 0, y: -1 }), Line(Point { x: 0, y: -1 }, Point { x: 3, y: 1 })]\n\
         [true, false] 16\n\
         5000\n"
    );
}

#[test]
fn a_constant_that_overflows_fails_when_it_is_read() {
    let out = ayu::compile(
        "const huge: Array[Int] = [9223372036854775807 + 1]\npub fn main() -> Int = huge.len()",
    )
    .expect("compiles");
    let err = ayu::runtime::run(&out, "main", &[], false)
        .err()
        .expect("fails");
    assert!(err.to_string().contains("overflow"), "{err}");
}

/// The function of a constant made of literals reads its static object:
/// it calls nothing (no allocation), where a function that builds an array
/// does.
#[test]
fn a_static_constant_allocates_nothing() {
    use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload};
    let w = common::wasm_no_trace(
        "const table: Array[String] = [\"x\", \"y\"]\n\
         fn two() -> Int = 2\n\
         fn built() -> Array[Int] = [two()]\n\
         pub fn main() -> Int = table.len() + built().len()",
    );
    let mut names = std::collections::HashMap::new();
    let mut calls = Vec::new();
    let mut imported = 0;
    for payload in Parser::new(0).parse_all(&w) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                imported = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            Payload::CodeSectionEntry(body) => {
                let n = body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .filter(|op| matches!(op, Ok(Operator::Call { .. })))
                    .count();
                calls.push(n);
            }
            Payload::CustomSection(c) if c.name() == "name" => {
                let r = NameSectionReader::new(wasmparser::BinaryReader::new(
                    c.data(),
                    c.data_offset(),
                ));
                for n in r {
                    if let Name::Function(map) = n.unwrap() {
                        for naming in map {
                            let naming = naming.unwrap();
                            names.insert(naming.name.to_string(), naming.index);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let calls_of = |f: &str| calls[(names[f] - imported) as usize];
    assert_eq!(calls_of("table"), 0);
    assert!(calls_of("built") > 0);
}
