//! `g[i][j] = v` and `m.rows[i].n = v` change the row where it is when
//! nothing else holds it (`src/nested_writes.rs`): the row is taken out of
//! the array while its new value is worked out, where it would have a
//! reference more and be copied. A shared one is copied as before.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{run_and_measure, wasm, wasm_no_trace};

const SRC: &str = include_str!("data/nested_writes.ayu");

#[test]
fn a_nested_write_gives_what_a_copy_does() {
    let taken = wasm_no_trace(SRC);
    // As `ayu build` makes it: with trace points, and the same code within.
    let built = ayu::generate_with(
        &ayu::check(SRC).unwrap(),
        ayu::codegen::Options {
            trace: true,
            expand: true,
            ..Default::default()
        },
    );
    let runners = [
        Runner::new(&wasm(SRC)).unwrap(),
        Runner::new(&taken).unwrap(),
        Runner::new(&built).unwrap(),
    ];
    for name in ["alone", "shared", "others", "deep", "texts", "left"] {
        for n in [0, 1, 2, 5, 40] {
            let got = runners
                .each_ref()
                .map(|r| r.call(name, &[n], RunOptions::default()).unwrap().0);
            assert_eq!(got[0], got[1], "{name}({n})");
            assert_eq!(got[0], got[2], "{name}({n}), built");
        }
        for module in [&taken, &built] {
            let (_, small) = run_and_measure(module, name, 200);
            let (_, large) = run_and_measure(module, name, 20_000);
            assert_eq!(small, large, "{name}: memory grew with the rounds");
        }
    }
}

/// The two builds agree on what the shared cases are too: worked out here by
/// hand for a few rounds.
#[test]
fn what_is_shared_keeps_its_value() {
    let src = "pub fn f(i: Int) -> Int {\n  var g = [[1, 2], [3, 4]]\n  let before = g\n  let row = g[i]\n  g[i][0] = 9\n  g[i][1] = g[1 - i][1]\n  before[i][0] * 10000 + row[0] * 1000 + g[i][0] * 100 + g[i][1] * 10 + g[1 - i][0]\n}\n";
    assert_eq!(common::call(src, "f", &[0]), Some(11943));
    assert_eq!(common::call(src, "f", &[1]), Some(33921));
}

/// An index out of range fails with the message that `at` has, before the
/// new value is worked out.
#[test]
fn an_index_out_of_range_fails_as_at_does() {
    let src = "pub fn main() with Stdio {\n  var g = [[1]]\n  let i = g.len()\n  g[i][0] = {\n    print(\"no\")\n    1\n  }\n}\n";
    let err = common::run_err(src, "main", &[]);
    assert!(err.contains("0 <= index < len()"), "{err}");
}

#[test]
fn a_nested_write_makes_no_object() {
    let made = |line: &str| {
        let dir = std::env::temp_dir().join(format!("ayu-nested-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("main.ayu");
        let main = SRC.to_string()
            + &format!(
                "\npub fn main() with Stdio {{\n  var t = table()\n  var g = grid(0)\n  for i in 0..1000 {{\n    {line}\n  }}\n  print(total(t) + sum(g))\n}}\n"
            );
        std::fs::write(&file, main).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["run", "--counts"])
            .arg(&file)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        let _ = std::fs::remove_dir_all(&dir);
        let line = said.lines().find(|l| l.starts_with("counts:"));
        let line = line.expect(&said).to_string();
        line.split(" objects").next().unwrap().to_string()
    };
    let none = made("let _ = i");
    for line in [
        "g[i % 3][0] = i",
        "g = g.set(i % 3, g.at(i % 3).set(0, i))",
        "t.rows[i % 3].id = i",
        "t.rows[i % 3].tags[1] += i",
    ] {
        assert_eq!(made(line), none, "{line}");
    }
}
