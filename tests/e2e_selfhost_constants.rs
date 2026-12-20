//! What a program has from its start, in modules of the compiler written in
//! Ayu: the arrays, structs and constructors that its constants are, and the
//! tables that a `match` of constants is read from.
mod common;
use common::*;

const PROGRAM: &str = r#"
enum Shade { Plain, Tone(Int, String) }
enum Held { Whole(Int), Part(Float), Told(Bool), Letter(Char) }
struct Point { x: Int, y: Float }
const base: Int = 6 * 7 - 2
const names: Array[String] = ["ay", "u", "ayu"]
const marks: Array[Bool] = [true, false, !false]
const points: Array[Point] = [Point { x: base, y: -0.5 }, Point { x: -base, y: 2.25 }]
const shade: Shade = Tone(base + 1, "deep")
const pair: (Int, Array[Int]) = (3, [base, -1, 9223372036854775807])
const grid: Array[Array[Int]] = [[1, 2], [], [3]]

fn days(m: Int) -> Int = match m { 4 => 30, 6 => 30, 9 => 30, 11 => 30, 2 => 28, _ => 31 }
fn weight(c: Char) -> Float = match c { 'a' => 1.5, 'b' => -2.0, 'c' => 0.0, 'd' => 4.0, _ => -0.0 }
fn vowel(c: Char) -> Bool = match c { 'a' => true, 'e' => true, 'i' => true, 'o' => true, 'a' => false, _ => false }
fn far(n: Int) -> Int = match n { -3 => -30, -2 => 5, -1 => 6, 0 => 7, _ => n * 2 }
fn told(b: Bool) -> Held = if b { Told(true) } else { Letter('x') }
fn made(b: Bool) -> Held = Told(b)
fn held(h: Held) -> String = match h { Whole(n) => "${n}", Part(x) => "${x}", Told(b) => "${b}", Letter(c) => "${c}" }
fn shown(s: Shade) -> String = match s { Plain => "plain", Tone(n, t) => "${t} ${n}" }

pub fn main() with Stdio {
  var out: Array[String] = []
  for m in -2..14 { out = out.push("${days(m)} ${far(m)}") }
  print(out.join(","))
  print("${weight('a')} ${weight('b')} ${weight('c')} ${weight('z')} ${vowel('a')} ${vowel('e')} ${vowel('z')} ${days(9223372036854775807)} ${far(-4000000000)}")
  var mine = names
  mine = mine.push("more").set(0, "new")
  print("${names.join(" ")} / ${mine.join(" ")} ${marks.len()} ${marks.at(2)}")
  for p in points { print("${p.x} ${p.y}") }
  print("${shown(shade)} ${pair.0} ${pair.1.at(2)} ${grid.map(fn(g: Array[Int]) -> Int { g.len() })}")
  print([told(true), told(false), made(true), made(false), told(true), Whole(1), Part(0.5)].map(held).join(" "))
}
"#;

#[test]
fn constants_and_tables_are_what_they_say() {
    let ours = run(&by_selfhost("constants", PROGRAM), "main", &[], false);
    assert_eq!(
        ours.unwrap().1.output,
        run(&wasm_no_trace(PROGRAM), "main", &[], false)
            .unwrap()
            .1
            .output
    );
}

/// Reading a constant or such a `match` calls nothing, so it makes nothing.
#[test]
fn reading_them_makes_nothing() {
    let wasm = by_selfhost("constants-calls", PROGRAM);
    for f in [
        "names", "points", "shade", "pair", "grid", "days", "weight", "told",
    ] {
        assert_eq!(calls_of_all(&wasm, f), Some(0), "{f}");
    }
    // (A cell whose field is not known has to be made.)
    assert!(calls_of_all(&wasm, "made") > Some(0));
}

/// How many calls the function of this name has, if the module has it.
fn calls_of_all(wasm: &[u8], name: &str) -> Option<usize> {
    use wasmparser::{KnownCustom, Name, Operator, Payload, TypeRef};
    let (mut imported, mut at, mut calls) = (0, None, Vec::new());
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                let functions = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, TypeRef::Func(_)));
                imported = functions.count();
            }
            Payload::CodeSectionEntry(body) => calls.push(
                body.get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .filter(|op| matches!(op, Ok(Operator::Call { .. })))
                    .count(),
            ),
            Payload::CustomSection(c) => {
                if let KnownCustom::Name(reader) = c.as_known() {
                    for sub in reader {
                        if let Ok(Name::Function(map)) = sub {
                            for n in map.into_iter().map(|n| n.unwrap()) {
                                if n.name == name {
                                    at = Some(n.index as usize);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Some(calls[at? - imported])
}
