//! `ayu run --counts` (SPEC §12.7): what each line of Ayu allocates.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Program {
    dir: PathBuf,
}

/// Objects, bytes and references, by `file:line`.
type Rows = HashMap<String, [u64; 3]>;

impl Program {
    fn new(name: &str, source: &str) -> Program {
        let dir = std::env::temp_dir().join(format!("ayu-counts-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ayu"), source).unwrap();
        Program { dir }
    }

    fn run(&self, flags: &[&str], runtime: Option<&str>) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ayu"));
        c.current_dir(&self.dir)
            .args(["run", "main.ayu"])
            .args(flags);
        c.env_remove("OTEL_EXPORTER_OTLP_ENDPOINT");
        if let Some(r) = runtime {
            c.env("AYU_RUNTIME", r);
        }
        c.output().unwrap()
    }

    /// What the run printed, the totals, and the two tables.
    fn counts(&self, runtime: Option<&str>) -> (String, [u64; 3], [Rows; 2]) {
        let out = self.run(&["--counts"], runtime);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{said}");
        let number = |t: &str| t.replace(',', "").parse::<u64>();
        let first = said.lines().find(|l| l.starts_with("counts: ")).unwrap();
        let all: Vec<u64> = first.split(' ').filter_map(|w| number(w).ok()).collect();
        let (own, every) = said
            .split_once("every line, the standard library's too")
            .unwrap_or((&said, ""));
        let rows = |t: &str| {
            let row = |l: &str| {
                let mut w = l.split_whitespace();
                let mut n = || number(w.next()?).ok();
                let c = [n()?, n()?, n()?];
                Some((w.next()?.to_string(), c))
            };
            t.lines().filter_map(row).collect::<Rows>()
        };
        let printed = String::from_utf8_lossy(&out.stdout).into_owned();
        (printed, all.try_into().unwrap(), [rows(own), rows(every)])
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const PAIRS: &str = r#"struct P { x: Int, y: Int }

fn pair(n: Int) -> P = P { x: n, y: n + 1 }

pub fn main() with Stdio {
  var all: Array[P] = []
  for i in 0..1000 {
    all = all.push(pair(i))
  }
  let names = all.map(fn(p: P) -> String { "${p.x}" })
  var kept: Array[String] = []
  for n in names {
    kept = kept.push(n)
  }
  print("${names.len()} ${kept.len()}")
}
"#;

#[test]
fn each_line_has_what_it_allocates() {
    let (printed, all, [own, every]) = Program::new("pairs", PAIRS).counts(None);
    assert_eq!(printed, "1000 1000\n");
    // A struct for each pair, of two words.
    assert_eq!(own["main.ayu:3"], [1000, 16000, 0]);
    assert_eq!(every["main.ayu:3"], [1000, 16000, 0]);
    // The strings, and the array that `map` makes in the prelude.
    assert_eq!(own["main.ayu:10"][0], 1001);
    assert_eq!(every["main.ayu:10"][0], 1000);
    let of_map: Vec<_> = every
        .iter()
        .filter(|(at, _)| at.starts_with("<prelude>"))
        .collect();
    assert_eq!(
        of_map.iter().map(|(_, c)| c[0]).sum::<u64>(),
        1,
        "{of_map:?}"
    );
    // Each string is held by both arrays.
    assert!(own["main.ayu:12"][2] >= 1000, "{own:?}");
    // Every object has a line in both tables.
    for rows in [&own, &every] {
        for k in 0..3 {
            assert_eq!(rows.values().map(|c| c[k]).sum::<u64>(), all[k], "{rows:?}");
        }
    }
}

/// Wrong at first: an object taken from the freed ones was not counted, as
/// the code that makes it does that itself, without a call.
#[test]
fn an_object_in_a_freed_ones_memory_is_counted() {
    let src = r#"struct P { x: Int, y: Int }

fn once(n: Int) -> List[P] {
  var xs: List[P] = Nil
  for i in 0..n {
    xs = Cons(P { x: i, y: i }, xs)
  }
  xs
}

pub fn main() with Stdio {
  var sum = 0
  for _ in 0..10 {
    sum = sum + once(1000).len()
  }
  print("${sum}")
}
"#;
    let (printed, _, [own, every]) = Program::new("freed", src).counts(None);
    assert_eq!(printed, "10000\n");
    // Ten times a struct of two words and a cell of a tag and two
    // addresses, the first beside the tag.
    for rows in [&own, &every] {
        assert_eq!(rows["main.ayu:6"], [20_000, 320_000, 0], "{rows:?}");
    }
}

#[test]
fn the_counts_are_the_same_in_every_run() {
    let p = Program::new("same", PAIRS);
    assert_eq!(p.counts(None), p.counts(None));
}

/// What the prelude allocates after it has called a closure is the line's
/// that called the prelude, not the closure's.
#[test]
fn a_closure_does_not_take_what_its_caller_allocates() {
    let p = Program::new(
        "closure",
        r#"fn seen(n: Int) -> Bool {
  "${n}".len() > 0
}

pub fn main() with Stdio {
  let some = Array.filled(1000, 7)
    .filter(seen)
  print("${some.len()}")
}
"#,
    );
    let (_, _, [own, _]) = p.counts(None);
    // The text of each number, and nothing of the array that `filter` grows.
    assert_eq!(own["main.ayu:2"][0], 1000, "{own:?}");
    // Those of `filled` and of `filter`, whatever line of the call has them.
    let arrays: u64 = [6, 7]
        .iter()
        .filter_map(|l| own.get(&format!("main.ayu:{l}")))
        .map(|c| c[0])
        .sum();
    assert!(arrays >= 3, "{own:?}");
}

