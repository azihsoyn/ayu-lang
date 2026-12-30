//! The cases of a test (SPEC §12.2): `each case { ... run case(v) ... }`
//! followed by `case "name" (b: T) { ... }`.
//!
//! The compiler makes, for case `j` of the `i`th test with cases:
//! - `case:<i>:<j>`, which runs `each case` as written, and which the runner
//!   calls, once per run of the case;
//! - `body:<i>:<j>`, the case itself, a function of no parameters: the
//!   value of `run case(v)` is in module globals while it runs;
//! - a line `<i>\t<j>\t<test>\t<case>\t<takes value>\t<has for>` in the
//!   `ayu:cases` custom section.
//!
//! `run case(v)` stores the value and calls the import `ayu:test`
//! `run_case(j, cell, input)` (the last two are 0). It calls the body; if the body fails, it records why and returns all the
//! same, so that what follows `run case` (the teardown) runs, in the same
//! instance with its locals as they were. `case_failed()` tells the
//! teardown. The values are borrowed: `each case` owns them and drops them
//! after.
//!
//! The `Test` capability's other helpers are `ayu:test` imports too.
//! `set_env` and `start_at` change what this run sees: its variables, and
//! its virtual clock. `id` names something unique to the run.
//! `once_begin` / `once_end` run a piece of setup once in the whole
//! `ayu test`.

use super::Host;
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use wasmtime::{Caller, Linker, Val};

/// The import module of `run case` and the `Test` capability's helpers.
pub const MODULE: &str = crate::codegen::CASES_MODULE;

/// The custom section that lists the cases.
pub const SECTION: &str = crate::codegen::CASES_SECTION;

/// What a test's run has at most after its body ran out of work: enough
/// for a teardown, which drops a database or closes a file.
const TEARDOWN_WORK: u64 = 100_000_000;

/// One case, as the `ayu:cases` section lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    /// The test's place among the tests with cases.
    pub test: u32,
    /// The case's place in its test.
    pub case: u32,
    pub test_name: String,
    pub case_name: String,
}

impl Case {
    /// The export the runner calls for a run of this case.
    pub fn export(&self) -> String {
        format!("case:{}:{}", self.test, self.case)
    }

    /// What `ayu test` calls it, and what its filter matches: `test / case`.
    pub fn path(&self) -> String {
        format!("{} / {}", self.test_name, self.case_name)
    }
}

/// The cases of a module, in source order.
pub fn cases(wasm: &[u8]) -> Vec<Case> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(wasmparser::Payload::CustomSection(c)) = payload else {
            continue;
        };
        if c.name() != SECTION {
            continue;
        }
        return String::from_utf8_lossy(c.data())
            .lines()
            .filter_map(|line| {
                let mut f = line.split('\t');
                Some(Case {
                    test: f.next()?.parse().ok()?,
                    case: f.next()?.parse().ok()?,
                    test_name: f.next()?.to_string(),
                    case_name: f.next()?.to_string(),
                })
            })
            .collect();
    }
    Vec::new()
}

/// What a run of a case has done so far.
#[derive(Debug, Default)]
pub struct Run {
    /// The module, for the sites a failure names.
    pub wasm: std::sync::Arc<[u8]>,
    /// The test's place among the tests with cases: the `i` of `body:i:j`.
    pub test: u32,
    /// `run case` was reached.
    pub reached: bool,
    /// Why the body failed, if it did.
    pub failure: Option<String>,
}

pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            MODULE,
            "run_case",
            |mut caller: Caller<'_, Host>, j: i32, cell: i32, input: i32| -> wasmtime::Result<()> {
                run_case(&mut caller, j, cell, input)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(MODULE, "case_failed", |caller: Caller<'_, Host>| {
            i32::from(
                caller
                    .data()
                    .case
                    .as_ref()
                    .is_some_and(|c| c.failure.is_some()),
            )
        })
        .map_err(e)?;
    linker
        .func_wrap(
            MODULE,
            "set_env",
            |mut caller: Caller<'_, Host>, name: i32, value: i32| -> wasmtime::Result<i64> {
                let name = super::memory::string_arg(&mut caller, name);
                let value = super::memory::string_arg(&mut caller, value);
                let run = test_run(&caller)?;
                run.env
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((name, value));
                Ok(0)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            MODULE,
            "start_at",
            |mut caller: Caller<'_, Host>, ns: i64| -> wasmtime::Result<i64> {
                let run = test_run(&caller)?;
                // The clock reads the epoch plus what sleeps moved it: from
                // here on it reads `ns` plus what sleeps move it.
                let moved = super::sys::virtual_offset(&mut caller).unwrap_or(0);
                run.epoch.store(ns.saturating_sub(moved), Ordering::SeqCst);
                Ok(0)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            MODULE,
            "id",
            |mut caller: Caller<'_, Host>| -> wasmtime::Result<i64> {
                test_run(&caller)?;
                let n = IDS.fetch_add(1, Ordering::Relaxed);
                let id = format!("t{}_{n}", std::process::id());
                let len = id.len() as i64;
                caller.data_mut().pending = id.into_bytes();
                Ok(len)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            MODULE,
            "once_begin",
            |mut caller: Caller<'_, Host>, key: i32| -> wasmtime::Result<i32> {
                test_run(&caller)?;
                let key = super::memory::string_arg(&mut caller, key);
                if caller.data().once_held.contains(&key) {
                    return Err(wasmtime::Error::msg(format!(
                        "test_once(\"{key}\") was called again inside itself"
                    )));
                }
                let (keys, cond) = &*ONCE;
                let mut keys = keys.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    match keys.get(&key) {
                        Some(true) => return Ok(0),
                        // Another run is doing it: wait for it to end.
                        Some(false) => keys = cond.wait(keys).unwrap_or_else(|e| e.into_inner()),
                        None => {
                            keys.insert(key.clone(), false);
                            drop(keys);
                            caller.data_mut().once_held.push(key);
                            return Ok(1);
                        }
                    }
                }
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            MODULE,
            "once_end",
            |mut caller: Caller<'_, Host>, key: i32| -> wasmtime::Result<i64> {
                let key = super::memory::string_arg(&mut caller, key);
                caller.data_mut().once_held.retain(|k| *k != key);
                let (keys, cond) = &*ONCE;
                keys.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key, true);
                cond.notify_all();
                Ok(0)
            },
        )
        .map_err(e)?;
    super::memory::link_take(linker, MODULE)
}

/// What a test's run changed of what it sees, shared by its threads.
#[derive(Debug)]
pub struct TestRun {
    /// Where the virtual clock started: `VIRTUAL_EPOCH_NS`, or what
    /// `start_at` made it.
    epoch: AtomicI64,
    /// Variables over the process's, from `set_env`, in the order set.
    env: Mutex<Vec<(String, String)>>,
    /// The `localStorage` of the test's page (`browser.local_storage`).
    pub(super) storage: Mutex<super::dom::Storage>,
}

impl Default for TestRun {
    fn default() -> Self {
        TestRun {
            epoch: AtomicI64::new(super::VIRTUAL_EPOCH_NS),
            env: Mutex::default(),
            storage: Mutex::default(),
        }
    }
}

impl TestRun {
    /// Where the run's virtual clock started, in nanoseconds since 1970.
    pub(super) fn epoch(&self) -> i64 {
        self.epoch.load(Ordering::SeqCst)
    }

    /// The variable `name`, if the run set it.
    pub(super) fn var(&self, name: &str) -> Option<String> {
        let env = self.env.lock().unwrap_or_else(|e| e.into_inner());
        env.iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    }

    /// The variables the run set, the last value of each name.
    pub(super) fn vars(&self) -> Vec<(String, String)> {
        let env = self.env.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<(String, String)> = Vec::new();
        for (k, v) in env.iter() {
            match out.iter_mut().find(|(n, _)| n == k) {
                Some(slot) => slot.1 = v.clone(),
                None => out.push((k.clone(), v.clone())),
            }
        }
        out
    }
}

/// What `id` counts: its names are unique in the process, and fit for a
/// database's name (lowercase letters, digits and `_`).
static IDS: AtomicU64 = AtomicU64::new(0);

/// What `once_begin` knows of each key: being run (`false`), or done.
static ONCE: LazyLock<(Mutex<HashMap<String, bool>>, Condvar)> = LazyLock::new(Default::default);

