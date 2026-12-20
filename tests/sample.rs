//! `ayu run --sample` (SPEC §12.7): which lines of Ayu a run's time goes to.

use std::path::PathBuf;
use std::process::{Command, Output};

struct Program {
    dir: PathBuf,
}

impl Program {
    fn new(name: &str, source: &str) -> Program {
        let dir = std::env::temp_dir().join(format!("ayu-sample-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ayu"), source).unwrap();
        Program { dir }
    }

    fn run(&self, flags: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_ayu"))
            .current_dir(&self.dir)
            .arg("run")
            .arg("main.ayu")
            .args(flags)
            .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
            .output()
            .unwrap()
    }

    /// The rows of the two tables: share, place, text.
    fn tables(&self) -> [Vec<(f64, String, String)>; 2] {
        let out = self.run(&["--sample"]);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{said}");
        let (first, second) = said
            .split_once("every line, the standard library's too")
            .unwrap_or_else(|| panic!("no tables in: {said}"));
        [first, second].map(|t| {
            let rows: Vec<_> = t
                .lines()
                .filter_map(|l| {
                    let (share, rest) = l.trim_start().split_once("%  ")?;
                    let (at, text) = rest.split_once("  ").unwrap_or((rest, ""));
                    Some((share.parse().ok()?, at.into(), text.trim().into()))
                })
                .collect();
            assert!(!rows.is_empty(), "{said}");
            rows
        })
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Two loops of the same shape, the second a hundred times as long.
const LOOPS: &str = r#"fn mix(x: Int, i: Int) -> Int = (x * 31 + i) % 1000003

fn short() -> Int {
  var x = 1
  for i in 0..2000000 {
    x = mix(x, i)
  }
  x
}

fn long() -> Int {
  var x = 1
  for i in 0..200000000 {
    x = (x * 31 + i) % 1000003
  }
  x
}

pub fn main() with Stdio {
  print("${short()} ${long()}")
}
"#;

#[test]
fn the_line_that_takes_the_time_is_first() {
    let p = Program::new("loops", LOOPS);
    let tables = p.tables();
    for rows in &tables {
        let (share, at, text) = &rows[0];
        assert!(
            at == "main.ayu:14" && text == "x = (x * 31 + i) % 1000003" || at == "main.ayu:13",
            "{rows:?}"
        );
        assert!(*share > 30.0, "{rows:?}");
    }
    let long: f64 = tables[0]
        .iter()
        .filter(|r| ["main.ayu:13", "main.ayu:14"].contains(&r.1.as_str()))
        .map(|r| r.0)
        .sum();
    assert!(long > 85.0, "{tables:?}");
    // Every stack starts in `main` and ends in a line.
    let folded = std::fs::read_to_string(p.dir.join("sample.folded")).unwrap();
    let hot = folded
        .lines()
        .max_by_key(|l| l.rsplit_once(' ').unwrap().1.parse::<usize>().unwrap())
        .unwrap();
    assert!(hot.starts_with("main;long;main.ayu:1"), "{folded}");
}

/// The program is the same, and what it prints, and its exit status.
#[test]
fn a_sampled_run_does_what_the_run_does() {
    let p = Program::new("same", LOOPS);
    let (plain, sampled) = (p.run(&[]), p.run(&["--sample=s.folded"]));
    assert_eq!(plain.stdout, sampled.stdout);
    assert!(p.dir.join("s.folded").exists());
    let p = Program::new(
        "fails",
        "pub fn main() -> Int {\n  var n = 0\n  for i in 0..100000000 { n = (n * 7 + i) % 1000003 }\n  let a = [1]\n  a.at(n + 1)\n}\n",
    );
    let (plain, sampled) = (p.run(&[]), p.run(&["--sample"]));
    assert_eq!(plain.status.code(), sampled.status.code());
    let said = String::from_utf8_lossy(&sampled.stderr);
    let why = String::from_utf8_lossy(&plain.stderr);
    assert!(said.contains(why.trim()), "{said}\n--- alone:\n{why}");
    assert!(said.contains("main.ayu:3"), "{said}");
}

/// The time of what the library does is the program's line's that asked for
/// it, and in the second table the library's own.
#[test]
fn a_call_of_the_library_counts_for_the_line_that_made_it() {
    let p = Program::new(
        "library",
        r#"pub fn main() with Stdio {
  let text = "a,b,c,d,e,f,g,h,i,j,k,l,m,n,o,p"
  var n = 0
  for _ in 0..1500000 {
    n = n + text.split(",").len()
  }
  print("${n}")
}
"#,
    );
    let [ours, all] = p.tables();
    assert_eq!(ours[0].1, "main.ayu:5", "{ours:?}");
    assert!(ours[0].0 > 90.0, "{ours:?}");
    let split = all.iter().find(|r| r.1.starts_with("<prelude>/"));
    let (_, at, text) = split.unwrap_or_else(|| panic!("{all:?}"));
    // The file and the line are the source's.
    let (file, line) = at["<prelude>/".len()..].split_once(':').unwrap();
    let source = std::fs::read_to_string(format!("src/prelude/{file}")).unwrap();
    let line = source.lines().nth(line.parse::<usize>().unwrap() - 1);
    let text = text.split("  [").next().unwrap();
    assert!(
        line.unwrap().trim().starts_with(text),
        "{at} {text} {line:?}"
    );
}

#[test]
fn every_thread_is_sampled() {
    let p = Program::new(
        "threads",
        r#"fn work(from: Int) -> Int {
  var x = from
  for i in 0..150000000 {
    x = (x * 31 + i) % 1000003
  }
  x
}

pub fn main() with Spawn, Stdio {
  let a = spawn work(1)
  let b = spawn work(2)
  print("${a.join()} ${b.join()}")
}
"#,
    );
    let [ours, _] = p.tables();
    let in_work: f64 = ours
        .iter()
        .filter(|r| ["main.ayu:3", "main.ayu:4"].contains(&r.1.as_str()))
        .map(|r| r.0)
        .sum();
    assert!(in_work > 85.0, "{ours:?}");
}

