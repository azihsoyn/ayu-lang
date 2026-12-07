//! `ayu test`: runs `test` blocks, each in a fresh instance, under the
//! deterministic scheduler in a build with threads (by seed, or
//! systematically along every schedule within a preemption bound).

use super::{Failure, RunOptions, Runner, Value};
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
                let result = match &runner {
                    Ok(r) => r.call(&export, &[], run),
                    Err(e) => Err(anyhow!("{e}")),
                };
                (failure, output, work) = match result {
                    Ok((_, host)) => (None, host.output, host.work),
                    Err(e) => match e.downcast::<Failure>() {
                        Ok(f) => (Some(f.message), f.host.output, f.host.work),
                        Err(e) => (Some(e.to_string()), Vec::new(), None),
                    },
                };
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
            }
        })
        .collect()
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
        let (failure, output) = match runner.call(export, &[], run) {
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
