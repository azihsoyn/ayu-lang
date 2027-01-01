//! An enum such as `json.Value`, of variants with at most one field, one an
//! Int and one a Float, is held in one 64-bit word (SPEC §9): its numbers have
//! no cell. These are the known failures of values held so elsewhere ("NaN
//! boxing"): a NaN of the program's taken for an address, -0.0 that becomes 0,
//! an Int cut to the bits there are, an Int and a Float of one value taken for
//! each other, and a number that is counted or freed as an object.

mod common;
use common::*;

/// `N` is such an enum.
const TYPES: &str = r#"
enum N derives Eq { Nil0, I(Int), F(Float), S(String), L(Array[N]), O(Option[N]) }

fn show(v: N) -> String = match v {
  Nil0 => "nil"
  I(n) => "i${n}"
  F(x) => "f${x}"
  S(s) => "s${s}"
  L(xs) => "[" + xs.map(show).join(" ") + "]"
  O(Some(x)) => "some " + show(x)
  O(None) => "none"
}
"#;

fn program(body: &str) -> Vec<String> {
    lines(&format!("{TYPES}{body}"))
}

#[test]
fn an_int_past_the_bits_of_a_word_is_whole() {
    let out = program(
        r#"
pub fn main() with Stdio {
  var wrong = 0
  var p = 1
  for k in 0..63 {
    for d in [-2, -1, 0, 1, 2] {
      for n in [p.wrapping_add(d), 0.wrapping_sub(p).wrapping_add(d)] {
        match I(n) {
          I(m) => if m != n { wrong = wrong + 1 }
          _ => wrong = wrong + 1
        }
        if show(L([I(n)])) != "[i${n}]" || I(n) != I(n) || I(n) == I(n.wrapping_add(1)) { wrong = wrong + 1 }
      }
    }
    p = p.wrapping_add(p)
  }
  print("${wrong}")
}
"#,
    );
    assert_eq!(out, ["0"]);
}

#[test]
fn every_float_comes_back_as_it_was() {
    let out = program(
        r#"
fn same(x: Float) -> Bool = match F(x) {
  F(y) => y == x && "${1.0 / y}" == "${1.0 / x}"
  _ => false
}
pub fn main() with Stdio {
  var wrong = 0
  for x in [0.0, -0.0, 1.0, -1.5, 5e-324, -5e-324, 1.7976931348623157e308, -1.7976931348623157e308, 1.0 / 0.0, -1.0 / 0.0] {
    if !same(x) { wrong = wrong + 1 }
  }
  print("${wrong} ${show(F(-0.0))}")
}
"#,
    );
    assert_eq!(out, ["0 f-0.0"]);
}

/// A NaN as the program's arithmetic makes it, of either sign, is above the
/// bits of every other Float, where the Ints of a word are.
#[test]
fn a_nan_is_not_taken_for_an_address_or_an_int() {
    let out = program(
        r#"
pub fn main() with Stdio {
  let zero = [0.0].at(0)
  let inf = 1.0 / zero
  var wrong = 0
  for x in [zero / zero, -(zero / zero), inf - inf, -(inf - inf), inf * zero, (-1.0).sqrt(), -((-1.0).sqrt())] {
    let held = [F(x), I(1), F(x)]
    match held.at(2) {
      F(y) => if y == y { wrong = wrong + 1 }
      _ => wrong = wrong + 1
    }
    if show(L(held)) != "[fNaN i1 fNaN]" || F(x) == F(x) { wrong = wrong + 1 }
  }
  print("${wrong}")
}
"#,
    );
    assert_eq!(out, ["0"]);
}

#[test]
fn an_int_and_a_float_of_one_value_are_not_equal() {
    let out = program(
        r#"
pub fn main() with Stdio {
  print("${I(1) == F(1.0)} ${I(0) == F(0.0)} ${F(0.0) == F(-0.0)} ${I(0) == Nil0} ${L([I(1)]) == L([F(1.0)])} ${I(1) == I(1)}")
}
"#,
    );
    assert_eq!(out, ["false false true false false true"]);
}