#[test]
fn what_would_be_measured_too_is_refused() {
    let p = Program::new("refused", "pub fn main() {}\n");
    for flag in ["--trace", "--profile", "--record"] {
        let out = p.run(&["--sample", flag]);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{flag}");
        assert!(said.contains("--sample measures"), "{said}");
    }
}

#[test]
fn a_run_too_short_to_sample_says_so() {
    let p = Program::new("short", "pub fn main() {}\n");
    let out = p.run(&["--sample"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("sample: "), "{said}");
}

/// A module has the marks only when asked for.
#[test]
fn no_other_build_has_the_marks() {
    let program = ayu::check(LOOPS).unwrap();
    let plain = ayu::generate(&program);
    assert!(ayu::lines::Lines::of_module(&plain).is_none());
    let options = ayu::codegen::Options {
        lines: true,
        ..Default::default()
    };
    let marked = ayu::generate_with(&program, options);
    assert!(ayu::lines::Lines::of_module(&marked).is_some());
}

/// Each line of the joined prelude is found in its file.
#[test]
fn prelude_lines_are_named_by_their_files() {
    let mut files = std::collections::HashMap::new();
    for (i, text) in ayu::PRELUDE.lines().enumerate() {
        let (name, line) = ayu::prelude_place(i + 1).unwrap();
        let source = files.entry(name).or_insert_with(|| {
            let text = std::fs::read_to_string(format!("src/prelude/{name}")).unwrap();
            text.lines().map(String::from).collect::<Vec<_>>()
        });
        // The blank line between two files is past the end of the first.
        let there = source.get(line - 1).map_or("", |l| l.as_str());
        assert_eq!(there, text, "{name}:{line}");
    }
    assert!(files.len() > 5);
}

/// The instructions of `src`'s functions that `pick` gives a name, each with
/// the function and its lines.
fn marked(
    src: &str,
    pick: impl Fn(&wasmparser::Operator<'_>) -> Option<&'static str>,
) -> Vec<(String, &'static str, Vec<ayu::lines::Line>)> {
    let program = ayu::check(src).unwrap_or_else(|e| panic!("{e}"));
    let options = ayu::codegen::Options {
        lines: true,
        trace: false,
        ..Default::default()
    };
    let wasm = ayu::generate_with(&program, options);
    let lines = ayu::lines::Lines::of_module(&wasm).unwrap();
    let (mut names, mut bodies, mut imports) = (Vec::new(), Vec::new(), 0);
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        match payload.unwrap() {
            wasmparser::Payload::ImportSection(r) => imports = r.count() as usize,
            wasmparser::Payload::CodeSectionEntry(b) => bodies.push(b),
            wasmparser::Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(r) = c.as_known() {
                    for sub in r {
                        if let wasmparser::Name::Function(map) = sub.unwrap() {
                            names.extend(map.into_iter().map(|n| {
                                let n = n.unwrap();
                                (n.index as usize, n.name.to_string())
                            }));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        let name = names.iter().find(|(n, _)| *n == i + imports);
        // The compiler's helpers have no lines, nor functions never called.
        let Some((_, name)) = name.filter(|(_, n)| !n.starts_with("ayu.")) else {
            continue;
        };
        for op in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            let (op, at) = op.unwrap();
            if let Some(what) = pick(&op) {
                found.push((name.clone(), what, lines.at(at as u32)));
            }
        }
    }
    assert!(!found.is_empty());
    found
}

/// A list built front to back, a function that returns without the cell, a
/// closure mapped over floats, contracts, and variables to free.
const SHAPES: &str = r#"fn up(n: Int) -> List[Int] =
  if n == 0 { Nil } else {
    Cons(
      n * 3 + 1,
      up(n - 1)
    )
  }

fn half(n: Int) -> Option[Int] =
  if n % 2 == 0 {
    Some(
      n / 2
    )
  } else {
    None
  }

fn scaled(xs: Array[Float], by: Float) -> Array[Float] =
  xs.map(fn(x: Float) -> Float {
    x * by
  })

fn kept(text: String) -> Int
  ensures result >= 0
{
  let parts = text.split(",")
  parts.len()
}

pub fn main() with Stdio {
  let n = match half(up(9).len()) { Some(h) => h, None => 0 }
  print("${n} ${scaled([1.5, 2.5, 3.5], 2.0).len()} ${kept("a,b")}")
}
"#;

#[test]
fn every_instruction_of_a_function_has_a_line() {
    for (name, _, lines) in marked(SHAPES, |op| match op {
        // The marks themselves, and what is before the first.
        wasmparser::Operator::Nop => None,
        _ => Some("any"),
    }) {
        // A function the compiler writes of its own has no line at all.
        if ["up", "half", "scaled", "kept", "main", "kept.body"].contains(&name.as_str()) {
            assert!(!lines.is_empty(), "{name}");
        }
    }
}

/// What is written around an argument is not the argument's: the cell of a
/// list built front to back is filled and linked at the constructor's line.
#[test]
fn what_follows_an_argument_is_not_on_its_line() {
    let stores = marked(SHAPES, |op| match op {
        wasmparser::Operator::I32Store { .. } => Some("store"),
        _ => None,
    });
    let of_up: Vec<u32> = stores
        .iter()
        .filter(|(f, _, _)| f == "up")
        .map(|(_, _, l)| l[0].line)
        .collect();
    assert!(!of_up.is_empty());
    assert!(!of_up.contains(&4), "{of_up:?}");
}

/// A closure's arithmetic, done two at a time in the prelude's `map`, is on
/// the closure's line.
#[test]
fn a_closure_in_a_vector_loop_keeps_its_line() {
    let muls = marked(SHAPES, |op| match op {
        wasmparser::Operator::F64x2Mul => Some("mul"),
        _ => None,
    });
    for (name, _, lines) in &muls {
        let l = lines[0];
        assert_eq!((l.file, l.line), (0, 19), "{name}");
    }
}