/// Forgets the keys a run began and did not end (it failed in between), so
/// that the next run to ask runs them.
pub(super) fn release(host: &mut Host) {
    if host.once_held.is_empty() {
        return;
    }
    let (keys, cond) = &*ONCE;
    let mut keys = keys.lock().unwrap_or_else(|e| e.into_inner());
    for k in host.once_held.drain(..) {
        keys.remove(&k);
    }
    cond.notify_all();
}

fn test_run(caller: &Caller<'_, Host>) -> wasmtime::Result<Arc<TestRun>> {
    caller
        .data()
        .test_run
        .clone()
        .ok_or_else(|| wasmtime::Error::msg("the `Test` capability is only for `ayu test`"))
}

fn run_case(caller: &mut Caller<'_, Host>, j: i32, cell: i32, input: i32) -> wasmtime::Result<()> {
    let Some(run) = caller.data_mut().case.as_mut() else {
        return Err(wasmtime::Error::msg(
            "`run case` runs only in a test's `each case`, which `ayu test` runs",
        ));
    };
    if run.reached {
        return Err(wasmtime::Error::msg("`run case` was reached twice"));
    }
    run.reached = true;
    let name = format!("body:{}:{j}", run.test);
    let Some(body) = caller.get_export(&name).and_then(|x| x.into_func()) else {
        return Err(wasmtime::Error::msg(format!("no case body `{name}`")));
    };
    let args = [Val::I32(cell), Val::I32(input)];
    let given = body.ty(&*caller).params().len();
    let Err(err) = body.call(&mut *caller, &args[..given.min(2)], &mut []) else {
        return Ok(());
    };
    let message = super::failure::explain_caller(caller, &err);
    // The body's failure is told; the teardown starts afresh.
    for g in ["ayu_fail", "ayu_fail_left", "ayu_fail_right"] {
        if let Some(global) = caller.get_export(g).and_then(|x| x.into_global()) {
            let zero = match global.ty(&*caller).content() {
                wasmtime::ValType::I32 => Val::I32(0),
                _ => Val::I64(0),
            };
            let _ = global.set(&mut *caller, zero);
        }
    }
    // A body stopped for doing too much work leaves the teardown some.
    if caller.get_fuel().is_ok_and(|f| f == 0) {
        let _ = caller.set_fuel(TEARDOWN_WORK);
    }
    if let Some(run) = caller.data_mut().case.as_mut() {
        run.failure = Some(message);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::testing::{TestOptions, TestResult, run_tests_with};
    use wasm_encoder::{
        CodeSection, CustomSection, EntityType, ExportKind, ExportSection, Function,
        FunctionSection, ImportSection, Module, TypeSection, ValType,
    };

    /// A module as the compiler will make it for
    ///
    ///   test "t" {
    ///     each case { run case; if case_failed() { trap } }   // cases 0, 1
    ///     ...
    ///   }
    ///
    /// with one case per way a run can go. `each case` traps after
    /// `run case` when the body failed, so a teardown that runs shows.
    fn module() -> Vec<u8> {
        let mut types = TypeSection::new();
        types.ty().function([ValType::I32; 3], []); // 0: run_case
        types.ty().function([], []); // 1: case
        types.ty().function([ValType::I32; 2], []); // 2: body
        types.ty().function([], [ValType::I32]); // 3: case_failed
        let mut imports = ImportSection::new();
        imports.import(super::MODULE, "run_case", EntityType::Function(0));
        imports.import(super::MODULE, "case_failed", EntityType::Function(3));
        // (name, each case, body): `R` calls `run case`, `F` traps if the
        // case failed, `T` traps.
        let cases = [
            ("passes", "RF", ""),
            ("its body fails", "RF", "T"),
            ("it fails before run case", "T", ""),
            ("its body fails, the teardown not", "R", "T"),
            ("its body loops", "RF", "L"),
        ];
        let mut funcs = FunctionSection::new();
        let mut exports = ExportSection::new();
        let mut code = CodeSection::new();
        let mut listed = String::new();
        for (j, (name, around, body)) in cases.iter().enumerate() {
            let index = 2 + 2 * j as u32;
            funcs.function(1);
            funcs.function(2);
            exports.export(&format!("case:0:{j}"), ExportKind::Func, index);
            exports.export(&format!("body:0:{j}"), ExportKind::Func, index + 1);
            let mut f = Function::new([]);
            let mut s = f.instructions();
            for step in around.chars() {
                match step {
                    'R' => {
                        s.i32_const(j as i32).i32_const(0).i32_const(0).call(0);
                    }
                    'F' => {
                        s.call(1)
                            .if_(wasm_encoder::BlockType::Empty)
                            .unreachable()
                            .end();
                    }
                    _ => {
                        s.unreachable();
                    }
                }
            }
            s.end();
            code.function(&f);
            let mut f = Function::new([]);
            let mut s = f.instructions();
            match *body {
                "T" => {
                    s.unreachable();
                }
                "L" => {
                    s.loop_(wasm_encoder::BlockType::Empty).br(0).end();
                }
                _ => {}
            }
            s.end();
            code.function(&f);
            listed.push_str(&format!("0\t{j}\tt\t{name}\t0\t0\n"));
        }
        let mut m = Module::new();
        m.section(&types)
            .section(&imports)
            .section(&funcs)
            .section(&exports)
            .section(&code)
            .section(&CustomSection {
                name: super::SECTION.into(),
                data: listed.as_bytes().into(),
            });
        m.finish()
    }

    /// Runs the cases whose path has `filter`, stopping a loop soon.
    fn run(filter: &str) -> Vec<TestResult> {
        let options = TestOptions {
            max_work: 1_000_000,
            ..Default::default()
        };
        run_tests_with(&module(), filter, options)
    }

    #[test]
    fn each_case_runs_around_each_body_and_its_teardown_runs_after_a_failure() {
        let results = run("");
        let got: Vec<(&str, Option<&str>)> = results
            .iter()
            .map(|r| (r.name.as_str(), r.failure.as_deref()))
            .collect();
        assert_eq!(got.len(), 5, "{got:?}");
        assert_eq!(got[0], ("t / passes", None));
        let (name, failure) = got[1];
        assert_eq!(name, "t / its body fails");
        let failure = failure.unwrap();
        assert!(failure.contains("unreachable"), "{failure}");
        // The teardown ran, saw the failure, and trapped.
        assert!(
            failure.contains("and after `run case`, `each case` failed too"),
            "{failure}"
        );
        let failure = got[2].1.unwrap();
        assert!(
            failure.starts_with("`each case` failed before `run case`"),
            "{failure}"
        );
        let failure = got[3].1.unwrap();
        assert!(failure.contains("unreachable"), "{failure}");
        assert!(!failure.contains("each case"), "{failure}");
    }

    /// A body stopped for doing too much work leaves its teardown some.
    #[test]
    fn a_body_that_loops_is_stopped_and_its_teardown_still_runs() {
        let results = run("loops");
        let failure = results[0].failure.as_deref().unwrap();
        assert!(failure.contains("may loop forever"), "{failure}");
        assert!(
            failure.contains("and after `run case`, `each case` failed too"),
            "{failure}"
        );
    }

    #[test]
    fn a_filter_matches_the_path() {
        let results = run("t / its body fails");
        assert_eq!(results.len(), 2);
    }

    /// A module of plain tests that use the `Test` helpers. Its strings
    /// are objects (`[len: u32][bytes]`) at fixed places.
    fn helpers() -> Vec<u8> {
        use wasm_encoder::{BlockType, ConstExpr, DataSection, MemorySection, MemoryType};
        const KEY: (i32, &str) = (0, "cases-tests-once-key");
        const NAME: (i32, &str) = (64, "AYU_CASES_TEST_VAR");
        const VALUE: (i32, &str) = (128, "xyz");
        const START: i64 = 1_000_000_000_000_000_000;
        let mut types = TypeSection::new();
        types.ty().function([ValType::I32; 2], [ValType::I64]); // 0: set_env
        types.ty().function([ValType::I64], [ValType::I64]); // 1: start_at
        types.ty().function([ValType::I32], [ValType::I32]); // 2: once_begin
        types.ty().function([ValType::I32], [ValType::I64]); // 3: once_end, lookup
        types.ty().function([], [ValType::I64]); // 4: id, now
        types.ty().function([], []); // 5: a test
        let mut imports = ImportSection::new();
        imports.import(super::MODULE, "set_env", EntityType::Function(0)); // 0
        imports.import(super::MODULE, "start_at", EntityType::Function(1)); // 1
        imports.import(super::MODULE, "once_begin", EntityType::Function(2)); // 2
        imports.import(super::MODULE, "once_end", EntityType::Function(3)); // 3
        imports.import(super::MODULE, "id", EntityType::Function(4)); // 4
        imports.import("ayu:clock", "now", EntityType::Function(4)); // 5
        imports.import("ayu:env", "lookup", EntityType::Function(3)); // 6
        let mut memories = MemorySection::new();
        memories.memory(MemoryType {
            minimum: 1,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        let mut data = DataSection::new();
        for (at, text) in [KEY, NAME, VALUE] {
            let mut bytes = (text.len() as u32).to_le_bytes().to_vec();
            bytes.extend(text.as_bytes());
            data.active(0, &ConstExpr::i32_const(at), bytes);
        }
        // Each test traps unless what it checks holds; `fail` traps at its end.
        let fail_unless = |s: &mut wasm_encoder::InstructionSink<'_>| {
            s.i32_eqz().if_(BlockType::Empty).unreachable().end();
        };
        type Body = Box<dyn Fn(&mut wasm_encoder::InstructionSink<'_>)>;
        let tests: Vec<(&str, Body)> = vec![
            (
                "start_at sets the clock",
                Box::new(move |s| {
                    s.i64_const(START).call(1).drop();
                    s.call(5).i64_const(START).i64_eq();
                    fail_unless(s);
                }),
            ),
            (
                "set_env is seen by env_var",
                Box::new(move |s| {
                    s.i32_const(NAME.0).i32_const(VALUE.0).call(0).drop();
                    s.i32_const(NAME.0).call(6).i64_const(3).i64_eq();
                    fail_unless(s);
                }),
            ),
            (
                "another run does not see it",
                Box::new(move |s| {
                    s.i32_const(NAME.0).call(6).i64_const(-1).i64_eq();
                    fail_unless(s);
                }),
            ),
            (
                "an id is a name",
                Box::new(move |s| {
                    s.call(4).i64_const(3).i64_ge_s();
                    fail_unless(s);
                }),
            ),
            (
                "once: the first run fails before it ends",
                Box::new(move |s| {
                    s.i32_const(KEY.0).call(2).i32_const(1).i32_eq();
                    fail_unless(s);
                    s.unreachable();
                }),
            ),
            (
                "once: so the next run does it",
                Box::new(move |s| {
                    s.i32_const(KEY.0).call(2).i32_const(1).i32_eq();
                    fail_unless(s);
                    s.i32_const(KEY.0).call(3).drop();
                }),
            ),
            (
                "once: and then it is done",
                Box::new(move |s| {
                    s.i32_const(KEY.0).call(2).i32_eqz();
                    fail_unless(s);
                }),
            ),
        ];
        let mut funcs = FunctionSection::new();
        let mut exports = ExportSection::new();
        let mut code = CodeSection::new();
        exports.export("memory", ExportKind::Memory, 0);
        for (k, (name, body)) in tests.iter().enumerate() {
            funcs.function(5);
            exports.export(&format!("test:{name}"), ExportKind::Func, 7 + k as u32);
            let mut f = Function::new([]);
            let mut s = f.instructions();
            body(&mut s);
            s.end();
            code.function(&f);
        }
        let mut m = Module::new();
        m.section(&types)
            .section(&imports)
            .section(&funcs)
            .section(&memories)
            .section(&exports)
            .section(&code)
            .section(&data);
        m.finish()
    }

    #[test]
    fn the_test_helpers_change_only_the_run_that_calls_them() {
        let results = run_tests_with(&helpers(), "", TestOptions::default());
        let got: Vec<(&str, bool)> = results
            .iter()
            .map(|r| (r.name.as_str(), r.failure.is_none()))
            .collect();
        assert_eq!(
            got,
            [
                ("start_at sets the clock", true),
                ("set_env is seen by env_var", true),
                ("another run does not see it", true),
                ("an id is a name", true),
                ("once: the first run fails before it ends", false),
                ("once: so the next run does it", true),
                ("once: and then it is done", true),
            ],
            "{results:#?}"
        );
    }
}