#[test]
fn every_task_is_counted() {
    let p = Program::new(
        "tasks",
        r#"fn texts(n: Int) -> Int {
  var all: Array[String] = []
  for i in 0..n {
    all = all.push("number ${i}")
  }
  all.len()
}

pub fn main() with Stdio, Spawn {
  let a = spawn texts(1000)
  let b = spawn texts(500)
  print("${a.join().unwrap_or(0) + b.join().unwrap_or(0)}")
}
"#,
    );
    for runtime in [None, Some("threads")] {
        let (printed, _, [own, every]) = p.counts(runtime);
        assert_eq!(printed, "1500\n");
        assert!(own["main.ayu:4"][0] >= 1500, "{runtime:?}: {own:?}");
        assert!(every["main.ayu:4"][0] >= 1500, "{runtime:?}: {every:?}");
    }
}

/// Wrong at first: the import that counts was added to a section that such a
/// module does not have.
#[test]
fn a_program_that_imports_nothing_is_counted() {
    let p = Program::new(
        "pure",
        "pub fn main() -> Int = [1, 2, 3].map(fn(x: Int) -> Int { x }).len()\n",
    );
    let out = p.run(&["--counts"], None);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.starts_with("counts: "), "{said}");
    assert_eq!(out.status.code(), Some(3), "{said}");
}

#[test]
fn a_run_that_fails_is_counted_up_to_there() {
    let p = Program::new(
        "fails",
        r#"pub fn main() with Stdio {
  var all: Array[String] = []
  for i in 0..100 {
    all = all.push("${i}")
  }
  print(all.at(100))
}
"#,
    );
    let out = p.run(&["--counts"], None);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(said.contains("main.ayu:4"), "{said}");
}

#[test]
fn it_is_refused_with_what_would_change_the_module() {
    let p = Program::new("refused", PAIRS);
    for other in ["--sample", "--trace", "--profile", "--record"] {
        let out = p.run(&["--counts", other], None);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(
            said.contains("--counts runs a module of its own"),
            "{other}: {said}"
        );
    }
}

/// Memory not used again because the old value was shared is counted for
/// the line that last added a reference to that value: here the call that
/// passes `e` on and reads it after, not the line that builds the new
/// struct. A value nothing else holds is built in place, and is in neither
/// table.
#[test]
fn a_shared_value_is_counted_for_the_line_that_kept_it() {
    let p = Program::new(
        "kept",
        r#"struct E {
  id: Int
  name: String
  kind: Int
}

fn with_kind(e: E, kind: Int) -> E = E { id: e.id, name: e.name, kind: kind }

fn both(e: E) -> Int {
  let other = with_kind(e, 1)
  other.kind + e.id
}

fn alone(e: E) -> Int = with_kind(e, 2).kind

pub fn main() with Stdio {
  var total = 0
  for i in 0..1000 {
    total = total + both(E { id: i, name: "n${i}", kind: 0 })
    total = total + alone(E { id: i, name: "m${i}", kind: 0 })
  }
  print("${total}")
}
"#,
    );
    let out = p.run(&["--counts"], None);
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "502500\n");
    let (_, misses) = said
        .split_once("where an old value's memory was not used again, each line by itself:")
        .expect(&said);
    let (misses, kept) = misses
        .split_once("the shared ones, by the line that last added a reference to the old value:")
        .expect(&said);
    let words = |t: &str| -> Vec<String> {
        t.lines()
            .map(|l| l.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
            .collect()
    };
    // Shared 1,000 times at the line that builds the struct, never given away.
    assert_eq!(words(misses)[2], "1,000 0 main.ayu:7", "{said}");
    // All of them kept by the call in `both`.
    assert_eq!(
        words(kept)[1..],
        ["1,000 main.ayu:7, the", "1,000 main.ayu:10"],
        "{said}"
    );
}

/// A function that reads the parts of a shared value adds a reference to
/// each, since the value keeps them too. Those are of the line that shared
/// the value at the top: here `let u = walk(t)`, which reads `t` after, and
/// not `walk`'s own line, which only read `t.left` out of what it was given.
#[test]
fn a_part_of_a_shared_value_is_counted_for_the_line_that_kept_the_whole() {
    let p = Program::new(
        "through",
        r#"struct Leaf {
  n: Int
  name: String
}

struct Node {
  left: Leaf
  right: Leaf
  tag: Int
}

fn bump(l: Leaf) -> Leaf = Leaf { n: l.n + 1, name: l.name }

fn walk(t: Node) -> Node = Node { left: bump(t.left), right: bump(t.right), tag: t.tag }

fn both(t: Node) -> Int {
  let u = walk(t)
  u.left.n + t.tag
}

fn alone(t: Node) -> Int = walk(t).right.n

pub fn main() with Stdio {
  var total = 0
  for i in 0..1000 {
    total = total + both(Node { left: Leaf { n: i, name: "l${i}" }, right: Leaf { n: i, name: "r${i}" }, tag: 1 })
    total = total + alone(Node { left: Leaf { n: i, name: "a${i}" }, right: Leaf { n: i, name: "b${i}" }, tag: 2 })
  }
  print("${total}")
}
"#,
    );
    let out = p.run(&["--counts"], None);
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "1002000\n");
    let (_, kept) = said
        .split_once("the shared ones, by the line that last added a reference to the old value:")
        .expect(&said);
    let rows: Vec<String> = kept
        .lines()
        .map(|l| l.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        rows[1..],
        [
            // The two leaves of each tree `both` keeps, and the tree.
            "2,000 main.ayu:12,",
            "2,000 main.ayu:17",
            "1,000 main.ayu:14,",
            "1,000 main.ayu:17"
        ],
        "{said}"
    );
}
