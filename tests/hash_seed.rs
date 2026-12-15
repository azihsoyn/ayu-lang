//! The run's hash seed (SPEC §4, "The hash seed"): `hash_seed()` is the
//! prelude's, a module that reads it has the global `ayu_hash_seed` and one
//! that does not has none, and the host sets it to the same value in every
//! instance of a run: drawn once by `ayu run`, `AYU_DEBUG_HASH_SEED`'s, fixed
//! by the schedule seed under `ayu test`, and the recording's in a replay.
//!
//! Programs cannot read the seed, so these tests compile one whose function
//! `seed` is taken as the prelude's (`ayu::check_with_prelude_fns`), and
//! print what it returns.

use ayu::codegen::{self, DEFAULT_HASH_SEED, HASH_SEED_EXPORT};
use ayu::runtime::{RunOptions, TestOptions, run_tests_with, run_with, test_hash_seed};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// Prints the seed in `main` and in tasks, one after another (so that greent
/// reuses their instances) and at once.
const TASKS: &str = r#"
fn seed() -> Int = hash_seed()
fn task(i: Int) -> Int = seed() + i - i
pub fn main() with Stdio, Spawn {
  print(seed())
  var i = 0
  while i < 20 {
    let t = spawn task(i)
    print(t.join().unwrap_or(0))
    i = i + 1
  }
  let a = spawn task(1)
  let b = spawn task(2)
  print(a.join().unwrap_or(0))
  print(b.join().unwrap_or(0))
}
"#;

/// The module of `src`, whose `seed` may read the hash seed.
fn compile(src: &str, options: codegen::Options) -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Build, &["seed"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    ayu::generate_with(&typed, options)
}

/// What `main` printed, one line each.
fn printed(wasm: &[u8], options: RunOptions) -> Vec<String> {
    let (_, host) = run_with(wasm, "main", &[], options).unwrap_or_else(|e| panic!("{e:#}"));
    host.output.iter().map(|v| v.to_string()).collect()
}

