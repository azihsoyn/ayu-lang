//! What the compiler says each line still costs (SPEC §12.7), against what the
//! module does when it runs.

mod common;
use ayu::lines::{Lines, Remark};

const SRC: &str = r#"fn up(n: Int) -> List[Int] = if n == 0 { Nil } else { Cons(n, up(n - 1)) }

// The array given is the caller's too.
fn kept(xs: Array[Int], i: Int) -> Int {
  let ys = xs.set(i, 1)
  ys.len() + xs.len()
}

fn last(xs: Array[Int]) -> Array[Int] {
  let ys = xs.push(1)
  ys
}

struct Box {
  items: Array[Int]
  n: Int
}

fn grown(b: Box) -> Box {
  Box {
    items: b.items.push(b.n),
    n: b.n + 1,
  }
}

fn shared(b: Box) -> Int {
  let c = b.items.push(b.n)
  c.len() + b.items.len()
}

fn summed(xs: Array[Int]) -> Int {
  var sum = 0
  for i in 0..xs.len() {
    sum = sum + xs.at(i)
  }
  sum
}

enum Tree { Leaf, Node(Tree, Tree) }

fn both(n: Int, deep: Bool) -> Tree = if n == 0 { Leaf } else {
  Node(
    both(if deep { n - 1 } else { 0 }, deep),
    both(n - 1, false),
  )
}

fn size(t: Tree) -> Int = match t {
  Leaf => 1
  Node(a, b) => size(a) + size(b)
}

fn total(n: Int, acc: Int) -> Int = if n == 0 { acc } else { total(n - 1, acc + n) }

pub fn main() with Stdio {
  print("${size(both(3, true))} ${total(3, 0)}")
  let xs = up(5).to_array()
  print("${kept(xs, 2)} ${last(xs).len()} ${shared(grown(Box { items: up(3).to_array(), n: 4 }))} ${summed(up(9).to_array())}")
}
"#;

/// What the module of `src` says of the program's lines.
fn told(src: &str) -> Vec<(u32, String)> {
    let program = ayu::check(src).unwrap_or_else(|e| panic!("{e}"));
    let options = ayu::codegen::Options {
        lines: true,
        trace: false,
        ..Default::default()
    };
    let wasm = ayu::generate_with(&program, options);
    let lines = Lines::of_module(&wasm).unwrap();
    lines
        .remarks()
        .filter_map(|(at, r)| {
            let line = at.iter().find(|l| l.file == 0)?.line;
            let what = match r {
                Remark::Check(s) => format!("check {}", program.sites[s as usize - 1].text),
                Remark::Copy => "copy".into(),
                Remark::Loop => "loop".into(),
                Remark::Call(f, why) => format!("call {} {why:?}", program.funcs[f as usize].name),
            };
            Some((line, what))
        })
        .collect()
}

#[test]
fn each_line_says_what_it_still_costs() {
    let told = told(SRC);
    let of = |text: &str| -> Vec<&str> {
        let line = SRC.lines().position(|l| l.contains(text)).unwrap() as u32 + 1;
        told.iter()
            .filter(|(l, _)| *l == line)
            .map(|(_, w)| w.as_str())
            .collect()
    };
    assert_eq!(of("fn up("), ["loop"]);
    // Of two calls of itself, only the last is a jump. A tail call is one too.
    assert!(!of("both(if deep").contains(&"loop"));
    assert!(of("both(n - 1, false)").contains(&"loop"));
    assert!(!of("fn both(").contains(&"loop"));
    assert!(of("fn total(").contains(&"loop"));
    assert_eq!(of("xs.set(i, 1)"), ["check 0 <= index < len()", "copy"]);
    assert!(of("let ys = xs.push(1)").is_empty());
    assert_eq!(of("n: b.n + 1"), ["check +"]);
    // The loop that runs reads without a check; only the sum has one.
    assert_eq!(of("sum = sum + xs.at(i)"), ["check +"]);
}

/// Each function is given an array nobody else holds, and says how many
/// elements it copied: some exactly where the report says so, and none
/// elsewhere.
const COPIES: &str = r#"
struct Box {
  items: Array[Int]
  n: Int
}

