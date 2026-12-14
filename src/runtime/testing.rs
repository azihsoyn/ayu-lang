//! `ayu test`: runs `test` blocks, each in a fresh instance, under the
//! deterministic scheduler in a build with threads (by seed, or
//! systematically along every schedule within a preemption bound).

use super::inputs::Choices;
use super::{Failure, Host, RunOptions, Runner, Value};
use anyhow::anyhow;
use std::sync::Arc;

/// The outcome of one `test` block.
#[derive(Debug)]
pub struct TestResult {
    pub name: String,
    /// `None` if the test passed.
    pub failure: Option<String>,
    pub output: Vec<Value>,
    pub elapsed: std::time::Duration,
    /// For a failure under the deterministic scheduler: the schedule seed that
    /// reproduces it with `ayu test --seed`.
    pub seed: Option<u64>,
    /// For a failure in a systematic run: the path that reproduces it with
    /// `ayu test --schedule`.
    pub schedule: Option<String>,
    /// How many schedules ran.
    pub schedules: u64,
    /// For a systematic run that passed: whether it ran every schedule
    /// within the bound (or stopped at the limit).
    pub complete: Option<bool>,
    /// The instructions the test's own thread ran (in its last schedule).
    pub work: Option<u64>,
    /// For a `for` test: how many inputs it ran, and for a failure, the
    /// smallest inputs found that fail, each as `xs = [1, 2]`.
    pub generated: Option<Generated>,
}

/// What a `for` test was given (see [`TestResult::generated`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Generated {
    pub runs: u64,
    pub inputs: Vec<String>,
}

impl TestResult {
    /// One line of `ayu test --json`.
    pub fn to_json(&self) -> String {
        let r = self;
        let output: Vec<String> = r.output.iter().map(Value::to_json).collect();
        let mut failure = match &r.failure {
            Some(m) => format!(",\"message\":{}", crate::json::quote(m)),
            None => String::new(),
        };
        if let Some(seed) = r.seed {
            failure.push_str(&format!(",\"seed\":{seed}"));
        }
        if let Some(path) = &r.schedule {
            failure.push_str(&format!(",\"schedule\":{}", crate::json::quote(path)));
        }
        if let Some(complete) = r.complete {
            failure.push_str(&format!(
                ",\"schedules\":{},\"complete\":{complete}",
                r.schedules
            ));
        }
        if let Some(w) = r.work {
            failure.push_str(&format!(",\"work\":{w}"));
        }
        if let Some(g) = &r.generated {
            let inputs: Vec<String> = g.inputs.iter().map(|i| crate::json::quote(i)).collect();
            failure.push_str(&format!(
                ",\"runs\":{},\"inputs\":[{}]",
                g.runs,
                inputs.join(",")
            ));
        }
        format!(
            "{{\"test\":{},\"result\":\"{}\",\"elapsed_ms\":{:.3},\"output\":[{}]{failure}}}",
            crate::json::quote(&r.name),
            if r.failure.is_some() { "fail" } else { "pass" },
            r.elapsed.as_secs_f64() * 1000.0,
            output.join(",")
        )
    }
}

/// The names of the `test` blocks in a module compiled with
/// [`crate::compile_tests`], in source order.
pub fn test_names(wasm: &[u8]) -> Vec<String> {
    let prefix = crate::codegen::TEST_PREFIX;
    let mut names = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::ExportSection(r)) = payload {
            for e in r.into_iter().flatten() {
                if let Some(n) = e.name.strip_prefix(prefix) {
                    names.push(n.to_string());
                }
            }
        }
    }
    names
}

/// Runs every test whose name contains `filter`, each in a fresh instance.
pub fn run_tests(wasm: &[u8], filter: &str) -> Vec<TestResult> {
    run_tests_with(wasm, filter, TestOptions::default())
}