/// In a struct, a tuple, a closure, a constant, nested patterns, an `Option`
/// and a `Result` that a function returns, and as a map's value.
#[test]
fn a_number_goes_wherever_a_value_goes() {
    let out = program(
        r#"
struct Two { a: N, b: N }
const fixed: Array[N] = [I(7), F(2.5), S("x"), Nil0, I(9223372036854775807)]
fn some(v: N) -> Option[N] = if v == Nil0 { None } else { Some(v) }
fn fine(v: N) -> Result[N, N] = match v {
  I(_) => Ok(v)
  _ => Err(v)
}
fn inner(v: N) -> Int = match v {
  O(Some(I(n))) => n
  O(Some(F(x))) if x > 1.0 => 100
  O(Some(O(Some(I(n))))) => n * 2
  I(3) => 33
  _ => -1
}
pub fn main() with Stdio {
  let t = Two { a: I(1), b: S("s" + 1.to_string()) }
  let u = Two { a: F(0.5), b: t.b }
  print(show(t.a) + show(t.b) + show(u.a) + show(u.b))
  print(show(L(fixed)))
  let (x, y) = (I(4), L([S("in" + 2.to_string()), I(5)]))
  let add = fn(v: N) { show(x) + show(y) + show(v) }
  print(add(F(1.5)) + add(S("z")))
  print("${some(I(2)).map(show)} ${some(Nil0).map(show)} ${some(S("q")).map(show)}")
  for v in [I(1), F(1.0)] {
    print(match fine(v) {
      Ok(a) => "ok " + show(a)
      Err(e) => "err " + show(e)
    })
  }
  print("${inner(O(Some(I(8))))} ${inner(O(Some(F(2.0))))} ${inner(O(Some(F(0.5))))} ${inner(O(Some(O(Some(I(21))))))} ${inner(I(3))} ${inner(O(None))}")
  var m: Map[String, N] = Map.new()
  m = m.insert("a", I(1)).insert("b", S("two")).insert("a", F(3.5))
  print("${m.get("a").map(show)} ${m.get("b").map(show)} ${m.get("c").map(show)}")
}
"#,
    );
    assert_eq!(
        out,
        [
            "i1ss1f0.5ss1",
            "[i7 f2.5 sx nil i9223372036854775807]",
            "i4[sin2 i5]f1.5i4[sin2 i5]sz",
            r#"Some("i2") None Some("sq")"#,
            "ok i1",
            "err f1.0",
            "8 100 -1 42 33 -1",
            r#"Some("f3.5") Some("stwo") None"#
        ]
    );
}

/// Arrays that hold numbers and objects side by side, changed while shared.
#[test]
fn a_shared_array_of_numbers_and_objects_is_copied_whole() {
    let out = program(
        r#"
pub fn main() with Stdio {
  var xs: Array[N] = []
  for i in 0..100 {
    xs = xs.push(if i % 3 == 0 { I(i) } else { if i % 3 == 1 { F(i.to_float()) } else { S("t" + i.to_string()) } })
  }
  let before = xs
  for i in 0..100 {
    xs = xs.set(i, if i % 2 == 0 { S("u" + i.to_string()) } else { I(i) })
  }
  print("${show(before.at(0))} ${show(before.at(1))} ${show(before.at(2))} ${show(before.at(98))}")
  print("${show(xs.at(0))} ${show(xs.at(1))} ${show(xs.at(98))} ${xs.len()} ${before.len()}")
}
"#,
    );
    assert_eq!(out, ["i0 f1.0 st2 st98", "su0 i1 su98 100 100"]);
}