/// The module's exported globals: (name, mutable, i64, initial value).
fn exported_globals(wasm: &[u8]) -> Vec<(String, bool, bool, Option<i64>)> {
    use wasmparser::{ExternalKind, Operator, Payload};
    let mut globals = Vec::new();
    let mut exports = Vec::new();
    let mut imported = 0;
    for p in wasmparser::Parser::new(0).parse_all(wasm) {
        match p.unwrap() {
            Payload::ImportSection(r) => {
                for i in r.into_imports() {
                    if matches!(i.unwrap().ty, wasmparser::TypeRef::Global(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::GlobalSection(r) => {
                for g in r {
                    let g = g.unwrap();
                    let init = match g.init_expr.get_operators_reader().read().unwrap() {
                        Operator::I64Const { value } => Some(value),
                        _ => None,
                    };
                    let i64 = g.ty.content_type == wasmparser::ValType::I64;
                    globals.push((g.ty.mutable, i64, init));
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.unwrap();
                    if e.kind == ExternalKind::Global {
                        exports.push((e.name.to_string(), e.index));
                    }
                }
            }
            _ => {}
        }
    }
    exports
        .into_iter()
        .map(|(name, i)| {
            let (mutable, i64, init) = globals[(i - imported) as usize];
            (name, mutable, i64, init)
        })
        .collect()
}

fn has_seed(wasm: &[u8]) -> bool {
    exported_globals(wasm)
        .iter()
        .any(|(name, ..)| name == HASH_SEED_EXPORT)
}

#[test]
fn hash_seed_is_the_preludes() {
    let e = ayu::check("pub fn main() -> Int = hash_seed()\n")
        .err()
        .unwrap();
    assert!(
        e.to_string().contains("'hash_seed' is the prelude's"),
        "{e}"
    );
    // Nor in a test, nor through a closure.
    let e = ayu::check_mode(
        "test \"t\" { let f = fn() -> Int { hash_seed() }\n assert(f() != 0) }\n",
        ayu::Mode::Test,
    )
    .err()
    .unwrap();
    assert!(
        e.to_string().contains("'hash_seed' is the prelude's"),
        "{e}"
    );
    // A program cannot have a function of its own by the name.
    let e = ayu::check("fn hash_seed() -> Int = 1\npub fn main() -> Int = hash_seed()\n")
        .err()
        .unwrap();
    assert!(e.to_string().contains("is a builtin function"), "{e}");
}

#[test]
fn a_module_that_does_not_read_the_seed_has_no_global() {
    // Not a program that does not reach it, nor one whose map only walks
    // (a `SortedMap` hashes nothing), nor a test build.
    for src in [
        "pub fn main() with Stdio { print(6 * 7) }\n",
        "pub fn main() with Stdio { print(SortedMap.new().insert(\"a\", 1).len()) }\n",
        "fn seed() -> Int = hash_seed()\npub fn main() with Stdio { print(1) }\n",
    ] {
        let wasm = compile(src, codegen::Options::default());
        assert!(!has_seed(&wasm), "{src}");
    }
    // A `Map` hashes its keys from the seed.
    let src = "pub fn main() with Stdio { print(Map.new().insert(\"a\", 1).len()) }\n";
    assert!(
        has_seed(&compile(src, codegen::Options::default())),
        "{src}"
    );
    // One that reads it has it: a mutable i64, not 0 by default, and no
    // import comes with it.
    let src = "fn seed() -> Int = hash_seed()\npub fn main() with Stdio { print(seed()) }\n";
    let wasm = compile(src, codegen::Options::default());
    let seed = exported_globals(&wasm)
        .into_iter()
        .find(|(name, ..)| name == HASH_SEED_EXPORT)
        .expect("the module has the seed");
    assert!(seed.1 && seed.2, "a mutable i64");
    assert_eq!(seed.3, Some(DEFAULT_HASH_SEED));
    assert_ne!(DEFAULT_HASH_SEED, 0);
    let plain = compile(
        "fn seed() -> Int = 7\npub fn main() with Stdio { print(seed()) }\n",
        codegen::Options::default(),
    );
    let imports = |wasm: &[u8]| -> Vec<String> {
        let mut out = Vec::new();
        for p in wasmparser::Parser::new(0).parse_all(wasm) {
            if let Ok(wasmparser::Payload::ImportSection(r)) = p {
                for i in r.into_imports() {
                    let i = i.unwrap();
                    out.push(format!("{}.{}", i.module, i.name));
                }
            }
        }
        out
    };
    assert_eq!(imports(&wasm), imports(&plain));
}

/// What a program computes with a `Map` is the same under every seed:
/// the seed only chooses where a key's entry is.
#[test]
fn a_maps_results_are_the_same_under_every_seed() {
    let src = std::fs::read_to_string("tests/data/maps.ayu").unwrap();
    let wasm = compile(&src, codegen::Options::default());
    assert!(has_seed(&wasm));
    let under = |seed: Option<u64>| {
        printed(
            &wasm,
            RunOptions {
                hash_seed: seed,
                ..RunOptions::default()
            },
        )
    };
    let first = under(None);
    assert_eq!(first.len(), 9);
    for seed in [
        0u64,
        1,
        2,
        u64::MAX,
        0x0123_4567_89ab_cdef,
        0x9e37_79b9_7f4a_7c15,
    ] {
        assert_eq!(under(Some(seed)), first, "seed {seed}");
    }
}

#[test]
fn a_module_left_alone_has_its_own_seed() {
    let wasm = compile(TASKS, codegen::Options::default());
    let lines = printed(
        &wasm,
        RunOptions {
            greent: true,
            ..RunOptions::default()
        },
    );
    assert_eq!(lines.len(), 23);
    assert!(
        lines.iter().all(|l| *l == DEFAULT_HASH_SEED.to_string()),
        "{lines:?}"
    );
}

#[test]
fn every_task_has_the_runs_seed_on_both_runtimes() {
    let wasm = compile(TASKS, codegen::Options::default());
    assert!(ayu::runtime::runs_on_greent(&wasm));
    for seed in [1u64, u64::MAX - 41, 0x0123_4567_89ab_cdef] {
        for greent in [true, false] {
            let lines = printed(
                &wasm,
                RunOptions {
                    greent,
                    hash_seed: Some(seed),
                    ..RunOptions::default()
                },
            );
            assert_eq!(lines.len(), 23);
            let want = (seed as i64).to_string();
            assert!(
                lines.iter().all(|l| *l == want),
                "greent {greent}, seed {seed}: {lines:?}"
            );
        }
    }
}

#[test]
fn ayu_test_fixes_the_seed_by_the_schedule_seed() {
    let src = r#"
fn seed() -> Int = hash_seed()
fn task() -> Int = seed()
test "alone" with Stdio { print(seed()) }
test "with tasks" with Stdio, Spawn {
  let t = spawn task()
  print(seed())
  print(t.join().unwrap_or(0))
}
"#;
    let typed = ayu::check_with_prelude_fns(src, ayu::Mode::Test, &["seed"]).unwrap();
    let wasm = ayu::generate_tests(&typed);
    let outputs = |seed: u64| -> Vec<Vec<String>> {
        let options = TestOptions {
            seed,
            ..TestOptions::default()
        };
        run_tests_with(&wasm, "", options)
            .into_iter()
            .map(|r| {
                assert!(r.failure.is_none(), "{:?}", r.failure);
                r.output.iter().map(|v| v.to_string()).collect()
            })
            .collect()
    };
    let first = outputs(1);
    // The same every time, and the same in every task.
    assert_eq!(first, outputs(1));
    let want = (test_hash_seed(1) as i64).to_string();
    assert_eq!(first, [vec![want.clone()], vec![want.clone(), want]]);
    // `--seed` decides it.
    let other = (test_hash_seed(5) as i64).to_string();
    assert_eq!(outputs(5)[0], [other]);
    assert_ne!(test_hash_seed(1), test_hash_seed(5));
    // The playground's scheduler derives the same (`testHashSeed` in ayu.js,
    // checked by site/playground/test.mjs).
    assert_eq!(test_hash_seed(1) as i64, 5272463233947570727);
    assert_eq!(test_hash_seed(5) as i64, 6303508680818792179);
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("ayu-seed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }
}

/// Runs `ayu` with `env`: (success, stdout, stderr).
fn ayu(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(args)
        .current_dir(dir)
        .env("AYU_NO_CACHE", "1")
        .env_remove(ayu::runtime::HASH_SEED_VAR)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The `hash-seed` line of a recording.
fn recorded_seed(recording: &Path) -> Option<String> {
    std::fs::read_to_string(recording)
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("hash-seed ").map(str::to_string))
}

#[test]
fn ayu_run_draws_a_seed_and_records_it() {
    let dir = Dir::new("run");
    std::fs::write(dir.path("p.ayu"), "pub fn main() with Stdio { print(1) }\n").unwrap();
    let run = |file: &str, env: &[(&str, &str)]| {
        let record = format!("--record={file}");
        let (ok, out, err) = ayu(&dir.0, &["run", &record, "p.ayu"], env);
        assert!(ok, "{out}\n{err}");
        (
            recorded_seed(&dir.path(file)).expect("a hash-seed line"),
            err,
        )
    };
    // Two runs, two seeds, and no warning.
    let (a, err) = run("a.ayurec", &[]);
    let (b, _) = run("b.ayurec", &[]);
    assert_ne!(a, b);
    assert!(!err.contains("AYU_DEBUG_HASH_SEED"), "{err}");
    // The variable fixes it, and says it is not for production.
    let (c, err) = run("c.ayurec", &[("AYU_DEBUG_HASH_SEED", "12345")]);
    assert_eq!(c, "12345");
    assert!(err.contains(ayu::runtime::HASH_SEED_WARNING), "{err}");
    let (d, _) = run("d.ayurec", &[("AYU_DEBUG_HASH_SEED", "-2")]);
    assert_eq!(d, (u64::MAX - 1).to_string());
    // A value that is not a 64-bit integer stops the run before it starts.
    for bad in ["", "seven", "18446744073709551616", "1.5"] {
        let (ok, out, err) = ayu(&dir.0, &["run", "p.ayu"], &[("AYU_DEBUG_HASH_SEED", bad)]);
        assert!(!ok, "{bad:?}: {out}");
        assert!(out.is_empty(), "{bad:?}: {out}");
        assert!(
            err.contains(&format!(
                "AYU_DEBUG_HASH_SEED is a 64-bit integer, not `{bad}`"
            )),
            "{err}"
        );
    }
    // A recording without the line, as one from before the seed was
    // recorded, still replays.
    let text = std::fs::read_to_string(dir.path("a.ayurec")).unwrap();
    let old: String = text
        .lines()
        .filter(|l| !l.starts_with("hash-seed "))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(dir.path("old.ayurec"), old).unwrap();
    let (ok, out, err) = ayu(&dir.0, &["replay", "old.ayurec"], &[]);
    assert!(ok, "{out}\n{err}");
    assert!(out.starts_with("1\n"), "{out}");
}

/// Records `main` of `wasm` (a module built with `record`) with `seed`.
fn record(wasm: &[u8], seed: Option<u64>, path: &Path) -> Vec<String> {
    let header = ayu::replay::Header {
        wasm: wasm.to_vec(),
        entry: "main".into(),
        args: Vec::new(),
        debug: false,
        hash_seed: seed,
    };
    let r = Arc::new(ayu::replay::Replay::record(path, &header).unwrap());
    let lines = printed(
        wasm,
        RunOptions {
            replay: Some(r.clone()),
            hash_seed: seed,
            ..RunOptions::default()
        },
    );
    r.finish();
    lines
}

#[test]
fn a_replay_has_the_recorded_seed() {
    let dir = Dir::new("replay");
    let wasm = compile(
        TASKS,
        codegen::Options {
            record: true,
            trace: true,
            ..codegen::Options::default()
        },
    );
    let seed = 0xfeed_beef_u64;
    let path = dir.path("r.ayurec");
    let lines = record(&wasm, Some(seed), &path);
    assert!(lines.iter().all(|l| *l == seed.to_string()), "{lines:?}");
    let (_, header) = ayu::replay::Replay::load(&path).unwrap();
    assert_eq!(header.hash_seed, Some(seed));
    // `ayu replay` sets it again, whatever this process would draw, and the
    // replay matches the recording.
    let (ok, out, err) = ayu(
        &dir.0,
        &["replay", "r.ayurec"],
        &[("AYU_DEBUG_HASH_SEED", "3")],
    );
    assert!(ok, "{out}\n{err}");
    assert!(err.contains("the run matched the recording"), "{err}");
    assert_eq!(
        out.lines().filter(|l| *l == seed.to_string()).count(),
        23,
        "{out}"
    );
    // A recording without a seed replays with the module's own.
    let path = dir.path("old.ayurec");
    let lines = record(&wasm, None, &path);
    assert_eq!(lines[0], DEFAULT_HASH_SEED.to_string());
    assert!(recorded_seed(&path).is_none());
    let (ok, out, err) = ayu(&dir.0, &["replay", "old.ayurec"], &[]);
    assert!(ok, "{out}\n{err}");
    assert!(err.contains("the run matched the recording"), "{err}");
}

/// An `impl Hash` gets the state as a `HashState`, which it can only pass
/// on: it cannot read it, so nothing a program computes depends on the seed
/// (spec audit #889).
#[test]
fn an_impl_hash_cannot_look_at_the_state() {
    for body in [
        "if state.0 % 2 == 0 { self.v.hash(state) } else { state }",
        "HashState(self.v)",
    ] {
        let src = format!(
            "struct K derives Eq, Ord {{ v: Int }}\nimpl Hash for K {{\n  fn hash(self, state: HashState) -> HashState = {body}\n}}\npub fn main() -> Int = Map.new().insert(K {{ v: 1 }}, 1).len()\n"
        );
        let e = ayu::check(&src).map(|_| ()).unwrap_err().to_string();
        assert!(
            e.contains("opaque") && e.contains("\"prelude\""),
            "{body}: {e}"
        );
    }
    let e = ayu::check(
        "struct K derives Eq, Ord { v: Int }\nimpl Hash for K {\n  fn hash(self, state: Int) -> Int = state\n}\n",
    )
    .map(|_| ())
    .unwrap_err()
    .to_string();
    assert!(
        e.contains("expected `fn hash(self, HashState) -> HashState`"),
        "{e}"
    );
}