/// How `ayu test` runs tests that use threads.
#[derive(Debug, Clone)]
pub struct TestOptions {
    /// The first schedule seed.
    pub seed: u64,
    /// How many schedules to try: seeds `seed`, `seed + 1`, ...; in a
    /// systematic run, the most to run.
    pub explore: u64,
    /// Run every schedule with at most this many preemptions, instead of
    /// seeds (`ayu test --systematic`).
    pub preemptions: Option<u32>,
    /// Run the one schedule this path gives (`ayu test --schedule`).
    pub schedule: Option<Vec<u32>>,
    /// The most instructions one thread of a test may run before it is
    /// stopped as one that may loop forever (`ayu test --max-work`).
    pub max_work: u64,
    /// A debug run, as `ayu test` is unless `--release` (SPEC §12.12).
    pub debug: bool,
    /// What each run of a test that has `Db` is given (`[test.db]`,
    /// SPEC §12.2): the names of those tests, and what makes the run's
    /// database.
    pub prepare: Option<(Arc<std::collections::HashSet<String>>, Prepare)>,
}

/// What a run of a test is given before it starts, and what ends it.
pub struct Fixture {
    /// Variables the run sees over the process's.
    pub env: Vec<(String, String)>,
    /// Called once the run has ended, with whether it failed.
    pub done: Option<Box<dyn FnOnce(bool) + Send>>,
}

/// Makes the [`Fixture`] of a run of the test it is given the name of; an
/// error fails the run.
#[derive(Clone)]
pub struct Prepare(pub Arc<MakeFixture>);

/// What [`Prepare`] holds: the [`Fixture`] of a run of the named test.
pub type MakeFixture = dyn Fn(&str) -> Result<Fixture, String> + Send + Sync;

impl std::fmt::Debug for Prepare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Prepare")
    }
}

/// Runs `export`, the test `name`, with what [`TestOptions::prepare`]
/// gives it, and ends that when the run ends.
fn call_test(
    runner: &Runner,
    name: &str,
    export: &str,
    mut run: RunOptions,
    options: &TestOptions,
) -> anyhow::Result<(Option<i64>, Host)> {
    let fixture = match &options.prepare {
        Some((tests, prepare)) if tests.contains(name) => Some((prepare.0)(name).map_err(|e| {
            anyhow!(Failure {
                message: e,
                host: Host::default(),
            })
        })?),
        _ => None,
    };
    if let Some(f) = &fixture {
        run.env = Some(Arc::new(f.env.clone()));
    }
    let result = runner.call(export, &[], run);
    if let Some(Fixture {
        done: Some(done), ..
    }) = fixture
    {
        done(result.is_err());
    }
    result
}

impl Default for TestOptions {
    fn default() -> Self {
        TestOptions {
            seed: 1,
            explore: 1,
            preemptions: None,
            schedule: None,
            max_work: super::scale::MAX_WORK,
            debug: true,
            prepare: None,
        }
    }
}

/// The most schedules a systematic run tries unless `--explore` says.
pub const SYSTEMATIC_LIMIT: u64 = 10_000;

