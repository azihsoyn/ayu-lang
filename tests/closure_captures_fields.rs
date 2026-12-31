//! A closure captures the fields it reads of a variable, where it reads
//! nothing else of it (`perceus::capture_fields`): `fn(x) { x + b.k }` takes
//! `b.k` with it. Holding all of `b` kept `b.xs` shared for as long as the
//! closure lived, so `b.xs.set(...)` copied the array beside it.
//!
//! What a program prints is the same: the closure still has the value the
//! field had when it was made, and a variable that is also used whole, or
//! matched on, is captured whole.
use std::process::Command;

/// What `ayu run --counts` of `src` prints, and its line of counts.
fn run(name: &str, src: &str) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("ayu-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", "--counts"])
        .arg(&file)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    let counts = said
        .lines()
        .find(|l| l.starts_with("counts:"))
        .unwrap_or_default()
        .to_string();
    let _ = std::fs::remove_dir_all(&dir);
    (String::from_utf8_lossy(&out.stdout).into_owned(), counts)
}

const APART: &str = r#"
struct Box { k: Int, xs: Array[Int] }

fn changed(b: Box) -> Array[Int] {
  let add = fn(x: Int) -> Int { x + b.k }
  let ys = b.xs.set(0, 7)
  ys.set(1, add(1))
}

pub fn main() with Stdio {
  var n = 0
  for i in 0..1000 {
    n = n + changed(Box { k: i, xs: Array.filled(100, i) }).at(1)
  }
  print(n)
}
"#;

/// The box, its array and the closure of each round: no copy of the array.
#[test]
fn the_other_fields_are_changed_in_place() {
    let (printed, counts) = run("capture-apart", APART);
    assert_eq!(printed, "500500\n");
    assert!(counts.contains(" 3,000 objects allocated"), "{counts}");
}

const SAME: &str = r#"
struct Inner { name: String, tags: Array[String] }
struct Outer { id: Int, inner: Inner, pair: (Int, String), note: Option[String] }

fn made(id: Int) -> Outer =
  Outer { id: id, inner: Inner { name: "n${id}", tags: ["a${id}", "b"] }, pair: (id * 2, "p${id}"), note: Some("t${id}") }

// A field of a field, beside the field that holds it.
fn both(o: Outer) -> fn() -> String = fn() -> String { o.inner.name + "/" + o.inner.tags.at(0) }

fn nested(o: Outer) -> fn(Int) -> Int = fn(x: Int) -> Int {
  let inside = fn(y: Int) -> Int { y + o.id + o.pair.0 }
  inside(x) + inside(1)
}

fn whole(o: Outer) -> fn() -> Int = fn() -> Int { id_of(o) + o.id }

fn id_of(o: Outer) -> Int = o.id * 100

fn matched(o: Outer) -> fn() -> String = fn() -> String {
  match o.note {
    Some(t) => t + o.pair.1
    None => "none"
  }
}

fn many(o: Outer) -> fn() -> String = fn() -> String {
  "${o.id} ${o.inner.name} ${o.inner.tags.len()} ${o.pair.1} ${o.note.is_some()}"
}

// The closure has the field as it was; the variable goes on.
fn kept(start: Outer) -> String {
  let was = fn() -> String { start.inner.tags.at(0) }
  let tags = start.inner.tags.set(0, "new")
  was() + tags.at(0) + start.inner.tags.at(0)
}

fn all_of(fs: Array[fn() -> String]) -> String = fs.fold("", fn(s: String, f: fn() -> String) -> String { s + f() + ";" })

pub fn main() with Stdio {
  print(all_of([1, 2].map(fn(i: Int) -> fn() -> String { both(made(i)) })))
  print("${nested(made(5))(10)} ${whole(made(3))()}")
  print(matched(made(4))() + " " + many(made(6))())
  print(kept(made(7)))
}
"#;

#[test]
fn a_closure_reads_what_it_read_before() {
    let (printed, _) = run("capture-same", SAME);
    assert_eq!(
        printed,
        "n1/a1;n2/a2;\n41 303\nt4p4 6 n6 2 p6 true\na7newa7\n"
    );
}
