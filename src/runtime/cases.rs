//! The cases of a test (SPEC §12.2): `each case { ... run case(v) ... }`
//! followed by `case "name" (b: T) { ... }`.
//!
//! The compiler makes, for case `j` of the `i`th test with cases:
//! - `case:<i>:<j>`, which runs `each case` as written, and which the runner
//!   calls, once per run of the case;
//! - `body:<i>:<j>`, `(cell: i32, input: i32) -> ()`, the case itself;
//! - a line `<i>\t<j>\t<test>\t<case>\t<takes value>\t<has for>` in the
//!   `ayu:cases` custom section.
//!
//! `run case(v)` is the import `ayu:test` `run_case(j, cell, input)`. It
//! calls the body; if the body fails, it records why and returns all the
//! same, so that what follows `run case` (the teardown) runs, in the same
//! instance with its locals as they were. `case_failed()` tells the
//! teardown. The values are borrowed: `each case` owns them and drops them
//! after.

use super::Host;
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker, Val};

/// The import module of `run case` and the `Test` capability's helpers.
pub const MODULE: &str = "ayu:test";

/// The custom section that lists the cases.
pub const SECTION: &str = "ayu:cases";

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
    Ok(())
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
}