fn made(n: Int) -> Array[Int] {
  var xs: Array[Int] = []
  var i = 0
  while i < n {
    xs = xs.push(i)
    i = i + 1
  }
  xs
}

fn set_kept(xs: Array[Int]) -> Int {
  let ys = xs.set(0, 1)
  ys.len() + xs.at(0)
}

fn set_last(xs: Array[Int]) -> Int {
  let ys = xs.set(0, 1)
  ys.len()
}

fn push_kept(xs: Array[Int]) -> Int {
  let ys = xs.push(1)
  ys.len() + xs.at(0)
}

fn field_moved(b: Box) -> Box = Box { items: b.items.push(b.n), n: b.n + 1 }

fn field_kept(b: Box) -> Int {
  let c = b.items.push(b.n)
  c.len() + b.items.at(0)
}

pub fn run_set_kept(n: Int) -> Int = set_kept(made(n))
pub fn run_set_last(n: Int) -> Int = set_last(made(n))
pub fn run_push_kept(n: Int) -> Int = push_kept(made(n))
pub fn run_field_moved(n: Int) -> Int = field_moved(Box { items: made(n), n: n }).items.len()
pub fn run_field_kept(n: Int) -> Int = field_kept(Box { items: made(n), n: n })
"#;

fn copied(wasm: &[u8], func: &str, n: i64) -> i64 {
    use common::wasmtime;
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<i64, i64>(&mut store, func)
        .unwrap();
    f.call(&mut store, n).unwrap();
    let global = instance.get_global(&mut store, ayu::codegen::COPIED_EXPORT);
    match global.expect("the count").get(&mut store) {
        wasmtime::Val::I32(n) => n as i64,
        wasmtime::Val::I64(n) => n,
        v => panic!("{v:?}"),
    }
}

#[test]
fn a_copy_is_told_where_one_is_made() {
    let program = ayu::check(COPIES).unwrap_or_else(|e| panic!("{e}"));
    let options = ayu::codegen::Options {
        lines: true,
        trace: false,
        count_copies: true,
        ..Default::default()
    };
    let wasm = ayu::generate_with(&program, options);
    let lines = Lines::of_module(&wasm).unwrap();
    let told: Vec<u32> = lines
        .remarks()
        .filter(|(at, r)| *r == Remark::Copy && at[0].file == 0)
        .map(|(at, _)| at[0].line)
        .collect();
    for name in [
        "set_kept",
        "set_last",
        "push_kept",
        "field_moved",
        "field_kept",
    ] {
        let start = COPIES
            .lines()
            .position(|l| l.starts_with(&format!("fn {name}(")))
            .unwrap()
            + 1;
        let end = start
            + COPIES
                .lines()
                .skip(start)
                .position(|l| l.is_empty())
                .unwrap();
        let says = told.iter().any(|l| (start..=end).contains(&(*l as usize)));
        let n = copied(&wasm, &format!("run_{name}"), 50);
        assert_eq!((name, says), (name, n > 0), "{n} elements copied");
    }
}

fn ayu(args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(args)
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8(said).unwrap())
}