#[test]
fn numbers_go_through_tasks_and_channels() {
    let out = program(
        r#"
fn job(v: N) -> N = match v {
  I(n) => F(n.to_float())
  F(x) => S("was ${x}")
  other => L([other, I(1)])
}
fn feed(c: Chan[N]) with Spawn {
  for i in 0..300 {
    let _ = c.send(if i % 2 == 0 { I(i) } else { S("n" + i.to_string()) })
  }
}
pub fn main() with Stdio, Spawn {
  for v in [I(2), F(0.5), S("k" + 1.to_string()), Nil0] {
    let t = spawn job(v)
    print(show(t.join().unwrap_or(Nil0)))
  }
  let c = chan(4)
  let f = spawn feed(c)
  var sum = 0
  for _ in 0..300 {
    sum = sum + (match c.recv().unwrap_or(Nil0) {
      I(n) => n
      S(s) => s.len()
      _ => 100000
    })
  }
  let _ = f.join()
  let left = chan(8)
  let _ = left.send(S("left" + 1.to_string()))
  let _ = left.send(I(3))
  print("${sum}")
}
"#,
    );
    // 0 + 2 + ... + 298, and "n1" to "n299".
    let want = 149 * 150 + 5 * 2 + 45 * 3 + 100 * 4;
    assert_eq!(
        out,
        [
            "f2.0",
            "swas 0.5",
            "[sk1 i1]",
            "[nil i1]",
            want.to_string().as_str()
        ]
    );
}

/// Numbers take no memory but their word, and what is beside them is freed.
#[test]
fn numbers_have_no_cells_and_nothing_leaks() {
    let src = format!(
        r#"{TYPES}
pub fn many(n: Int) -> Int {{
  var xs: Array[N] = []
  for i in 0..n {{ xs = xs.push(if i % 2 == 0 {{ I(i) }} else {{ F(0.5) }}) }}
  xs.len()
}}
fn turn(v: N) -> N = match v {{
  I(n) => if n % 3 == 0 {{ I(9223372036854775807 - n) }} else {{ S("a" + n.to_string()) }}
  F(x) => O(Some(F(x)))
  S(s) => L([S(s), I(s.len())])
  L(xs) => xs.at(0)
  O(o) => o.unwrap_or(Nil0)
  Nil0 => Nil0
}}
pub fn churn(n: Int) -> Int {{
  var sum = 0
  for i in 0..n {{
    var v = if i % 5 == 0 {{ F(1.5) }} else {{ I(i) }}
    for _ in 0..6 {{ v = turn(v) }}
    sum = sum + show(v).len() % 2
  }}
  sum - sum + 1
}}
"#
    );
    let wasm = wasm(&src);
    let (len, pages) = run_and_measure(&wasm, "many", 1_000_000);
    assert_eq!(len, 1_000_000);
    // 8 MB of words; a cell for each would be 24 MB more.
    assert!(pages * 65536 < 20_000_000, "{pages} pages");
    let (_, few) = run_and_measure(&wasm, "churn", 1_000);
    let (_, many) = run_and_measure(&wasm, "churn", 100_000);
    assert_eq!(few, many, "memory grows with the rounds");
}

/// Two such types in one program do not mix up their tags.
#[test]
fn two_types_held_in_words() {
    let out = lines(
        r#"
enum A { X(Int), Y(Float), Z(String) }
enum B { P(String), Q(Float), R, T(Int) }
fn a(v: A) -> B = match v {
  X(n) => T(n + 1)
  Y(x) => Q(x * 2.0)
  Z(s) => P(s + "!")
}
fn b(v: B) -> String = match v {
  P(s) => "P" + s
  Q(x) => "Q${x}"
  R => "R"
  T(n) => "T${n}"
}
pub fn main() with Stdio {
  print(b(a(X(1))) + b(a(Y(1.5))) + b(a(Z("z"))) + b(R))
}
"#,
    );
    assert_eq!(out, ["T2Q3.0Pz!R"]);
}

/// A value that holds one of its own type has a loop to let go of it, which
/// must see where a number ends the chain.
#[test]
fn a_chain_that_ends_in_a_number_is_freed() {
    let src = r#"
enum E { Lit(Int), Num(Float), Neg(E), Name(String) }
fn depth(e: E) -> Int {
  var at = e
  var n = 0
  var going = true
  while going {
    match at {
      Neg(x) => { n = n + 1; at = x }
      _ => going = false
    }
  }
  n
}
pub fn churn(n: Int) -> Int {
  var sum = 0
  for i in 0..n {
    var e = if i % 4 == 0 { Lit(i * 8) } else { if i % 4 == 1 { Num(0.5) } else { if i % 4 == 2 { Lit(9223372036854775807 - i) } else { Name("n" + i.to_string()) } } }
    for _ in 0..5 { e = Neg(e) }
    let kept = e
    sum = sum + depth(e) + depth(kept)
  }
  sum
}
// Longer than the stack could follow.
pub fn long(n: Int) -> Int {
  var e = Lit(1)
  for _ in 0..n { e = Neg(e) }
  depth(e)
}
"#;
    let wasm = wasm(src);
    let (sum, few) = run_and_measure(&wasm, "churn", 1_000);
    assert_eq!(sum, 10_000);
    let (_, many) = run_and_measure(&wasm, "churn", 50_000);
    assert_eq!(few, many, "memory grows with the rounds");
    assert_eq!(run_and_measure(&wasm, "long", 300_000).0, 300_000);
}