/// Runs the tests whose names contain `filter`. In a test build with threads,
/// each test runs under the deterministic scheduler once per seed, and stops
/// at the first seed that fails.
pub fn run_tests_with(wasm: &[u8], filter: &str, options: TestOptions) -> Vec<TestResult> {
    let runner = Runner::for_tests(wasm);
    let scheduled = runner.as_ref().is_ok_and(|r| r.core.sched);
    let seeds = if scheduled { options.explore } else { 1 };
    test_names(wasm)
        .into_iter()
        .filter(|n| n.contains(filter))
        .map(|name| {
            let start = std::time::Instant::now();
            let export = format!("{}{name}", crate::codegen::TEST_PREFIX);
            let mut failure = None;
            let mut output = Vec::new();
            let mut work = None;
            if scheduled && (options.preemptions.is_some() || options.schedule.is_some()) {
                return run_systematic(runner.as_ref().ok(), name, &export, &options, start);
            }
            let mut failed_seed = None;
            let mut generated = None;
            for seed in options.seed..options.seed.saturating_add(seeds) {
                let run = RunOptions {
                    seed: Some(seed),
                    virtual_time: true,
                    // `assert_scales` measures on the first schedule only.
                    skip_scales: seed != options.seed,
                    max_work: Some(options.max_work),
                    debug: options.debug,
                    // Fixed by the schedule seed, so the run reproduces.
                    hash_seed: Some(super::test_hash_seed(seed)),
                    ..RunOptions::default()
                };
                let once = |choices: Choices| {
                    let run = RunOptions {
                        choices: Some(Arc::new(choices)),
                        ..run.clone()
                    };
                    let result = match &runner {
                        Ok(r) => call_test(r, &name, &export, run, &options),
                        Err(e) => Err(anyhow!("{e}")),
                    };
                    match result {
                        Ok((_, host)) => Run {
                            failure: None,
                            output: host.output,
                            work: host.work,
                            made: host.inputs,
                        },
                        Err(e) => match e.downcast::<Failure>() {
                            Ok(f) => Run {
                                failure: Some(f.message),
                                output: f.host.output,
                                work: f.host.work,
                                made: f.host.inputs,
                            },
                            Err(e) => Run {
                                failure: Some(e.to_string()),
                                output: Vec::new(),
                                work: None,
                                made: Default::default(),
                            },
                        },
                    }
                };
                let (r, g) = generate(once, seed);
                (failure, output, work) = (r.failure, r.output, r.work);
                generated = g;
                if failure.is_some() {
                    failed_seed = scheduled.then_some(seed);
                    break;
                }
            }
            TestResult {
                name,
                failure,
                output,
                elapsed: start.elapsed(),
                seed: failed_seed,
                schedule: None,
                schedules: failed_seed.map_or(seeds, |s| s - options.seed + 1),
                complete: None,
                work,
                generated,
            }
        })
        .collect()
}

/// How many inputs a `for` test is run with.
pub const RUNS: u64 = 100;

/// How many runs making a failing input smaller may take.
const SHRINK_RUNS: u32 = 2000;

/// One run of a test.
struct Run {
    failure: Option<String>,
    output: Vec<Value>,
    work: Option<u64>,
    made: super::inputs::Generated,
}

/// Runs a test, and if it is a `for` test, whose run made choices, runs it
/// with [`RUNS`] inputs in all, made from seeds that the schedule seed
/// fixes, until one fails. A failing one is made as small as it can be
/// ([`shrink`]), and run once more to show its inputs.
fn generate(once: impl Fn(Choices) -> Run, seed: u64) -> (Run, Option<Generated>) {
    let made = |i: u64| Choices {
        prefix: Vec::new(),
        seed: Some(super::mix64(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ i)),
        show: false,
    };
    let mut r = once(made(0));
    if r.made.made.is_empty() || r.made.once {
        return (r, None);
    }
    let mut runs = 1;
    while r.failure.is_none() && runs < RUNS {
        r = once(made(runs));
        runs += 1;
    }
    if r.failure.is_none() {
        return (
            r,
            Some(Generated {
                runs,
                inputs: Vec::new(),
            }),
        );
    }
    let smallest = shrink(&once, r.made.made);
    let r = once(Choices {
        prefix: smallest,
        seed: None,
        show: true,
    });
    let inputs = r.made.inputs.clone();
    (r, Some(Generated { runs, inputs }))
}