/// The command prints each line with what it costs, and runs nothing.
#[test]
fn the_command_prints_the_programs_lines() {
    let dir = std::env::temp_dir().join(format!("ayu-costs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (file, plain) = (dir.join("main.ayu"), dir.join("plain.ayu"));
    std::fs::write(&file, SRC).unwrap();
    std::fs::write(&plain, "pub fn main() with Stdio { print(\"hi\") }\n").unwrap();
    let (file, plain) = (file.to_str().unwrap(), plain.to_str().unwrap());
    let (ok, said) = ayu(&["check", "--costs", file]);
    assert!(ok, "{said}");
    let want = "main.ayu:5  let ys = xs.set(i, 1)\n    checked each time: 0 <= index < len()\n      why: the index is 2, the array may be of any length: nothing before it says the index is below the length\n    copies the whole array: it is still used after\n";
    assert!(said.contains(want), "{said}");
    assert!(
        said.contains("    a loop: the last call of itself takes no stack\n"),
        "{said}"
    );
    assert!(!said.contains("<prelude>"), "{said}");
    let (ok, said) = ayu(&["check", "--costs", plain]);
    assert!(ok && said.starts_with("no line copies an array"), "{said}");
    let (ok, said) = ayu(&["check", "--costs", "--json", file]);
    assert!(
        !ok && said.contains("--costs is a report of its own"),
        "{said}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Under a check that the range analysis could not prove, what it found the
/// operands may be, which a condition before it would have to narrow.
const WHY: &str = r#"pub fn first(xs: Array[Int], i: Int) -> Int = xs.at(i)

pub fn get(xs: Array[Int], i: Int) -> Int = if i >= 0 { xs.at(i) } else { 0 }

pub fn twice(n: Int) -> Int = n * 2

pub fn small(n: Int) -> Int = if n < 100 { n * 3 } else { 0 }

pub fn half(n: Int, d: Int) -> Int = if d > 0 { n / d } else { n.shift_left(d) }

pub fn sum(xs: Array[Int]) -> Int {
  var s = 0
  for i in 0..xs.len() {
    s = s + xs.at(i)
  }
  s
}

pub fn neg(n: Int) -> Int = if n <= 0 { -n } else { 0 }

pub fn main() with Stdio {
  let xs = [1, 2, 3]
  print("${first(xs, 0)} ${get(xs, 1)} ${twice(2)} ${small(3)} ${half(4, 2)} ${sum(xs)} ${neg(-1)}")
}
"#;

#[test]
fn a_check_left_in_says_why() {
    let dir = std::env::temp_dir().join(format!("ayu-why-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, WHY).unwrap();
    let (ok, said) = ayu(&["check", "--costs", file.to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(ok, "{said}");
    for want in [
        "main.ayu:1  pub fn first(xs: Array[Int], i: Int) -> Int = xs.at(i)\n    checked each time: 0 <= index < len()\n      why: the index may be anything, the array may be of any length: nothing before it says the index is not negative\n",
        "      why: the index is at least 0, the array may be of any length: nothing before it says the index is below the length\n",
        "    checked each time: `*` may overflow\n      why: the left operand may be anything, the right is 2\n",
        "      why: the left operand is at most 99, the right is 3\n",
        // A positive divisor cannot be 0, nor give `MIN / -1`.
        "main.ayu:9  pub fn half(n: Int, d: Int) -> Int = if d > 0 { n / d } else { n.shift_left(d) }\n    checked each time: the shift may be outside 0 to 63\n      why: the amount is at most 0\n",
        "main.ayu:14  s = s + xs.at(i)\n    checked each time: `+` may overflow\n      why: the left operand may be anything, the right may be anything\n",
        "    checked each time: `-` may overflow\n      why: the operand is at most 0\n",
    ] {
        assert!(said.contains(want), "{want}\nnot in:\n{said}");
    }
    // The loop's read needs no check, and so has no why.
    assert_eq!(said.matches("why:").count(), 7, "{said}");
}

/// A call of a small function that is not written in place says why: here,
/// where the line is in as many calls written in place as there may be.
const DEEP: &str = r#"fn a(n: Int) -> Int = n + 1

fn b(n: Int) -> Int = a(n) + 1

fn c(n: Int) -> Int = b(n) + 1

fn d(n: Int) -> Int = c(n) + 1

pub fn e(n: Int) -> Int = d(n) + 1

pub fn main() with Stdio {
  print("${e(1)} ${b(2)}")
}
"#;

#[test]
fn a_call_not_written_in_place_says_why() {
    let told = told(DEEP);
    let calls: Vec<&(u32, String)> = told
        .iter()
        .filter(|(_, w)| w.starts_with("call "))
        .collect();
    // `b` written in `main` writes `a` in place; in `e`, four deep, it is a call.
    assert_eq!(calls, [&(3, "call a Deep".to_string())], "{told:?}");
    let dir = std::env::temp_dir().join(format!("ayu-deep-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, DEEP).unwrap();
    let (ok, said) = ayu(&["check", "--costs", file.to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(ok, "{said}");
    let want = "    calls 'a' without writing it in place where this line is 3 calls deep in others written in place, the most there are\n";
    assert!(said.contains(want), "{said}");
}