/// The size of the function named `name` of `wasm`.
fn size_of(wasm: &[u8], name: &str) -> u64 {
    let (mut imported, mut sizes, mut index) = (0, Vec::new(), None);
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            wasmparser::Payload::ImportSection(r) => {
                imported = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count();
            }
            wasmparser::Payload::CodeSectionEntry(body) => {
                sizes.push(body.range().end - body.range().start)
            }
            wasmparser::Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(names) = c.as_known() {
                    for part in names {
                        if let wasmparser::Name::Function(map) = part.unwrap() {
                            for n in map {
                                let n = n.unwrap();
                                if n.name == name {
                                    index = Some(n.index as usize);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    sizes[index.unwrap_or_else(|| panic!("no function {name}")) - imported]
}

/// An enum that is not held in a word costs the arrays of its program nothing.
#[test]
fn a_program_without_such_a_type_pays_nothing() {
    let src = |float: &str| {
        format!(
            r#"
enum N {{ I(Int), F({float}), S(String) }}
pub fn f(n: Int) -> Int {{
  var xs = [S("a" + n.to_string()), I(n)]
  let was = xs
  xs = xs.push(I(1))
  xs.len() + was.len()
}}
"#
        )
    };
    let (with, without) = (wasm(&src("Float")), wasm(&src("Bool")));
    assert!(size_of(&with, "ayu.array_own") > size_of(&without, "ayu.array_own"));
}

/// `ayu why` reads a recorded value from memory.
#[test]
fn ayu_why_shows_a_value_held_in_a_word() {
    let dir = std::env::temp_dir().join(format!("ayu-number-word-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (src, rec) = (dir.join("p.ayu"), dir.join("p.ayurec"));
    std::fs::write(
        &src,
        format!(
            "{TYPES}\npub fn main() with Stdio {{\n  let v = L([I(41), F(0.5), S(\"t\")])\n  print(show(v))\n}}\n"
        ),
    )
    .unwrap();
    let (src, rec) = (src.to_str().unwrap(), rec.to_str().unwrap());
    let (ok, out, err) = ayu_cli(&["run", src, &format!("--record={rec}")]);
    assert!(ok && out == "[i41 f0.5 st]\n", "{out}{err}");
    let line = std::fs::read_to_string(src)
        .unwrap()
        .lines()
        .position(|l| l.contains("let v ="))
        .unwrap()
        + 1;
    let (ok, why, err) = ayu_cli(&["why", rec, &format!("{src}:{line}"), "v"]);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ok, "{err}");
    assert!(why.contains("L([I(41), F(0.5), S(\"t\")])"), "{why}");
}

/// A value that is a string or an array has that object's count and no other,
/// so whoever holds the object beside the value is seen by a change.
#[test]
fn an_array_held_by_a_value_and_a_variable_is_copied_when_changed() {
    let out = program(
        r#"
fn more(v: N) -> N = match v {
  L(xs) => L(xs.push(I(xs.len())))
  S(s) => S(s + "+")
  other => other
}
pub fn main() with Stdio {
  var xs = [I(0)]
  let v = L(xs)
  xs = xs.push(S("x" + 1.to_string()))
  let w = more(v)
  let again = more(more(w))
  print("${show(v)} ${show(L(xs))} ${show(w)} ${show(again)}")
  let name = "n" + 1.to_string()
  let s = S(name)
  print("${show(more(s))} ${show(s)} ${name}")
  match v {
    L(ys) if ys.len() > 5 => print("no")
    L(ys) => print("${ys.push(I(9)).len()} ${show(v)}")
    _ => print("no")
  }
  match w {
    L(_) => print(show(w))
    _ => print("no")
  }
}
"#,
    );
    assert_eq!(
        out,
        [
            "[i0] [i0 sx1] [i0 i1] [i0 i1 i2 i3]",
            "sn1+ sn1 n1",
            "2 [i0]",
            "[i0 i1]"
        ]
    );
}

/// The tag of a variant of one object is in the word, for the first 64.
#[test]
fn an_enum_of_many_variants_keeps_them_apart() {
    let names: String = (0..70).map(|k| format!(", V{k}(String)")).collect();
    let arms: String = (0..70)
        .map(|k| format!("  V{k}(s) => \"{k}\" + s\n"))
        .collect();
    let made: String = (0..70)
        .map(|k| format!("V{k}(\"-\" + {k}.to_string()), "))
        .collect();
    let out = lines(&format!(
        "enum M {{ I(Int), F(Float){names} }}\nfn show(m: M) -> String = match m {{\n  I(n) => \"i${{n}}\"\n  F(x) => \"f${{x}}\"\n{arms}}}\npub fn main() with Stdio {{\n  let all = [{made}I(5), F(0.5)]\n  print(all.map(show).join(\" \"))\n}}\n"
    ));
    let want: Vec<String> = (0..70).map(|k| format!("{k}-{k}")).collect();
    assert_eq!(out, [want.join(" ") + " i5 f0.5"]);
}

/// Strings and arrays in values have no cells beside them.
#[test]
fn an_object_in_a_value_has_no_cell() {
    let src = format!(
        r#"{TYPES}
pub fn many(n: Int) -> Int {{
  let one = "a" + n.to_string()
  var xs: Array[N] = []
  for i in 0..n {{ xs = xs.push(if i % 2 == 0 {{ S(one) }} else {{ O(None) }}) }}
  xs.len()
}}
"#
    );
    let (len, pages) = run_and_measure(&wasm(&src), "many", 1_000_000);
    assert_eq!(len, 1_000_000);
    // 8 MB of words; a cell for each would be 24 MB more.
    assert!(pages * 65536 < 20_000_000, "{pages} pages");
}

/// A type with a variant of its own type has a cell for every object, also
/// where that variant is past those whose tags a word can hold: the loop that
/// drops such a chain reads each link as a cell. The text's length is the tag
/// of `Me`, so taken for a cell it would be one more link.
#[test]
fn a_variant_of_its_own_type_past_the_64th_is_found() {
    let names: String = (0..62).map(|k| format!(", V{k}")).collect();
    let src = format!(
        r#"
enum M {{ I(Int), F(Float), S(String){names}, Me(M) }}
fn made(n: Int) -> M = Me(S("xx\u{{0}}\u{{0}}\u{{0}}xxx".repeat(8) + (n % 10).to_string()))
fn size(m: M) -> Int = match m {{
  Me(x) => size(x)
  S(s) => s.len()
  _ => 0
}}
pub fn churn(n: Int) -> Int {{
  var sum = 0
  for i in 0..n {{ sum = sum + size(made(i)) }}
  sum
}}
"#
    );
    let wasm = wasm(&src);
    let (sum, few) = run_and_measure(&wasm, "churn", 1_000);
    assert_eq!(sum, 65_000);
    let (sum, many) = run_and_measure(&wasm, "churn", 100_000);
    assert_eq!(sum, 6_500_000);
    assert_eq!(few, many, "memory grows with the rounds");
}

/// A value of such a type whose field is a `Bool` or a `Char` literal is one
/// static object for all that are equal: they keep apart from each other and
/// from those made when the program runs, whatever is done with them, and no
/// memory is taken or lost for them.
#[test]
fn cells_that_are_always_the_same_are_made_once() {
    let types = r#"
enum V derives Eq { Nil0, I(Int), F(Float), B(Bool), C(Char), S(String), L(Array[V]) }
fn show(v: V) -> String = match v {
  Nil0 => "nil"
  I(n) => "i${n}"
  F(x) => "f${x}"
  B(b) => "b${b}"
  C(c) => "c${c}"
  S(s) => "s${s}"
  L(xs) => "[" + xs.map(show).join(" ") + "]"
}
// Made in the memory of the value taken apart, where nothing else holds it.
fn flip(v: V) -> V = match v {
  B(b) => if b { B(false) } else { B(true) }
  C(c) => if c == 'x' { C('y') } else { B(true) }
  S(s) => if s.len() > 2 { C('x') } else { B(s == "ab") }
  other => other
}
"#;
    assert_eq!(
        lines(&format!(
            r#"{types}
const fixed: Array[V] = [B(true), C('x'), B(false)]
fn is(b: Bool) -> V = B(b)
pub fn main() with Stdio, Spawn {{
  print(show(L([B(true), B(false), C('x'), C('y'), B(true), Nil0])))
  print(show(L(fixed.map(flip))))
  print("${{B(true) == is(true)}} ${{B(true) == is(false)}} ${{B(true) == B(false)}} ${{B(true) == C('x')}}")
  var kept = B(true)
  let both = [kept, kept]
  kept = flip(kept)
  print(show(kept) + " " + show(L(both)) + " " + show(flip(flip(S("abc")))))
  school {{
    let a = spawn show(L([B(true), B(false)]))
    let b = spawn show(flip(B(true)))
    print(a.join().unwrap_or("failed") + " " + b.join().unwrap_or("failed"))
  }}
}}
"#
        )),
        [
            "[btrue bfalse cx cy btrue nil]",
            "[bfalse cy btrue]",
            "true false false false",
            "bfalse [btrue btrue] cy",
            "[btrue bfalse] bfalse",
        ]
    );
    let wasm = wasm(&format!(
        r#"{types}
pub fn many(n: Int) -> Int {{
  var xs: Array[V] = []
  for i in 0..n {{ xs = xs.push(if i % 2 == 0 {{ B(true) }} else {{ C('x') }}) }}
  xs.len()
}}
pub fn churn(n: Int) -> Int {{
  var sum = 0
  for i in 0..n {{
    var v = if i % 3 == 0 {{ B(true) }} else if i % 3 == 1 {{ S("a" + i.to_string()) }} else {{ B(i % 2 == 0) }}
    for _ in 0..5 {{ v = flip(v) }}
    sum = sum + show(v).len() % 2
  }}
  sum - sum + 1
}}
"#
    ));
    let (len, pages) = run_and_measure(&wasm, "many", 1_000_000);
    assert_eq!(len, 1_000_000);
    // 8 MB of words; a cell for each would be 24 MB more.
    assert!(pages * 65536 < 20_000_000, "{pages} pages");
    let (_, few) = run_and_measure(&wasm, "churn", 1_000);
    let (_, many) = run_and_measure(&wasm, "churn", 100_000);
    assert_eq!(few, many, "memory grows with the rounds");
}

#[test]
fn computed_booleans_share_cells_without_repeating_the_condition() {
    let types = "enum V { I(Int), F(Float), B(Bool) }";
    let src = format!(
        r#"{types}
fn flag(i: Int) -> Bool with Stdio {{
  print("${{i}}")
  i == 1
}}
pub fn main() with Stdio {{
  for i in 0..2 {{
    match B(flag(i)) {{
      B(b) => print("${{b}}")
      _ => print("wrong tag")
    }}
  }}
}}
"#
    );
    assert_eq!(lines(&src), ["0", "false", "1", "true"]);
    let module = wasm(&format!(
        r#"{types}
pub fn many(n: Int) -> Int {{
  var xs: Array[V] = Array.with_capacity(n)
  for i in 0..n {{ xs = xs.push(B(i % 2 == 0)) }}
  var count = 0
  for v in xs {{
    match v {{
      B(b) => if b {{ count += 1 }}
      _ => return -1
    }}
  }}
  count
}}
"#
    ));
    let (count, pages) = run_and_measure(&module, "many", 1_000_000);
    assert_eq!(count, 500_000);
    // 8 MB of words. Individual cells would add 24 MB.
    assert!(pages * 65536 < 20_000_000, "{pages} pages");
}
