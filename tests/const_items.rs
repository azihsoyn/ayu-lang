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
