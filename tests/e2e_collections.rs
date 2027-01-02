// Strings, lists, arrays, maps, bytes, options, results and errors, floats and characters.
mod common;
use common::*;

#[test]
fn strings() {
    use ayu::runtime::Value::{Int, Str};
    let s = |t: &str| Str(t.to_string());
    assert_eq!(
        printed(STRINGS),
        vec![
            s("plain"),
            s("hello, ayu!"),
            s("(3, -42)"),
            s("max 9223372036854775807 min -9223372036854775808 zero 0"),
            s("true {\"a\": 1} $5 ${x} 2"),
            Int(6),
            s("42false"),
            Int(1),
            Int(0),
            s(""),
            s("nested inner (0, 0)"),
        ]
    );
    let w = wasm(STRINGS);
    assert!(imports(&w).contains(&("ayu:stdio".into(), "print_str".into())));
    // Without strings, no string helpers and no data segment.
    let plain = wasm("pub fn main() with Stdio { print(1) }");
    assert!(plain.len() < w.len() / 2);
}

#[test]
fn string_errors() {
    assert!(compile_err(r#"fn f() -> Int = "a" + 1"#).contains("expected String, found Int"));
    // Strings compare by `Ord`; both sides must be strings.
    assert!(compile_err(r#"fn f() -> Bool = "a" < 1"#).contains("expected String, found Int"));
    assert!(
        compile_err(r#"fn f() -> Int = "a".size()"#)
            .contains("type String has no method 'size'; it has len(), find(s)")
    );
    assert!(compile_err(r#"fn f() -> String = "a \q""#).contains("unknown escape"));
    assert!(
        compile_err("fn f() -> String = \"a ${1\"").contains("1:26: unterminated string literal")
    );
    assert!(
        compile_err("fn f() -> String = \"a ${1 2}\"")
            .contains("1:27: expected '}' to end the interpolated expression")
    );
    assert!(
        compile_err(
            r#"enum E { A }
fn f() -> String = "${A}""#
        )
        .contains("cannot turn a E into text: it does not implement trait 'Show'")
    );
}

// ------------------------------------------- Option and string patterns

#[test]
fn string_patterns_and_option() {
    let src = std::fs::read_to_string("tests/data/route.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["home", "about us", "not found: /x", "1", "5", "0"]);
    // Matching a string pattern neither leaks nor frees the matched string.
    let wasm = wasm(&src);
    let expected = |n: i64| -> i64 {
        (0..n)
            .map(|i| {
                let route = if i % 3 == 0 {
                    4
                } else {
                    "not found: /p0".len() as i64
                };
                route + 2
            })
            .sum()
    };
    let (small, pages_small) = run_and_measure(&wasm, "loop_routes", 100);
    let (large, pages_large) = run_and_measure(&wasm, "loop_routes", 10_000);
    assert_eq!((small, large), (expected(100), expected(10_000)));
    assert_eq!(pages_small, pages_large);
}

#[test]
fn option_is_built_in() {
    assert!(compile_err("enum Option[T] { None, Some(T) }").contains(
        "type 'Option' is built in (`enum Option[T] { None, Some(T) }`); remove this definition"
    ));
    assert!(
        compile_err("enum Maybe { None, Just(Int) }")
            .contains("constructor 'None' is defined twice (it belongs to the built-in Option)")
    );
    assert!(
        compile_err(r#"fn f(s: String) -> Int = match s { "a" => 1 }"#)
            .contains("non-exhaustive match")
    );
    assert!(
        compile_err(r#"fn f(x: Int) -> Int = match x { "a" => 1, _ => 0 }"#)
            .contains("expected a pattern of type Int, found a string")
    );
}

// ------------------------------------------------------- string methods

#[test]
fn string_methods() {
    let src = std::fs::read_to_string("tests/data/strings_ops.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "Some(3)",
            "Some(14)",
            "None",
            "Some(0)",
            "None",
            "true",
            "true",
            "true",
            "false",
            "true",
            "false",
            "[el]",
            "[hello]",
            "[]",
            "[padded]",
            "[]",
            "Some(42)",
            "Some(-17)",
            "Some(8)",
            "Some(9223372036854775807)",
            "Some(-9223372036854775808)",
            "None",
            "None",
            "None",
            "None",
            "None",
            "None",
        ]
    );
    // Every helper drops its arguments: memory stays the same.
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 100);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert_eq!((small, large), (4950, 199_990_000));
    assert_eq!(pages_small, pages_large);
    let err = compile_err(r#"fn f() -> Int = "a".find(1)"#);
    assert!(err.contains("expected String, found Int"), "{err}");
    let err = compile_err(r#"fn f() -> Int = "a".size()"#);
    assert!(err.contains("it has len(), find(s)"), "{err}");
}

// ----------------------------------------------------------- Result and ?

#[test]
fn result_and_question_mark() {
    let src = std::fs::read_to_string("tests/data/result.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "ok 6",
            "error: empty",
            "error: not a number: x",
            "error: negative: -6",
            "port 8080",
            "no port",
            "no port",
        ]
    );
    // Early returns drop what the function holds: memory stays the same.
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 300);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 30_000);
    assert_eq!((small, large), (200, 20_000));
    assert_eq!(pages_small, pages_large);
}

// ----------------------------------------------------------- provenance

#[test]
fn errors_carry_their_provenance() {
    // Only a log line shows it: `err.trace` and `err.notes`.
    let src = std::fs::read_to_string("tests/data/provenance.ayu").unwrap();
    let (out, _) = run_logs("provenance-data", &src, &[], &[]);
    let lines: Vec<String> = out.lines().map(timeless).collect();
    // What a line has after its message's attributes.
    let tail = |line: &str| -> String {
        match line.find(",\"err.trace\":") {
            Some(i) => line[i + 1..line.len() - 1].to_string(),
            None => String::new(),
        }
    };
    let at = |places: &[(u32, &str)]| -> String {
        let places: Vec<String> = places
            .iter()
            .map(|(line, f)| format!("\"main.ayu:{line} {f}\""))
            .collect();
        format!("\"err.trace\":[{}]", places.join(","))
    };
    let adding = r#"{"msg":"adding ***","template":"adding {arg0}","attrs":{"arg0":"***"}}"#;
    let operand = r#"{"msg":"second operand y","template":"second operand {b}","attrs":{"b":"y"}}"#;
    let tails: Vec<String> = lines.iter().map(|l| tail(l)).collect();
    let made = at(&[(6, "digit")]);
    assert_eq!(
        tails,
        [
            // An `Ok` has none.
            String::new(),
            // Made in `digit`, then each `?` that passed it on, and the
            // notes, oldest first: holes are attributes, a PII is `***`.
            format!(
                "{},\"err.notes\":[{adding}]",
                at(&[(6, "digit"), (10, "sum"), (16, "total")])
            ),
            format!(
                "{},\"err.notes\":[{operand},{adding}]",
                at(&[(6, "digit"), (11, "sum"), (16, "total")])
            ),
            // The variable an `Err(e)` pattern bound.
            format!(
                "{},\"err.notes\":[{adding}]",
                at(&[(6, "digit"), (10, "sum"), (16, "total")])
            ),
            // `Err(e)` again keeps it, also after `let e2 = e` or from a
            // `match` whose other arms leave.
            format!("{made},\"err.notes\":[]"),
            format!("{made},\"err.notes\":[]"),
            format!("{made},\"err.notes\":[]"),
            // `e` passed as an argument, or put in another value, loses it.
            format!("{},\"err.notes\":[]", at(&[(45, "forget")])),
            format!("{},\"err.notes\":[]", at(&[(57, "wrapped")])),
            // `map_err` changes the error, not where it went.
            format!("{made},\"err.notes\":[]"),
            // The note of an `Ok` is never made.
            String::new(),
            // A task's error comes through `join`, which adds itself.
            format!(
                "{},\"err.notes\":[]",
                at(&[(6, "digit"), (67, "worker"), (73, "joined (join)")])
            ),
            String::new(),
        ]
    );
    // The value is the error alone: `==`, `ok()` and `err()`.
    assert!(
        lines[12].contains(r#""msg":"value -1 None not a number: y true""#),
        "{}",
        lines[12]
    );
    // Errors with notes, made and dropped, leave memory as it was. (The
    // program spawns, so its memory is shared: run it as `ayu run` does.)
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        (result, host.memory_pages)
    };
    let (small, pages_small) = pages(200);
    let (large, pages_large) = pages(20_000);
    assert_eq!((small, large), (Some(100), Some(10_000)));
    assert_eq!(pages_small, pages_large, "memory grew with the errors made");
}

#[test]
fn an_unread_alias_copies_no_provenance() {
    // `let e2 = e` sets a companion only where something reads it.
    let src = "fn g() -> Result[Int, String] = Err(\"no\")
fn f() -> Int = match g() {
  Ok(n) => n
  Err(e) => {
    let e2 = e
    e2.len()
  }
}
pub fn main() -> Int = f()";
    assert_eq!(call(src, "main", &[]), Some(2));
    let typed = ayu::check(src).unwrap();
    let f = typed.funcs.iter().find(|f| f.name == "f").unwrap();
    use ayu::typeck::{TExpr, TExprKind, TPat};
    fn walk(e: &TExpr) {
        if let TExprKind::Match { arms, .. } = &e.kind {
            for a in arms {
                if let TPat::Ctor { fields, .. } = &a.pat {
                    assert!(
                        fields.len() < 2 || matches!(fields[1].0, TPat::Wild),
                        "the provenance is taken out: {fields:?}"
                    );
                }
            }
        }
        ayu::typeck::for_each_child_ref(e, &mut walk);
    }
    walk(&f.body);
}

#[test]
fn an_ignored_result_is_an_error() {
    let g = "fn g() -> Result[Int, String] = Ok(1)\n";
    let msg = "this Result[Int, String] is ignored, so an error would pass unnoticed; handle it (`?`, `match`), or discard it with `let _ = ...`";
    assert_eq!(
        compile_err(&format!("{g}fn f() -> Int {{\n  g()\n  1\n}}")),
        format!("3:3: {msg}")
    );
    // Also a method's, and one in a closure's body.
    assert_eq!(
        compile_err(&format!(
            "{g}fn f() -> Int {{\n  let h = fn() -> Int {{\n    g().map(fn(x: Int) -> Int {{ x }})\n    2\n  }}\n  h()\n}}"
        )),
        format!("4:8: {msg}")
    );
    // Discarded on purpose, handled, or a value: all fine.
    for body in [
        "let _ = g()\n  1",
        "g()?\n  Ok(1)",
        "match g() { Ok(_) => {}, Err(_) => {} }\n  1",
        "g()",
    ] {
        let ret = if body.contains('?') || body == "g()" {
            "Result[Int, String]"
        } else {
            "Int"
        };
        compile(&format!("{g}fn f() -> {ret} {{\n  {body}\n}}"))
            .unwrap_or_else(|e| panic!("{body}: {e}"));
    }
}

#[test]
fn question_mark_errors() {
    let g = "fn g() -> Result[Int, String] = Ok(1)\n";
    let cases = [
        (
            "fn f(x: Int) -> Int = x?".to_string(),
            "`?` needs a Result or an Option, found Int",
        ),
        (
            format!("{g}fn f() -> Int {{ g()? }}"),
            "`?` may return an Err, so the function must return a Result[_, String]; it returns Int",
        ),
        (
            format!("{g}fn f() -> Result[Int, Int] {{ Ok(g()?) }}"),
            "`?` passes on an error of type String, but the function returns Result[Int, Int]",
        ),
        (
            "fn g() -> Option[Int] = None\nfn f() -> Result[Int, String] { Ok(g()?) }".to_string(),
            "`?` may return None, so the function must return an Option; it returns Result[Int, String]",
        ),
        (
            // Inside a closure, `?` returns from the closure.
            format!(
                "{g}fn f() -> Result[Int, String] {{ let h = fn() -> Int {{ g()? }}\n Ok(h()) }}"
            ),
            "the function must return a Result[_, String]; it returns Int",
        ),
        (
            "enum Result { A }".to_string(),
            "type 'Result' is built in (`enum Result[T, E] { Ok(T), Err(E) }`)",
        ),
        (
            "enum E { Ok }".to_string(),
            "constructor 'Ok' is defined twice (it belongs to the built-in Result)",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(&src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// ------------------------------------------------------ prelude and List

#[test]
fn list_methods_and_split() {
    let src = std::fs::read_to_string("tests/data/lists.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "4",
            "[4, 3, 2, 1]",
            "[10, 20, 30, 40]",
            "[2, 4]",
            "10",
            "3",
            "-1",
            "-1",
            "4",
            "[a|b||c]",
            "[no separator]",
            "[]",
            "[abc]",
            "Host,Accept,User-Agent",
        ]
    );
    let wasm = wasm(&src);
    // A million elements: the prelude loops, so the stack does not overflow.
    assert_eq!(
        run(&wasm, "long", &[1_000_000], false).unwrap().0,
        Some(500_000)
    );
    let (small, pages_small) = run_and_measure(&wasm, "churn", 10);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 10_000);
    assert_eq!(small, 80);
    assert_eq!(
        large,
        (0..10_000i64)
            .map(|i| 3 + i.to_string().len() as i64 + 4)
            .sum::<i64>()
    );
    assert_eq!(pages_small, pages_large);
}

#[test]
fn strings_compare_by_bytes() {
    // `compare` is a runtime helper; `slow` is the same rule written with
    // the bytes of the strings, and must agree on every pair.
    let src = r#"
fn slow(a: String, b: String) -> Int {
  let x = a.to_bytes()
  let y = b.to_bytes()
  var i = 0
  var out = 0
  while out == 0 && i < x.len() && i < y.len() {
    out = x.at(i) - y.at(i)
    i = i + 1
  }
  if out != 0 { out } else { x.len() - y.len() }
}

fn samples() -> List[String] =
  ["", "a", "b", "ab", "abc", "abd", "abcd", "B", "é", "e", "鮎", "魚", "鮎の塩焼き", "a b", "a,b", "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz", "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzy"].to_list()

fn same(a: String, b: String) -> Bool = a == b && !(a != b)

pub fn agree() -> Int {
  var count = 0
  for a in samples() {
    for b in samples() {
      let also = same(a, b) == (a == b)
      if also && a.compare(b) == slow(a, b) && (a < b) == (slow(a, b) < 0) && (a == b) == (slow(a, b) == 0) {
        count = count + 1
      }
    }
  }
  count
}

pub fn main() with Stdio {
  print("b".compare("a"))
  print("abc".compare("abd"))
  print("abc".compare("ab"))
  print("".compare("a"))
  print("same".compare("same"))
  print("é".compare("e"))
  print(samples().fold("", fn(m: String, s: String) -> String { if s > m { s } else { m } }))
  var m: Map[String, Int] = Map.new()
  for s in samples() {
    m = m.insert(s, s.len())
  }
  print(m.keys().join("|"))
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "1",
            "-1",
            "1",
            "-1",
            "0",
            "94",
            "鮎の塩焼き",
            "|B|a|a b|a,b|ab|abc|abcd|abd|b|e|zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzy|zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz|é|魚|鮎|鮎の塩焼き",
        ]
    );
    assert_eq!(call(src, "agree", &[]), Some(17 * 17));
    // The comparison reads its strings where they are: `compare` borrows
    // both, so a lookup in a map adds no reference to a key.
    let typed = ayu::check(src).unwrap();
    let compare = typed
        .funcs
        .iter()
        .find(|f| f.name == "String.compare")
        .unwrap();
    assert_eq!(compare.borrowed, [true, true]);
    // So do a read of a byte (the prelude's `byte_at`) and `==`: hashing a key and finding it in a
    // map borrow the key, and so does every lookup (`get`, `get_or`,
    // `contains`), which does nothing else with it.
    let borrows = |name: &str, param: usize| {
        let f = typed.funcs.iter().find(|f| f.name == name);
        let f = f.unwrap_or_else(|| panic!("no function {name}"));
        assert_eq!(f.borrowed.get(param), Some(&true), "{name}");
    };
    borrows("String.hash", 0);
    borrows("same", 0);
    borrows("same", 1);
    // Strings that are compared and then dropped, and ones that are kept:
    // memory does not grow with the number of rounds.
    let churn = r#"
pub fn churn(rounds: Int) -> Int {
  var m: Map[String, Int] = Map.new()
  var total = 0
  var i = 0
  while i < rounds {
    let key = "k${i % 40}"
    m = m.insert(key, m.get_or(key, 0) + 1)
    if "k${i % 7}" < key { total = total + 1 }
    total = total + key.compare("k${i % 3}") + "a${i}".compare("a${i}")
    i = i + 1
  }
  total + m.len()
}
"#;
    let wasm = wasm(churn);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 100);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 20_000);
    assert!(small > 0 && large > small);
    assert_eq!(pages_small, pages_large);
}

#[test]
fn list_method_errors() {
    let err = compile_err("pub fn f() -> Int = Cons(1, Nil).size()");
    assert!(
        err.contains("type List[Int] has no method 'size'; it has len(), is_empty(), reverse()"),
        "{err}"
    );
    let err = compile_err("pub fn f() -> String = Cons(1, Nil).join(\",\")");
    assert!(
        err.contains("expected List[String], found List[Int]"),
        "{err}"
    );
    let err = compile_err("pub fn f() -> Int = Cons(1, Nil).map(fn(x: Int) -> Int { x }).get()");
    assert!(err.contains("'get' takes 1 argument"), "{err}");
    // Typed holes do not list prelude functions as callable.
    let report = ayu::holes::report(&ayu::check("fn f() -> Int { ?todo }").unwrap(), "t.ayu");
    assert!(!report.contains("list_"), "{report}");
}

#[test]
fn list_contains() {
    let src = "struct P derives Eq {
  x: Int
}
pub fn main() with Stdio {
  let xs = [3, 1, 4]
  print(\"${xs.contains(4)} ${xs.contains(5)} ${Nil.contains(\"a\")}\")
  let ps = [P { x: 1 }, P { x: 2 }]
  print(\"${ps.contains(P { x: 2 })} ${[(\"a\", 1)].contains((\"a\", 2))}\")
}";
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["true false false", "true false"]);
    let err = compile_err(
        "struct P {\n  x: Int\n}\npub fn f() -> Bool = [P { x: 1 }].to_list().contains(P { x: 1 })",
    );
    assert!(err.contains("Eq"), "{err}");
}

// ------------------------------------------------------------------- |>

#[test]
fn pipe_operator() {
    let src = std::fs::read_to_string("tests/data/pipe.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "6",
            "26",
            "6",
            "15",
            "4",
            "15",
            "4",
            "12",
            "Host,Accept",
            "a,b"
        ]
    );
    let err = compile_err("fn f() -> Int = 3 |> 4");
    assert!(err.contains("cannot call a value of type Int"), "{err}");
    let err = compile_err("fn g(a: Int, b: Int) -> Int = a\nfn f() -> Int = 3 |> g");
    assert!(
        err.contains("'g' takes 2 argument(s), but 1 were given"),
        "{err}"
    );
    // A line that starts with `|>` or `.name` continues the one before; other
    // lines still end the statement.
    assert_eq!(
        call(
            "fn inc(x: Int) -> Int = x + 1\npub fn f() -> Int {\n  let a = 1\n    |> inc\n  let b = 10\n  a + b\n}",
            "f",
            &[]
        ),
        Some(12)
    );
    // So does one that starts with `&&` or `||`, which cannot start an
    // expression; one that starts with `-` is a statement of its own (`-x`),
    // unlike in Go or JavaScript, where a line break may or may not end one.
    assert_eq!(
        call(
            "pub fn f() -> Int {\n  let a = 3\n  let ok = a > 1\n    && a < 5\n    || a == 9\n  let n = if ok { 1 } else { 0 }\n  let b = n\n  -b\n}",
            "f",
            &[]
        ),
        Some(-1)
    );
}

// -------------------------------------------------------------------- Float

#[test]
fn floats() {
    let src = std::fs::read_to_string("tests/data/float.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "0.3",
            "5.0",
            "2.33333333333333",
            "area = 12.5663706143592",
            "-1.5e-7",
            "0",
            "2.5",
            "3.0 2.0 3.0",
            "true",
            "2.5",
            "false"
        ]
    );
    assert!(failures(&src).is_empty());
    assert_eq!(
        failures("test \"t\" { assert_eq(1.5 + 0.25, 2.5) }"),
        [(
            "t".to_string(),
            "assertion failed at 1:12 in test \"t\": left = 1.75, right = 2.5".to_string()
        )]
    );
}

#[test]
fn float_text() {
    // 15 significant digits, correctly rounded, trailing zeros dropped.
    let cases = [
        ("0.1 + 0.2", "0.3"),
        ("2.0", "2.0"),
        ("100.0", "100.0"),
        ("0.00001", "0.00001"),
        ("0.000001", "1.0e-6"),
        ("1e15", "1.0e15"),
        ("123456789012345.0", "123456789012345.0"),
        ("1.7976931348623157e308", "1.79769313486232e308"),
        ("5e-324", "4.94065645841247e-324"),
        ("855127.4266649145", "855127.426664914"),
        ("1000000000000005.0", "1.0e15"),
        ("1.0 / 0.0", "inf"),
        ("-1.0 / 0.0", "-inf"),
        ("0.0 / 0.0", "NaN"),
        ("-0.0", "-0.0"),
        ("-2.5", "-2.5"),
    ];
    let body: String = cases
        .iter()
        .map(|(e, _)| format!("  print(({e}).to_string())\n"))
        .collect();
    let src = format!("pub fn main() with Stdio {{\n{body}}}");
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    let want: Vec<&str> = cases.iter().map(|(_, t)| *t).collect();
    assert_eq!(out, want);
}

#[test]
fn float_errors() {
    let cases = [
        ("fn f() -> Float = 1 + 1.5", "expected Float, found Int"),
        ("fn f() -> Float = 5.5 % 2.0", "`%` works on Int only"),
        ("fn f(x: Float) -> Int = x", "expected Int, found Float"),
        (
            "fn f() -> Float = 1.5.foo()",
            "type Float has no method 'foo'; it has to_int(), floor()",
        ),
        ("fn f() -> Float = 1e999", "float literal out of range"),
    ];
    for (src, want) in cases {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// --------------------------------------------------------------------- Char

#[test]
fn chars() {
    let src = std::fs::read_to_string("tests/data/chars.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "a",
            "鮎",
            "🐟",
            "x-é",
            "65",
            "a",
            "none",
            "the letter a, a digit, a newline, something else",
            "4",
            "97 233 39822 128031",
            "Aé鮎🐟",
            "true",
            "10"
        ]
    );
    assert!(failures(&src).is_empty());
    assert_eq!(
        failures("test \"t\" { assert_eq('a', 'b') }"),
        [(
            "t".to_string(),
            "assertion failed at 1:12 in test \"t\": left = 'a', right = 'b'".to_string()
        )]
    );
    // Decoded lists and the text built per iteration are freed.
    let wasm = wasm(&src);
    let (small, pages_small) = run_and_measure(&wasm, "churn", 100);
    let (large, pages_large) = run_and_measure(&wasm, "churn", 10_000);
    assert_eq!((small, large), (100 * 5, 10_000 * 5));
    assert_eq!(
        pages_small, pages_large,
        "memory grew with the iteration count"
    );
}

#[test]
fn char_errors() {
    let cases = [
        ("fn f() -> Char = 'a' + 'b'", "a Char has no arithmetic"),
        (
            "fn f() -> Char = 'ab'",
            "a character literal holds one character",
        ),
        (
            "fn f() -> Char = '\\q'",
            "unknown escape in character literal",
        ),
        (
            "fn f() -> Char = '\\u{D800}'",
            "naming a Unicode scalar value",
        ),
        (
            "fn f(c: Char) -> Int = match c { 'a' => 1 }",
            "non-exhaustive match",
        ),
        ("fn f() -> Int = 'a'", "expected Int, found Char"),
        // Internal to the prelude.
        (
            "fn f() -> Int = \"x\".byte_at(0)",
            "has no method 'byte_at'",
        ),
        (
            "fn f() -> Char = 5.to_char_unchecked()",
            "has no method 'to_char_unchecked'",
        ),
        (
            "fn f() -> Char = 'a'.foo()",
            "type Char has no method 'foo'; it has to_int(), is_digit()",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

#[test]
fn list_literals_build_lists() {
    let src = r#"
pub fn main() with Stdio {
  let xs = [1, 2, 3].to_list()
  let none: List[Int] = [].to_list()
  let nested = [
    [1].to_list(),
    [].to_list(),
    [2, 3].to_list(),
  ].to_list()
  print(xs.fold(0, fn(a: Int, x: Int) -> Int { a + x }))
  print(none.len())
  print(nested.len())
  print(xs.append(4).len())
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["6", "0", "3", "4"]);
}

/// `Duration`, `Instant` and `Time` (SPEC §4): made by saying the unit, shown
/// and read as Go shows and reads them, and opaque, so `Duration(5)` is no
/// second way to make one.
#[test]
fn durations_instants_and_times() {
    let src = r#"
pub fn main() with Stdio, Clock {
  let d = Duration.ms(1500)
  print("${d} ${Duration.h(1) + Duration.min(2) + Duration.ms(3500)} ${Duration.us(3)} ${Duration.ns(0)} ${-Duration.ms(200)}")
  print("${d.as_ms()} ${d.as_s()} ${d.as_s_float()} ${d < Duration.s(2)} ${d.times(4)} ${d.div(3)}")
  print("${Duration.ms(1750).round(Duration.s(1))} ${Duration.ms(1750).truncate(Duration.s(1))} ${Duration.ms(-1500).round(Duration.s(1))}")
  print("${Duration.parse("1h30m")} ${Duration.parse("-1.5h")} ${Duration.parse(".5us")} ${Duration.parse("1.000000001s")}")
  print("${Duration.parse("2x")} ${Duration.parse("")} ${Duration.parse("5")} ${Duration.parse("9223372036854775808ns")}")
  let t = Time.unix(1767225600)
  print("${t} ${t.add(Duration.ms(500))} ${Time.unix(-1)} ${Time.unix_ms(951782400123)}")
  print("${Time.parse_rfc3339("2026-01-01T09:00:00+09:00") == Ok(t)} ${Time.parse_rfc3339("2026-01-01T00:00:00.25Z")}")
  print("${Time.parse_rfc3339("2001-02-29T00:00:00Z")} ${Time.parse_rfc3339("9999-12-31T00:00:00Z")}")
  print("${t.since(Time.unix(1767225000))} ${t.as_unix()} ${Time.unix_ms(-1).as_unix()}")
  let a = Instant.now()
  print("${a.elapsed() >= Duration.zero()} ${a.add(Duration.s(1)).since(a)}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "1.5s 1h2m3.5s 3µs 0s -200ms",
            "1500 1 1.5 true 6s 500ms",
            "2s 1s -2s",
            "Ok(1h30m0s) Ok(-1h30m0s) Ok(500ns) Ok(1.000000001s)",
            r#"Err("unknown unit \"x\" in duration \"2x\"") Err("invalid duration \"\"") Err("missing unit in duration \"5\"") Err("invalid duration \"9223372036854775808ns\"")"#,
            "2026-01-01T00:00:00Z 2026-01-01T00:00:00.5Z 1969-12-31T23:59:59Z 2000-02-29T00:00:00.123Z",
            "true Ok(2026-01-01T00:00:00.25Z)",
            r#"Err("out of range in RFC 3339 time: \"2001-02-29T00:00:00Z\"") Err("out of range of a Time (1677 to 2262): \"9999-12-31T00:00:00Z\"")"#,
            "10m0s 1767225600 -1",
            "true 1s",
        ]
    );
    for (src, error) in [
        (
            "pub fn f() -> Duration = Duration(5)\n",
            "'Duration' is a constructor of 'Duration', which is opaque",
        ),
        (
            "pub fn f(d: Duration) -> Int = d.0\n",
            "'Duration' is opaque, so the value it wraps is hidden outside its package \"prelude\"",
        ),
        ("pub fn f(d: Duration) -> Int = d + 1\n", "type mismatch"),
        ("pub fn f() -> Time = Time.now()\n", "Clock"),
        (
            "pub fn f() -> Int with Clock = now_ns()\n",
            "'now_ns' is the prelude's; call Time.now()",
        ),
        (
            "pub fn f() -> Int with Clock = monotonic_ns()\n",
            "'monotonic_ns' is the prelude's; call Instant.now()",
        ),
        (
            "pub fn f() -> Result[(), String] with Clock = sleep(5)\n",
            "expected Duration, found Int",
        ),
        (
            "pub fn f() with Spawn, Clock { school(deadline: 5) { () } }\n",
            "expected Duration, found Int",
        ),
        (
            "pub fn f() -> Result[(), String] with Clock = sleep_ms(5)\n",
            "it is `sleep(Duration.ms(n))` now",
        ),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// The calendar of a `Time` (SPEC §4): its parts in UTC, its weekday, and
/// months added as PostgreSQL and java.time add them, to the month's last
/// day where the day is missing. A day that does not exist is a contract
/// failure, not another day.
#[test]
fn times_have_a_calendar() {
    let src = r#"
pub fn main() with Stdio {
  let t = Time.date(2026, 1, 31).add(Duration.h(9) + Duration.min(30))
  print("${t} ${t.year()} ${t.month()} ${t.day()} ${t.hour()} ${t.minute()} ${t.second()} ${t.nanosecond()} ${t.year_day()} ${t.weekday()} ${t.weekday().iso_number()}")
  print("${t.add_months(1)} ${t.add_months(-2)} ${t.add_months(13)} ${Time.date(2024, 2, 29).add_years(1)} ${Time.date(2024, 2, 29).add_years(4)}")
  print("${t.truncate(Duration.h(24))} ${t.round(Duration.h(24))} ${Time.unix(-1).truncate(Duration.h(24))} ${Time.unix(-1).weekday()}")
  print("${Time.date(1970, 1, 1).weekday()} ${Time.date(2000, 12, 31).year_day()} ${Time.unix(-9223372036).year()} ${Monday == Monday}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "2026-01-31T09:30:00Z 2026 1 31 9 30 0 0 31 Saturday 6",
            "2026-02-28T09:30:00Z 2025-11-30T09:30:00Z 2027-02-28T09:30:00Z 2025-02-28T00:00:00Z 2028-02-29T00:00:00Z",
            "2026-01-31T00:00:00Z 2026-01-31T00:00:00Z 1969-12-31T00:00:00Z Wednesday",
            "Thursday 366 1677 true",
        ]
    );
    let e = run_err(
        "pub fn f() -> Int = Time.date(2026, 2, 30).day()\n",
        "f",
        &[],
    );
    assert!(e.contains("requires"), "{e}");
    let e = compile_err("pub fn f() -> Bool = Monday < Friday\n");
    assert!(e.contains("Ord"), "{e}");
}

#[test]
fn maps() {
    let src = r#"
pub fn main() with Stdio {
  let s = Map.new().insert("b", 2).insert("a", 1).insert("c", 3).insert("b", 20)
  print("${s} ${s.len()}")
  print("${s.get("b")} ${s.get("z")} ${s.get_or("z", 0)} ${s.contains("a")}")
  print("${s.keys()} ${s.values()}")
  print(s.fold("", fn(acc: String, k: String, v: Int) -> String { acc + k + "${v}" }))
  let t = s.remove("a").remove("zz")
  print("${t} ${s.len()} ${t.len()} ${Map.new().insert(1, 1).remove(1).is_empty()}")
  print("${s == Map.new().insert("c", 3).insert("a", 1).insert("b", 20)} ${s == t}")
  // Counting, with the receiver read again in the arguments.
  var m = Map.new().insert("x", 1)
  m = m.insert("x", m.get_or("x", 0) + 1)
  print("${m}")
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"{"a": 1, "b": 20, "c": 3} 3"#,
            "Some(20) None 0 true",
            r#"["a", "b", "c"] [1, 20, 3]"#,
            "a1b20c3",
            r#"{"b": 20, "c": 3} 3 2 true"#,
            "true false",
            r#"{"x": 2}"#,
        ]
    );
}

/// `Map` is a hash table whose results depend on its keys and values alone:
/// next to a tree (`SortedMap`) and to Rust's `BTreeMap`, the same steps
/// give the same maps, walked in key order.
#[test]
fn a_map_is_a_hash_table_that_shows_only_its_keys_and_values() {
    let src = std::fs::read_to_string("tests/data/maps.ayu").unwrap();
    assert_eq!(
        lines(&src),
        [
            "368 368 true true true",
            "true true",
            "true true",
            r#"{1: "A", 2: "b", 3: "c"} {1: "A", 2: "b", 3: "c"} true [1, 2, 3] ["A", "b", "c"]"#,
            r#"{1: "A", 2: "b", 3: "c"} {2: "b!", 3: "c", 4: "d"} false 3 3"#,
            r#"{"": 1, "a longer word than eight bytes": 1, "apple": 3, "pear": 2} Some(3) None true"#,
            r#"1 ["one again"]"#,
            r#"{Name("a"): 1, Name("b"): 1, Id(1): 1, Id(2): 1, At(Point { x: 1, y: 2 }): 2, Nothing: 1} Some(2) None"#,
            "{} 0 None true true",
        ]
    );
    // The same steps on a `BTreeMap`.
    let churn = |n: i64| {
        let mut m = std::collections::BTreeMap::new();
        let (mut x, mut check) = (12345i64, 0i64);
        for i in 0..n {
            x = (x * 1103515245 + 12345) % 2147483648;
            let k = x % 500;
            match x / 500 % 4 {
                0 => {
                    m.remove(&k);
                }
                1 => *m.entry(k).or_insert(0) += 1,
                _ => {
                    m.insert(k, i);
                }
            }
            let found = m.get(&(x / 7 % 500)).copied().unwrap_or(-1);
            check = (check * 31 + m.len() as i64 + found) % 1_000_000_007;
        }
        check
    };
    for n in [10, 3_000, 50_000] {
        assert_eq!(call(&src, "churn", &[n]), Some(churn(n)), "{n} steps");
    }
    assert_eq!(call(&src, "nested", &[1000]), Some(250 + 4));
    assert_eq!(call(&src, "pushed", &[1000]), Some(500 + 2));
    assert_eq!(call(&src, "plain", &[1000]), Some(2000));
    // A map that nothing else holds is changed in place, and so is a map
    // or an array inside it that `update` takes out: four times the steps
    // take about four times the work.
    let wasm = wasm(&src);
    for func in ["plain", "nested", "pushed"] {
        assert_linear(&wasm, func, 4_000);
    }
    // Entries removed and put back leave memory as it was.
    let (_, small) = run_and_measure(&wasm, "churn", 5_000);
    let (_, large) = run_and_measure(&wasm, "churn", 200_000);
    assert_eq!(small, large, "memory grew with the steps");
}

/// A `String`'s and an `Int`'s hash is SipHash-1-3 of its bytes, under the
/// key (`state`, `state ^ 0x9e3779b97f4a7c15`): the values of a reference
/// implementation.
#[test]
fn a_hash_is_siphash_1_3() {
    // A program cannot make a `HashState` or read one, so `keyed` is taken
    // as the prelude's (`ayu::check_with_prelude_fns`).
    let src = r#"
fn keyed[T: Hash](x: T, k: Int) -> Int = x.hash(HashState(k)).0
pub fn main() with Stdio {
  let k = 81985529216486895
  for s in ["", "a", "apple", "12345678", "a longer word than eight bytes"].to_list() {
    print(keyed(s, k))
  }
  print(keyed(42, k))
  print(keyed(0 - 7, k))
}
"#;
    fn sip13(k0: u64, k1: u64, data: &[u8]) -> u64 {
        let mut v = [
            k0 ^ 0x736f6d6570736575,
            k1 ^ 0x646f72616e646f6d,
            k0 ^ 0x6c7967656e657261,
            k1 ^ 0x7465646279746573,
        ];
        fn round(v: &mut [u64; 4]) {
            v[0] = v[0].wrapping_add(v[1]);
            v[1] = v[1].rotate_left(13) ^ v[0];
            v[0] = v[0].rotate_left(32);
            v[2] = v[2].wrapping_add(v[3]);
            v[3] = v[3].rotate_left(16) ^ v[2];
            v[0] = v[0].wrapping_add(v[3]);
            v[3] = v[3].rotate_left(21) ^ v[0];
            v[2] = v[2].wrapping_add(v[1]);
            v[1] = v[1].rotate_left(17) ^ v[2];
            v[2] = v[2].rotate_left(32);
        }
        let (words, rest) = data.as_chunks::<8>();
        for c in words {
            let w = u64::from_le_bytes(*c);
            v[3] ^= w;
            round(&mut v);
            v[0] ^= w;
        }
        let mut last = (data.len() as u64 & 255) << 56;
        for (i, b) in rest.iter().enumerate() {
            last |= (*b as u64) << (8 * i);
        }
        v[3] ^= last;
        round(&mut v);
        v[0] ^= last;
        v[2] ^= 0xff;
        for _ in 0..3 {
            round(&mut v);
        }
        v[0] ^ v[1] ^ v[2] ^ v[3]
    }
    let k0 = 0x0123_4567_89ab_cdefu64;
    let k1 = k0 ^ 0x9e37_79b9_7f4a_7c15;
    let mut want: Vec<String> = [
        "",
        "a",
        "apple",
        "12345678",
        "a longer word than eight bytes",
    ]
    .iter()
    .map(|s| (sip13(k0, k1, s.as_bytes()) as i64).to_string())
    .collect();
    want.push((sip13(k0, k1, &42i64.to_le_bytes()) as i64).to_string());
    want.push((sip13(k0, k1, &(-7i64).to_le_bytes()) as i64).to_string());
    // The reference's own answer for one of them, so that both are not
    // wrong the same way.
    assert_eq!(want[2], "-1950434183565828309");
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Build, &["keyed"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(&typed, ayu::codegen::Options::default());
    let (_, host) = run(&wasm, "main", &[], false).unwrap();
    let got: Vec<String> = host.output.iter().map(|v| v.to_string()).collect();
    assert_eq!(got, want);
}

/// An `Array` has what a `List` has under the same names, and each gives
/// what the list's gives: the same elements in the same order.
#[test]
fn an_array_has_the_lists_methods_with_the_same_results() {
    let src = r#"
fn even(x: Int) -> Bool = x % 2 == 0
fn big(x: Int) -> Bool = x > 90

pub fn same(n: Int) -> Int {
  var xs: List[Int] = Nil
  var names: List[String] = Nil
  var i = n
  while i > 0 {
    i = i - 1
    xs = Cons(i * 37 % 101, xs)
    names = Cons("n${i}", names)
  }
  let a = xs.to_array()
  let b = names.to_array()
  var ok = 0
  if a.filter(even).to_list() == xs.filter(even) { ok = ok + 1 }
  if a.reverse().to_list() == xs.reverse() { ok = ok + 1 }
  if a.zip(b).to_list() == xs.zip(names) { ok = ok + 1 }
  if a.zip(b.filter(fn(s: String) -> Bool { s.len() < 3 })).len() == xs.zip(names.filter(fn(s: String) -> Bool { s.len() < 3 })).len() { ok = ok + 1 }
  if b.enumerate().to_list() == names.enumerate() { ok = ok + 1 }
  if a.find(big) == xs.find(big) { ok = ok + 1 }
  if a.find(fn(x: Int) -> Bool { x > 1000 }) == None { ok = ok + 1 }
  if a.contains(37) == xs.contains(37) && a.contains(0 - 1) == false { ok = ok + 1 }
  if b.join(", ") == names.join(", ") && b.join("") == names.join("") { ok = ok + 1 }
  // The array they were made from is as it was.
  if a.to_list() == xs && a.len() == n { ok = ok + 1 }
  ok
}

pub fn main() with Stdio {
  let a = [5, 2, 8, 3]
  let b = ["x", "y", "z"]
  let none: Array[String] = Array.new()
  let solo = ["solo"]
  print("${a.filter(even)} ${a.reverse()} ${a.zip(b)} ${b.enumerate()}")
  print("${a.find(even)} ${a.find(big)} ${a.contains(8)} ${a.contains(9)} ${b.join(", ")}")
  print("[${none.join("-")}] ${none.reverse()} ${none.zip(a)} ${b.zip(none).len()} ${none.enumerate()} ${none.find(fn(s: String) -> Bool { true })} ${solo.join("-")}")
}

// A chain on an array of n elements takes work in proportion to n.
pub fn chain(n: Int) -> Int {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n { a = a.push(i); i = i + 1 }
  let kept = a.map(fn(x: Int) -> Int { x * 3 }).filter(even).reverse()
  kept.zip(kept.enumerate()).len() + if kept.contains(0 - 1) { 1 } else { 0 }
}
"#;
    for n in [0, 1, 2, 50, 300] {
        assert_eq!(call(src, "same", &[n]), Some(10), "{n} elements");
    }
    assert_eq!(
        lines(src),
        [
            r#"[2, 8] [3, 8, 2, 5] [(5, "x"), (2, "y"), (8, "z")] [(0, "x"), (1, "y"), (2, "z")]"#,
            "Some(2) None true false x, y, z",
            "[] [] [] 0 [] None solo",
        ]
    );
    assert_eq!(call(src, "chain", &[1000]), Some(500));
    assert_linear(&wasm(src), "chain", 4_000);
}

/// `[1, 2, 3]` is an `Array`: built in one allocation, its elements in the
/// order written; a `List` is asked for by name, and a literal does not
/// become one where one is expected.
#[test]
fn a_literal_is_an_array() {
    let src = r#"
fn say(n: Int) -> Int with Stdio {
  print("say ${n}")
  n
}

fn half(n: Int) -> Result[Int, String] = if n % 2 == 0 { Ok(n / 2) } else { Err("odd ${n}") }

// An element that fails leaves the function before the array is made.
fn halves(a: Int, b: Int, c: Int) -> Result[Array[Int], String] = Ok([half(a)?, half(b)?, half(c)?])

fn total(xs: List[Int]) -> Int = xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })

// Made and let go many times: the memory is given back, the strings too.
pub fn churn(n: Int) -> Int {
  var i = 0
  var t = 0
  while i < n {
    let words = ["a${i}", "b${i}", "c${i}"]
    let nested = [[i, i + 1], [], [i + 2]]
    t = t + words.at(2).len() + nested.at(0).at(1) + nested.len()
    i = i + 1
  }
  t % 1000
}

pub fn main() with Stdio {
  let a = [1, 2, 3]
  let b = a.push(4)
  let none: Array[String] = []
  print("${a} ${b} ${a.len()} ${a.at(1)} ${none.len()} ${[[1], [], [2, 3]]} ${[(1, "a")]}")
  var v = 7
  let order = [say(1), v, { v = 2; 3 }, v, say(5)]
  print("${order} ${[print("x"), (), print("y")].len()}")
  print("${halves(2, 4, 6)} ${halves(2, 3, 6)}")
  print("${total([1, 2, 3].to_list())} ${[1, 2, 3].to_list() == Cons(1, Cons(2, Cons(3, Nil)))} ${[1, 2] == [1, 2]}")
  for x in ["p", "q"] { print(x) }
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"[1, 2, 3] [1, 2, 3, 4] 3 2 0 [[1], [], [2, 3]] [(1, "a")]"#,
            "say 1",
            "say 5",
            "x",
            "y",
            "[1, 7, 3, 2, 5] 3",
            r#"Ok([1, 2, 3]) Err("odd 3")"#,
            "6 true true",
            "p",
            "q",
        ]
    );
    let wasm = wasm(src);
    let pages = |n: i64| run(&wasm, "churn", &[n], false).unwrap().1.memory_pages;
    assert_eq!(pages(10), pages(100_000));
    for (src, error) in [
        (
            "fn f(xs: List[Int]) -> Int = xs.len()\npub fn g() -> Int = f([1, 2])",
            "2:23: type mismatch: expected List[Int], found Array[Int]",
        ),
        (
            "pub fn g() -> List[Int] = [1, 2]",
            "expected List[Int], found Array[Int]",
        ),
        ("pub fn g() -> Int = [1, \"a\"].len()", "expected Int"),
        ("pub fn g() -> Int = [].len()", "cannot infer the type"),
    ] {
        let e = compile_err(src);
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// A `Slice` is a part of an array that is not copied: it reads what the
/// array has there, is equal to a slice of the same elements wherever they
/// are, and stays what it was when the array is changed after.
#[test]
fn a_slice_is_a_part_of_an_array_that_is_not_copied() {
    let src = r#"
// Taking the rest again and again copies nothing.
fn sum(xs: Slice[Int]) -> Int {
  var rest = xs
  var total = 0
  while !rest.is_empty() {
    total = total + rest.at(0)
    rest = rest.slice(1, rest.len())
  }
  total
}

fn numbers(n: Int) -> Array[Int] {
  var a: Array[Int] = Array.new()
  var i = 0
  while i < n { a = a.push(i * 7 % 13); i = i + 1 }
  a
}

pub fn summed(n: Int) -> Int = sum(numbers(n).as_slice())

// Every part of an array, next to the same elements copied out.
pub fn parts(n: Int) -> Int {
  let a = numbers(n)
  var ok = 0
  var from = 0
  while from <= n {
    var to = from
    while to <= n {
      let s = a.slice(from, to)
      var copy: Array[Int] = Array.new()
      var i = from
      while i < to { copy = copy.push(a.at(i)); i = i + 1 }
      var walked: Array[Int] = Array.new()
      for x in s { walked = walked.push(x) }
      let same = s.len() == to - from && s.to_array() == copy && walked == copy && s == copy.as_slice()
      let made = s.reverse() == copy.reverse() && s.map(fn(x: Int) -> Int { x + 1 }) == copy.map(fn(x: Int) -> Int { x + 1 }) && s.filter(fn(x: Int) -> Bool { x % 2 == 0 }) == copy.filter(fn(x: Int) -> Bool { x % 2 == 0 })
      let read = s.fold(0, fn(acc: Int, x: Int) -> Int { acc * 3 + x }) == copy.fold(0, fn(acc: Int, x: Int) -> Int { acc * 3 + x }) && s.contains(5) == copy.contains(5) && s.find(fn(x: Int) -> Bool { x > 9 }) == copy.find(fn(x: Int) -> Bool { x > 9 })
      let ends = s.get(0) == copy.get(0) && s.get(to - from) == None && s.last() == copy.last() && s.is_empty() == (from == to) && "${s}" == "${copy}"
      if same && made && read && ends {
        ok = ok + 1
      }
      to = to + 1
    }
    from = from + 1
  }
  ok
}

pub fn main() with Stdio {
  let a = [10, 20, 30, 40, 50]
  let mid = a.slice(1, 4)
  print("${a.as_slice()} ${mid} ${mid.len()} ${mid.at(0)} ${mid.get(3)} ${mid.last()} ${mid.slice(1, 3)} ${mid.slice(3, 3)}")
  // A slice of a slice counts from the slice's start.
  print("${mid.slice(1, 3).at(0)} ${mid.slice(1, 3).slice(1, 2)} ${a.slice(0, 0).is_empty()} ${a.slice(5, 5).len()}")
  // The array changed after: the slice has what it had.
  var b = [1, 2, 3]
  let held = b.slice(0, 2)
  b = b.set(0, 9).push(4)
  print("${held} ${b} ${held == [1, 2].as_slice()} ${held == b.slice(0, 2)}")
}

pub fn before() -> Int = numbers(4).slice(3, 2).len()
pub fn beyond() -> Int = numbers(4).slice(1, 5).len()
pub fn at_end() -> Int = numbers(4).slice(1, 3).at(2)
"#;
    assert_eq!(
        lines(src),
        [
            "[10, 20, 30, 40, 50] [20, 30, 40] 3 20 None Some(40) [30, 40] []",
            "30 [40] true 0",
            "[1, 2] [9, 2, 3, 4] true false",
        ]
    );
    // n + 1 starts, each with every end from it: (n + 1)(n + 2) / 2 parts.
    assert_eq!(call(src, "parts", &[12]), Some(13 * 14 / 2));
    let expected: i64 = (0..1000i64).map(|i| i * 7 % 13).sum();
    assert_eq!(call(src, "summed", &[1000]), Some(expected));
    let wasm = wasm(src);
    assert_linear(&wasm, "summed", 4_000);
    // The indexes are checked, not clamped.
    for (func, what) in [
        (
            "before",
            "'Array.slice' requires 0 <= from && from <= to && to <= self.len()",
        ),
        (
            "beyond",
            "'Array.slice' requires 0 <= from && from <= to && to <= self.len()",
        ),
        (
            "at_end",
            "'Slice.at' requires 0 <= index && index < self.len()",
        ),
    ] {
        let err = run(&wasm, func, &[], false).unwrap_err().to_string();
        assert!(err.contains(what), "{func}: {err}");
    }
    // A linear value cannot be in a slice, which could give it out twice.
    let err = compile_err(
        "pub linear struct Tx { id: Int }\npub fn f(a: Array[Tx]) -> Slice[Tx] = a.as_slice()",
    );
    assert!(
        err.contains("a linear value cannot go through 'Array.as_slice'"),
        "{err}"
    );
}

#[test]
fn example_words() {
    assert_eq!(
        lines(&example("words")),
        [
            r#"8 words: {"and": 2, "bat": 1, "cat": 1, "hat": 1, "mat": 1, "on": 1, "sat": 1, "the": 4}"#,
            "the: Some(4), dog: None",
            r#"{1: ["bat", "cat", "hat", "mat", "on", "sat"], 2: ["and"], 4: ["the"]}"#,
            "most frequent: the (4 times)",
            r#"["bat", "cat", "hat", "mat", "on", "sat"] (still 8 in the first map)"#,
        ]
    );
}

#[test]
fn for_loops_over_lists_maps_and_ranges() {
    let src = r#"
fn first_big(xs: List[Int]) -> Int {
  for x in xs {
    if x > 2 { return x }
  }
  -1
}
pub fn main() with Stdio {
  var sum = 0
  for i in 0..10 {
    sum = sum + i
  }
  print(sum)
  var pairs = ""
  for i in 1..=3 {
    for j in i..=3 {
      pairs = pairs + "${i}${j} "
    }
  }
  print(pairs)
  for (i, w) in ["a", "b"].to_list().enumerate() {
    print("${i}: ${w}")
  }
  for (k, v) in Map.new().insert("y", 2).insert("x", 1) {
    print("${k}=${v}")
  }
  for _ in 0..2 {
    print("hi")
  }
  for ((a, b), c) in [((1, 2), 3)].to_list() {
    print(a + b + c)
  }
  print("${first_big([1, 5, 3].to_list())} ${first_big([1].to_list())}")
  let r = 2..5
  print("${r} ${r.len()} ${r.contains(4)} ${r.contains(5)} ${r.to_list()} ${(5..2).len()} ${(5..2).is_empty()}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "45",
            "11 12 13 22 23 33 ",
            "0: a",
            "1: b",
            "x=1",
            "y=2",
            "hi",
            "hi",
            "6",
            "5 -1",
            "2..5 3 true false [2, 3, 4] 0 true",
        ]
    );
    // Over a channel, a tuple pattern takes each value apart.
    let src = r#"
fn produce(ch: Chan[(Int, String)]) with Spawn {
  let _ = ch.send((1, "a"))
  let _ = ch.send((2, "b"))
  ch.close()
}
pub fn main() with Stdio, Spawn {
  let ch = chan(4)
  school {
    spawn produce(ch)
    for (n, s) in ch {
      print("${n}${s}")
    }
  }
}
"#;
    assert_eq!(lines(src), ["1a", "2b"]);
}

#[test]
fn for_errors() {
    let err = compile_err("fn f(xs: List[Option[Int]]) { for Some(x) in xs { } }");
    assert!(
        err.contains("a `for` pattern must match every element"),
        "{err}"
    );
    let err = compile_err("fn f() { for (a, b) in [1].to_list() { } }");
    assert!(
        err.contains("a pattern for a tuple of 2 elements, but the value has type Int"),
        "{err}"
    );
}

#[test]
fn break_and_continue() {
    let src = r#"
fn first_neg(xs: List[Int]) -> Option[Int] {
  var found = None
  for x in xs {
    if x < 0 {
      found = Some(x)
      break
    }
  }
  found
}
pub fn main() with Stdio {
  var s = 0
  for i in 0..100 {
    if i % 2 == 0 { continue }
    if i > 10 { break }
    s = s + i
  }
  print(s)
  print("${first_neg([3, -2, -5].to_list())} ${first_neg([1].to_list())}")
  var n = 0
  while true {
    n = n + 1
    match n {
      5 => break
      _ => continue
    }
  }
  print(n)
  let words = ["a", "bb", "ccc", "dd"].to_list()
  var out = ""
  for (i, w) in words.enumerate() {
    for c in w.chars() {
      if c == 'c' { break }
      out = out + "${c}"
    }
    if i == 2 { continue }
    out = out + "|"
  }
  print(out)
  let m = Map.new().insert(1, "x").insert(2, "y").insert(3, "z")
  for (k, v) in m {
    if k == 2 { continue }
    print("${k}${v}")
  }
}
"#;
    assert_eq!(
        lines(src),
        ["25", "Some(-2) None", "5", "a|bb|dd|", "1x", "3z"]
    );
}

#[test]
fn break_and_continue_errors() {
    let err = compile_err("fn f() { break }");
    assert!(err.contains("`break` outside a loop"), "{err}");
    // A closure's body is a function of its own.
    let err = compile_err("fn f() { while true { let g = fn() { continue } } }");
    assert!(err.contains("`continue` outside a loop"), "{err}");
    let err = compile_err("fn f() with Spawn { while true { school { break } } }");
    assert!(
        err.contains("`break` cannot leave a `school` block"),
        "{err}"
    );
}

#[test]
fn arrays() {
    let src = "
pub fn main() with Stdio {
  var a: Array[Int] = Array.new()
  for i in 0..5 {
    a = a.push(i * i)
  }
  let b = a
  let c = a.set(0, -1)
  print(\"${a} ${b} ${c}\")
  print(\"${a.get(4)} ${a.get(5)} ${a.get(-1)} ${a.last()} ${Array.filled(0, 1).pop().len()}\")
  var sum = 0
  for x in c {
    sum = sum + x
  }
  print(sum)
  let words = [\"a\", \"bb\"]
  print(\"${words.map(fn(w: String) -> Int { w.len() })} ${words.push(\"c\").to_list()} ${words == [\"a\", \"bb\"]}\")
}";
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "[0, 1, 4, 9, 16] [0, 1, 4, 9, 16] [-1, 1, 4, 9, 16]",
            "Some(16) None None Some(16) 0",
            "29",
            r#"[1, 2] ["a", "bb", "c"] true"#
        ]
    );
    // An index out of range fails `at`'s contract.
    let err = run(
        &wasm("pub fn f() -> Int = Array.filled(2, 7).at(2)"),
        "f",
        &[],
        false,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("precondition failed at 1:39: 'at' requires 0 <= index < len()"),
        "{err}"
    );
    let err = compile_err("pub fn f() -> Int = Array.filled(2, 7).raw_get(0)");
    assert!(err.contains("has no method 'raw_get'"), "{err}");
}

#[test]
fn bytes() {
    let src = r#"
fn show(o: Option[String]) -> String = match o {
  Some(s) => "Some(${s})",
  None => "None",
}

pub fn main() with Stdio {
  let b = "héllo, 鮎🐟".to_bytes()
  print("${b.len()} ${b.subbytes(0, 3)} ${b.subbytes(-5, 1)} ${b.subbytes(20, 30).len()}")
  print("${show(b.decode_utf8())} ${show(b.subbytes(0, 2).decode_utf8())}")
  var c = Bytes.new()
  for x in "abc".to_bytes() {
    c = c.push(x + 1)
  }
  let d = c
  c = c.set(0, 65)
  print("${show(c.decode_utf8())} ${show(d.decode_utf8())} ${c == "Acd".to_bytes()}")
  print("${c.get(5)} ${c.get(1)} ${c.at(2)} ${Bytes.filled(2, 255)} ${c.to_list().len()}")
  print("${show(c.concat("!".to_bytes()).pop().decode_utf8())} ${c.fold(0, fn(a: Int, x: Int) -> Int { a + x })}")
  // Not UTF-8: overlong, a surrogate, a lone continuation, cut short, too large.
  let bad = [[192, 128].to_list(), [237, 160, 128].to_list(), [128].to_list(), [226, 130].to_list(), [244, 144, 128, 128].to_list()].to_list()
  for xs in bad {
    var e = Bytes.new()
    for x in xs {
      e = e.push(x)
    }
    print(show(e.decode_utf8()))
  }
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "15 b\"h\\xc3\\xa9\" b\"h\" 0",
            "Some(héllo, 鮎🐟) None",
            "Some(Acd) Some(bcd) true",
            "None Some(99) 100 b\"\\xff\\xff\" 3",
            "Some(Acd) 264",
            "None",
            "None",
            "None",
            "None",
            "None",
        ]
    );
    // A value that is not a byte fails `set` or `push`; an index out of
    // range fails `at`.
    for (body, want) in [
        (
            "Bytes.filled(2, 0).set(0, 256).len()",
            "'set' requires 0 <= index < len() && 0 <= byte <= 255",
        ),
        (
            "Bytes.new().push(-1).len()",
            "'push' requires 0 <= byte <= 255",
        ),
        (
            "\"ab\".to_bytes().at(2)",
            "'at' requires 0 <= index < len()",
        ),
    ] {
        let err = run(
            &wasm(&format!("pub fn f() -> Int = {body}")),
            "f",
            &[],
            false,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains(want), "{body}: {err}");
    }
}

#[test]
fn method_errors_list_every_method() {
    // The lists come from the compiler's table and the prelude, so a prelude
    // method (`round`, `sin`, `to_char`, `decode_utf8`) is listed with the rest.
    for (body, want) in [
        (
            "1.5.foo()",
            "it has to_int(), floor(), ceil(), trunc(), sqrt(), abs(), to_float32(), to_radians(), to_degrees(), round(), sin(), cos(), tan(), asin(), acos(), atan(), atan2(x), exp(), ln(), log10(), log2(), pow(y), rem(y), to_fixed(decimals) and to_string()",
        ),
        (
            "1.foo()",
            "it has to_float(), to_float32(), wrapping_add(b), wrapping_sub(b), wrapping_mul(b), wrapping_neg(), bit_and(b), bit_or(b), bit_xor(b), bit_not(), shift_left(n), shift_right(n), shift_right_unsigned(n), rotate_right32(n), rotate_left32(n), count_ones(), leading_zeros(), trailing_zeros(), abs(), checked_add(b), checked_sub(b), checked_mul(b), to_char() and to_string()",
        ),
        (
            "\"a\".to_bytes().foo()",
            "pop(), get(i), is_empty(), mask_at(at, lo, hi), count(byte), subbytes(from, to), concat(other), fold(init, f), to_list(), preview(n), decode_utf8() and decode_utf8_range(from, to)",
        ),
        (
            "[1].to_list().foo()",
            "to_array(), all(f), any(f), find(f), contains(x) and join(sep)",
        ),
        // The names these two had: `slice` is kept for a part of an array
        // that is not copied.
        (
            "\"abc\".slice(0, 1)",
            "type String has no method 'slice'; it is `substring(from, to)` now",
        ),
        (
            "\"abc\".to_bytes().slice(0, 1)",
            "type Bytes has no method 'slice'; it is `subbytes(from, to)` now",
        ),
    ] {
        let err = compile_err(&format!("pub fn f() -> Int {{\n  let x = {body}\n  0\n}}"));
        assert!(err.contains(want), "{body}: {err}");
    }
    // The prelude's helpers are not methods.
    for body in [
        "1.5.scale(2)",
        "1.5.zeros()",
        "Array.filled(1, 0).filled(2, 0)",
    ] {
        let err = compile_err(&format!("pub fn f() -> Int {{\n  let x = {body}\n  0\n}}"));
        assert!(err.contains("has no method"), "{body}: {err}");
    }
    // Nor are the primitives only the prelude may call.
    let err = compile_err("pub fn f() -> Int = \"ab\".to_bytes().raw_get(0)");
    assert!(err.contains("has no method 'raw_get'"), "{err}");
}

#[test]
fn option_result_and_find() {
    let src = r#"
fn parse(s: String) -> Result[Int, String] = match s.to_int() {
  Some(n) => Ok(n),
  None => Err("not a number: ${s}"),
}

pub fn main() with Stdio {
  let xs = [3, 8, 5, 12].to_list()
  print("${xs.find(fn(x: Int) -> Bool { x > 4 })} ${xs.find(fn(x: Int) -> Bool { x > 99 })}")
  let o: Option[Int] = None
  print("${Some(1).unwrap_or(9)} ${o.unwrap_or(9)} ${o.is_none()} ${Some(2).is_some()} ${Some(2).map(fn(x: Int) -> Int { x * 10 })}")
  print("${o.ok_or("missing")} ${parse("7").ok()} ${parse("x").err()} ${parse("x").unwrap_or(0)}")
  print("${parse("4").map(fn(n: Int) -> Int { n + 1 })} ${parse("q").map_err(fn(e: String) -> Int { e.len() })} ${parse("1").is_ok()} ${parse("z").is_err()}")
  print("\u{1F41F} caf\u{e9} \u{41}")
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "Some(8) None",
            "1 9 true true Some(20)",
            r#"Err("missing") Some(7) Some("not a number: x") 0"#,
            "Ok(5) Err(15) true true",
            "🐟 café A",
        ]
    );
    // A program's own method of the same name comes first.
    let src = "impl[T] Option[T] {\n  fn is_some(self) -> Bool = false\n}\npub fn f() -> Bool = Some(1).is_some()";
    assert_eq!(call(src, "f", &[]), Some(0));
}

// Float's math (sin to pow and rem) is Ayu code in the prelude, ported from
// musl's fdlibm and Arm routines, so every host gives the same bits: these
// are musl's, edge cases as C99 and IEEE 754 give them. The program prints
// each result's bits, found with exact arithmetic.
#[test]
fn float_math_gives_musl_bits() {
    use std::f64::consts::{
        E, FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, FRAC_PI_6, LN_2, LOG2_10, LOG10_2, PI, SQRT_2,
    };

    let src = r#"
fn pow2(k: Int) -> Float {
  var p = 1.0
  for _ in 0..k {
    p = p * 2.0
  }
  p
}

// The IEEE 754 bits of x, by exact arithmetic (NaN as 0x7ff8000000000000).
fn bits(x: Float) -> Int {
  if x != x {
    return 9221120237041090560
  }
  let sign = if x < 0.0 || x == 0.0 && 1.0 / x < 0.0 { -9223372036854775807 - 1 } else { 0 }
  var m = x.abs()
  if m == 0.0 {
    return sign
  }
  if m == 1.0 / 0.0 {
    return sign.bit_or(2047.shift_left(52))
  }
  var e = 0
  while m >= 2.0 {
    m = m * 0.5
    e = e + 1
  }
  while m < 1.0 {
    m = m * 2.0
    e = e - 1
  }
  if e < -1022 {
    return sign.bit_or((m * pow2(e + 1074)).to_int())
  }
  sign.bit_or((e + 1023).shift_left(52)).bit_or(((m - 1.0) * pow2(52)).to_int())
}

pub fn main() with Stdio {
  let inf = 1.0 / 0.0
  let nan = 0.0 / 0.0
  let pi = Float.pi()
  for x in [
    // Huge arguments are reduced exactly (Payne-Hanek).
    1e22.sin(), 1e22.cos(), 1e22.tan(), 1.0e300.sin(), (-1.7976931348623157e308).cos(),
    // Ordinary values, and near multiples of pi/2.
    1.0.sin(), 1.0.cos(), 1.0.tan(), pi.sin(), (pi / 2.0).cos(), (pi / 4.0).tan(), 100.0.sin(),
    0.5.asin(), 0.5.acos(), (-1.0).asin(), (-1.0).acos(), 1.0.atan(), (-2.5).atan(),
    1.0.exp(), (-1.0).exp(), 709.0.exp(), (-745.0).exp(), 2.0.ln(), 0.75.ln(), 1000.0.log10(),
    2.0.log10(), 8.0.log2(), 10.0.log2(), 2.0.pow(0.5), 2.0.pow(10.0), 10.0.pow(-2.0), 1.5.pow(2.5),
    (-2.0).pow(3.0), 5.5.rem(2.0), 7.0.rem(-2.0), (-7.0).rem(2.0), 1e300.rem(3.0),
    // Edge cases, as C99 and IEEE 754 give them.
    (-0.0).pow(-1.0), 0.0.pow(-1.0), nan.pow(0.0), 1.0.pow(nan), (-8.0).pow(1.0 / 3.0), (-1.0).pow(inf),
    0.0.atan2(1.0), (-0.0).atan2(1.0), 0.0.atan2(-1.0), (-0.0).atan2(-1.0), 0.0.atan2(0.0), (-0.0).atan2(0.0),
    0.0.atan2(-0.0), (-0.0).atan2(-0.0), 1.0.atan2(0.0), (-1.0).atan2(-0.0), inf.atan2(inf), inf.atan2(-inf),
    (-inf).atan2(inf), (-inf).atan2(-inf), 1.0.atan2(inf), (-1.0).atan2(inf), 1.0.atan2(-inf), (-1.0).atan2(-inf),
    inf.atan2(1.0), (-inf).atan2(-1.0), nan.atan2(1.0), 1.0.atan2(nan),
    (-0.0).rem(1.0), 7.0.rem(0.0), inf.rem(2.0), 3.0.rem(inf), nan.rem(1.0),
    0.0.ln(), (-1.0).ln(), inf.ln(), 0.0.log10(), (-0.0).log2(), (-inf).exp(), 1000.0.exp(), nan.sin(),
    inf.cos(), (-0.0).sin(), (-0.0).tan(), (-0.0).atan(), 2.0.asin(),
  ] {
    print(bits(x))
  }
  // Compared in Ayu, too.
  let ok = 1e22.sin() == -0.8522008497671888 && (-0.0).pow(-1.0) == -inf && nan.pow(0.0) == 1.0
  print("${ok}")
}
"#;
    let want: [f64; 83] = [
        // huge arguments
        -0.8522008497671888,
        0.523214785395139,
        -1.628778225606899,
        -0.8178819121159085,
        -0.9999876894265599,
        // ordinary values
        0.8414709848078965,
        0.5403023058681398,
        1.5574077246549023,
        1.2246467991473532e-16,
        6.123233995736766e-17,
        0.9999999999999999,
        -0.5063656411097588,
        FRAC_PI_6,
        FRAC_PI_3,
        -FRAC_PI_2,
        PI,
        FRAC_PI_4,
        -1.1902899496825317,
        E,
        0.36787944117144233,
        8.218407461554972e+307,
        5e-324,
        LN_2,
        -0.2876820724517809,
        3.0,
        LOG10_2,
        3.0,
        LOG2_10,
        SQRT_2,
        1024.0,
        0.01,
        2.7556759606310752,
        -8.0,
        1.5,
        1.0,
        -1.0,
        0.0,
        // pow edge cases
        f64::NEG_INFINITY,
        f64::INFINITY,
        1.0,
        1.0,
        f64::NAN,
        1.0,
        // atan2: signed zeros, infinities and NaN
        0.0,
        -0.0,
        PI,
        -PI,
        0.0,
        -0.0,
        PI,
        -PI,
        FRAC_PI_2,
        -FRAC_PI_2,
        FRAC_PI_4,
        2.356194490192345,
        -FRAC_PI_4,
        -2.356194490192345,
        0.0,
        -0.0,
        PI,
        -PI,
        FRAC_PI_2,
        -FRAC_PI_2,
        f64::NAN,
        f64::NAN,
        // rem edge cases
        -0.0,
        f64::NAN,
        f64::NAN,
        3.0,
        f64::NAN,
        // logs, exp and trig at the edges
        f64::NEG_INFINITY,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        0.0,
        f64::INFINITY,
        f64::NAN,
        f64::NAN,
        -0.0,
        -0.0,
        -0.0,
        f64::NAN,
    ];
    let mut want: Vec<String> = want
        .iter()
        .map(|x| {
            let bits = if x.is_nan() {
                0x7ff8_0000_0000_0000
            } else {
                x.to_bits()
            };
            (bits as i64).to_string()
        })
        .collect();
    want.push("true".to_string());
    assert_eq!(lines(src), want);
}

/// A string compared with a literal, in a `match` or with `==`, is compared
/// in place: the length, then the bytes by one or two loads for a literal of
/// up to eight (SPEC §9). It says what the general comparison says, for
/// every length around eight, a difference at any byte, a string one byte
/// longer or shorter, text that is not ASCII, and the empty string.
#[test]
fn a_string_is_compared_with_a_literal_as_with_any_string() {
    let src = r#"
fn which(s: String) -> Int = match s {
  "" => 0
  "a" => 1
  "ab" => 2
  "abc" => 3
  "abcd" => 4
  "abcde" => 5
  "abcdef" => 6
  "abcdefg" => 7
  "abcdefgh" => 8
  "abcdefghi" => 9
  "abcdefghijklmnopq" => 10
  "é" => 11
  "日本" => 12
  "日本語" => 13
  "abd" => 14
  "abc" => 99
  _ => -1
}

// The same with `==`, the literal on either side, and `!=`.
fn equal(s: String) -> Int {
  var found = -1
  if s == "" { found = 0 }
  if "a" == s { found = 1 }
  if s == "ab" { found = 2 }
  if "abc" == s { found = 3 }
  if s == "abcd" { found = 4 }
  if !(s != "abcde") { found = 5 }
  if s == "abcdef" { found = 6 }
  if !("abcdefg" != s) { found = 7 }
  if s == "abcdefgh" { found = 8 }
  if s == "abcdefghi" { found = 9 }
  if s == "abcdefghijklmnopq" { found = 10 }
  if s == "é" { found = 11 }
  if s == "日本" { found = 12 }
  if s == "日本語" { found = 13 }
  if s == "abd" { found = 14 }
  found
}

fn xs(n: Int) -> String {
  var out = ""
  for _ in 0..n {
    out = out + "x"
  }
  out
}

// With no literal in sight: the general comparison.
fn slow(s: String, names: Array[String]) -> Int {
  for (i, name) in names.enumerate() {
    if s == name {
      return i
    }
  }
  -1
}

fn inside(s: Option[String], pair: (String, Int)) -> Int = match (s, pair) {
  (Some("ab"), ("abcde", n)) => n
  (Some("abcdefgh"), (_, 2)) => 20
  (None, ("", _)) => 30
  _ => -1
}

pub fn main() with Stdio {
  let names = ["", "a", "ab", "abc", "abcd", "abcde", "abcdef", "abcdefg", "abcdefgh", "abcdefghi", "abcdefghijklmnopq", "é", "日本", "日本語", "abd"]
  var tried = 0
  var wrong = 0
  var matched = 0
  for name in names {
    var all = [name, name + "a", name + "é", "a" + name, name + name]
    // Not ASCII: left whole.
    if name.len() < 18 && !name.starts_with("é") && !name.starts_with("日") {
      for i in 0..name.len() {
        // One byte changed, one left out, one put in.
        all = all.push(name.substring(0, i) + "x" + name.substring(i + 1, name.len()))
        all = all.push(name.substring(0, i) + name.substring(i + 1, name.len()))
        all = all.push(name.substring(0, i) + "x" + name.substring(i, name.len()))
      }
    }
    for s in all {
      let want = slow(s, names)
      tried = tried + 1
      if which(s) != want || equal(s) != want || equal("" + s + "") != want {
        wrong = wrong + 1
        print("${s}: ${which(s)} ${equal(s)} ${want}")
      }
      if want >= 0 {
        matched = matched + 1
      }
    }
  }
  print("${tried} ${wrong} ${matched}")
  // The first arm that matches, and a string made here against a literal.
  print("${which("ab" + "c")} ${xs(8) == "xxxxxxxx"} ${xs(7) == "xxxxxxxx"} ${xs(9) != "xxxxxxxx"}")
  print("${inside(Some("ab"), ("abcde", 7))} ${inside(Some("abcdefgh"), ("q", 2))} ${inside(None, ("", 0))} ${inside(Some("ab"), ("abcdf", 7))} ${inside(Some("abcdefgi"), ("q", 2))}")
}
"#;
    let out = lines(src);
    let counts: Vec<i64> = out[0].split(' ').map(|n| n.parse().unwrap()).collect();
    assert!(
        counts[0] > 250 && counts[1] == 0 && counts[2] > 20,
        "{out:?}"
    );
    assert_eq!(out[1..], ["3 true false true", "7 20 30 -1 -1"]);
}