/// Makes the choices of a failing run fewer and smaller while the run still
/// fails, as Hypothesis does: it deletes runs of choices, sets them to 0,
/// and lowers each one, and keeps a change when the run fails with choices
/// that come first in shortlex order. Choice 0 makes each type's simplest
/// value, so the inputs end up small. Stops when nothing helps, or after
/// [`SHRINK_RUNS`] runs.
fn shrink(once: &impl Fn(Choices) -> Run, failing: Vec<u64>) -> Vec<u64> {
    let mut best = failing;
    let left = std::cell::Cell::new(SHRINK_RUNS);
    // Whether these choices fail with ones smaller than the best; if so,
    // they are the best.
    let attempt = |best: &mut Vec<u64>, prefix: Vec<u64>| -> bool {
        if left.get() == 0 {
            return false;
        }
        left.set(left.get() - 1);
        let r = once(Choices {
            prefix,
            seed: None,
            show: false,
        });
        let smaller = |a: &[u64], b: &[u64]| (a.len(), a) < (b.len(), b);
        if r.failure.is_some() && smaller(&r.made.made, best) {
            *best = r.made.made;
            true
        } else {
            false
        }
    };
    loop {
        let before = best.clone();
        for k in [8, 4, 3, 2, 1] {
            let mut i = 0;
            while i + k <= best.len() {
                let mut c = best[..i].to_vec();
                c.extend_from_slice(&best[i + k..]);
                if !attempt(&mut best, c) {
                    i += 1;
                }
            }
        }
        for k in [8, 4, 2, 1] {
            let mut i = 0;
            while i + k <= best.len() {
                if best[i..i + k].iter().any(|&c| c != 0) {
                    let mut c = best.clone();
                    c[i..i + k].fill(0);
                    attempt(&mut best, c);
                }
                i += 1;
            }
        }
        let mut i = 0;
        while i < best.len() {
            // The smallest value of this choice that still fails, by
            // halving the gap: `lo` passes (or is untried 0), `hi` fails.
            let (mut lo, mut hi) = (0, best[i]);
            while lo < hi && left.get() > 0 {
                let mid = if lo == 0 { 0 } else { lo + (hi - lo) / 2 };
                let mut c = best.clone();
                c[i] = mid;
                if attempt(&mut best, c) {
                    if i >= best.len() {
                        break;
                    }
                    hi = best[i];
                } else if mid == 0 {
                    lo = 1;
                } else {
                    lo = mid + 1;
                }
            }
            i += 1;
        }
        if best == before || left.get() == 0 {
            return best;
        }
    }
}

/// Runs a test along every path within the preemption bound, depth first,
/// with no preemption first, then one, and so on, so that a failure found
/// is one with the fewest preemptions; or along the one path `--schedule`
/// gives. Stops at the first failure.
fn run_systematic(
    runner: Option<&Runner>,
    name: String,
    export: &str,
    options: &TestOptions,
    start: std::time::Instant,
) -> TestResult {
    use crate::sched::{Path, next_path};
    let runner = runner.expect("a scheduled test has a runner");
    let limit = if options.explore > 1 {
        options.explore
    } else {
        SYSTEMATIC_LIMIT
    };
    let run_one = |prefix: Vec<u32>, first: bool| {
        let path = Arc::new(Path::new(prefix));
        let run = RunOptions {
            path: Some(path.clone()),
            virtual_time: true,
            skip_scales: !first,
            max_work: Some(options.max_work),
            debug: options.debug,
            // A schedule has no seed: `--seed`'s (1 by default).
            hash_seed: Some(super::test_hash_seed(options.seed)),
            ..RunOptions::default()
        };
        let (failure, output) = match call_test(runner, &name, export, run, options) {
            Ok((_, host)) => (None, host.output),
            Err(e) => match e.downcast::<Failure>() {
                Ok(f) => (Some(f.message), f.host.output),
                Err(e) => (Some(e.to_string()), Vec::new()),
            },
        };
        (path, failure, output)
    };
    let result = |failure: Option<String>, output, path: &Path, schedules, complete| TestResult {
        name: name.clone(),
        schedule: failure.is_some().then(|| path.key()),
        failure,
        output,
        elapsed: start.elapsed(),
        seed: None,
        schedules,
        complete,
        work: None,
        generated: None,
    };
    if let Some(prefix) = &options.schedule {
        let (path, failure, output) = run_one(prefix.clone(), true);
        return result(failure, output, &path, 1, None);
    }
    let bound = options.preemptions.unwrap_or(0);
    let mut runs = 0;
    for k in 0..=bound {
        // Paths with fewer preemptions run again: they lead to the others.
        let mut schedules = 0;
        let mut prefix = Vec::new();
        loop {
            let (path, failure, output) = run_one(prefix, runs == 0);
            runs += 1;
            schedules += 1;
            if failure.is_some() {
                return result(failure, output, &path, runs, None);
            }
            let taken = path.taken.lock().unwrap_or_else(|e| e.into_inner()).clone();
            match next_path(&taken, k) {
                Some(p) if runs < limit => prefix = p,
                Some(_) => return result(None, output, &path, runs, Some(false)),
                None if k == bound => {
                    return result(None, output, &path, schedules, Some(true));
                }
                None => break,
            }
        }
    }
    unreachable!("the last bound returns")
}
