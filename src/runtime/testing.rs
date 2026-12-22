//! `ayu test`: runs `test` blocks, each in a fresh instance, under the
//! deterministic scheduler in a build with threads (by seed, or
//! systematically along every schedule within a preemption bound).

use super::inputs::Choices;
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
    /// For a `for` test: how many inputs it ran, and for a failure, the
    /// smallest inputs found that fail, each as `xs = [1, 2]`.
    pub generated: Option<Generated>,
    /// Whether it did not run: it passed before with the same code
    /// (`runtime/kept.rs`).
    pub kept: bool,
    /// With [`TestOptions::trace`], what its runs did: the run, or for a
    /// `for` test, the first run and the one with the smallest failing
    /// inputs; under the deterministic scheduler, those of the first seed
    /// and of the one that failed.
    pub traces: Vec<crate::trace::TestRun>,
    /// In a module with mutation sites (`ayu test --mutate`), those its runs
    /// reached: site `k` is bit `k % 64` of element `k / 64`.
    pub reached: Vec<u64>,
    /// The calls its runs recorded (`gen_record`, see
    /// [`super::inputs::Generated::recorded`]), each once.
    pub recorded: Vec<Vec<String>>,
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
        if r.kept {
            failure.push_str(",\"kept\":true");
        }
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
    /// How many tests may run at once, shared with whatever else runs in
    /// this `ayu test`; `None` runs them one after another.
    pub jobs: Option<Arc<Jobs>>,
    /// The tests to run, by name (a case's is `test / case`): those a path
    /// with a file or a line picked (`ayu test x_test.ayu:42`); `None`: all.
    pub only: Option<Vec<String>>,
    /// Where the tests seen passing are kept, so that one whose code did not
    /// change does not run again; `None`: every test runs.
    pub kept: Option<Arc<super::kept::Kept>>,
    /// Record what the tests' code does, for OpenTelemetry (SPEC §12.7):
    /// see [`TestResult::traces`]. A systematic run (`--systematic`,
    /// `--schedule`) records none.
    pub trace: bool,
    /// The mutation site to make active (`ayu test --mutate`); `None` runs
    /// the code as written.
    pub mutant: Option<u32>,
}

/// A count of what may run at once, shared by everything one `ayu test`
/// runs: its packages' compiling and their tests.
#[derive(Debug)]
pub struct Jobs {
    limit: usize,
    free: std::sync::Mutex<usize>,
    freed: std::sync::Condvar,
}

/// A place taken in [`Jobs`], given back when dropped.
pub struct Job<'a>(&'a Jobs);

impl Jobs {
    pub fn new(limit: usize) -> Jobs {
        let limit = limit.max(1);
        Jobs {
            limit,
            free: std::sync::Mutex::new(limit),
            freed: std::sync::Condvar::new(),
        }
    }

    /// How many may run at once.
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Waits for a place.
    pub fn take(&self) -> Job<'_> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while *free == 0 {
            free = self.freed.wait(free).unwrap_or_else(|e| e.into_inner());
        }
        *free -= 1;
        Job(self)
    }
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.0.freed.notify_one();
    }
}

/// `f` of each item, in their order, as many at once as `jobs` lets.
fn in_parallel<T: Sync, R: Send>(
    items: &[T],
    jobs: Option<&Jobs>,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let Some(jobs) = jobs.filter(|j| j.limit() > 1 && items.len() > 1) else {
        return items
            .iter()
            .map(|i| {
                let _job = jobs.map(Jobs::take);
                f(i)
            })
            .collect();
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: std::sync::Mutex<Vec<Option<R>>> =
        std::sync::Mutex::new(items.iter().map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..jobs.limit().min(items.len()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = {
                        let _job = jobs.take();
                        f(item)
                    };
                    done.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(r);
                }
            });
        }
    });
    done.into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .map(|r| r.expect("every test ran"))
        .collect()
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
            jobs: None,
            only: None,
            kept: None,
            trace: false,
            mutant: None,
        }
    }
}

/// Calls a test, or a case of one (SPEC §12.2). A case fails if its body
/// failed, or if `each case` failed around it; the message says which.
fn call(
    runner: &Runner,
    export: &str,
    run: RunOptions,
) -> anyhow::Result<(Option<i64>, super::Host)> {
    let result = runner.call(export, &[], run);
    let (around, mut host) = match result {
        Ok((v, host)) if host.case.is_none() => return Ok((v, host)),
        Ok((_, host)) => (None, host),
        Err(e) => match e.downcast::<Failure>() {
            Ok(f) if f.host.case.is_some() => (Some(f.message), f.host),
            Ok(f) => return Err(f.into()),
            Err(e) => return Err(e),
        },
    };
    let case = host.case.take().unwrap_or_default();
    let message = match (case.reached, case.failure, around) {
        (true, None, None) => return Ok((None, host)),
        (true, Some(body), None) => body,
        (true, Some(body), Some(after)) => {
            format!("{body}\n      and after `run case`, `each case` failed too: {after}")
        }
        (true, None, Some(after)) => format!("after `run case`, `each case` failed: {after}"),
        (false, _, Some(before)) => format!("`each case` failed before `run case`: {before}"),
        (false, _, None) => "`each case` ended without reaching `run case`".to_string(),
    };
    Err(Failure { message, host }.into())
}

/// The most schedules a systematic run tries unless `--explore` says.
pub const SYSTEMATIC_LIMIT: u64 = 10_000;

/// Runs the tests whose names contain `filter`. In a test build with threads,
/// each test runs under the deterministic scheduler once per seed, and stops
/// at the first seed that fails.
pub fn run_tests_with(wasm: &[u8], filter: &str, options: TestOptions) -> Vec<TestResult> {
    run_tests_on(&Runner::for_tests(wasm), wasm, filter, options)
}

/// [`run_tests_with`] on a runner made once for `wasm` (`Runner::for_tests`),
/// for a caller that runs the same module many times: `ayu test --mutate`
/// runs it once per mutant.
pub(crate) fn run_tests_on(
    runner: &anyhow::Result<Runner>,
    wasm: &[u8],
    filter: &str,
    options: TestOptions,
) -> Vec<TestResult> {
    let scheduled = runner.as_ref().is_ok_and(|r| r.core.sched);
    let seeds = if scheduled { options.explore } else { 1 };
    let tests: Vec<(String, String, Option<u32>)> = all_tests(wasm)
        .into_iter()
        .filter(|(n, _, _)| n.contains(filter))
        .filter(|(n, _, _)| options.only.as_ref().is_none_or(|o| o.contains(n)))
        .collect();
    // Each run is an instance of its own, so the tests of a package run side
    // by side, as many as `-j` lets with the other packages' (SPEC §12.2).
    let sites = if options.trace {
        super::sites(wasm)
    } else {
        Vec::new()
    };
    let prints = options
        .kept
        .as_ref()
        .and_then(|_| super::kept::Fingerprints::new(wasm));
    in_parallel(&tests, options.jobs.as_deref(), |(name, export, case)| {
        let kept = options.kept.as_deref();
        let fingerprint = prints
            .as_ref()
            .and_then(|p| fingerprint_of(p, export, *case));
        if let (Some(kept), Some(fp)) = (kept, &fingerprint)
            && let Some(pass) = kept.get(name, fp)
        {
            return TestResult {
                name: name.clone(),
                failure: None,
                output: Vec::new(),
                elapsed: std::time::Duration::ZERO,
                seed: None,
                schedule: None,
                schedules: pass.schedules,
                complete: pass.complete,
                work: None,
                generated: pass.runs.map(|runs| Generated {
                    runs,
                    inputs: Vec::new(),
                }),
                kept: true,
                traces: Vec::new(),
                reached: Vec::new(),
                recorded: Vec::new(),
            };
        }
        let result = run_one(
            runner, scheduled, seeds, name, export, *case, &options, &sites,
        );
        // A pass that printed nothing is kept; one that printed would not
        // show what it printed.
        if let (Some(kept), Some(fp)) = (kept, &fingerprint)
            && result.failure.is_none()
            && result.output.is_empty()
            && result.complete != Some(false)
        {
            let pass = super::kept::Pass {
                schedules: result.schedules,
                complete: result.complete,
                runs: result.generated.as_ref().map(|g| g.runs),
            };
            kept.put(name, fp, pass);
        }
        result
    })
}

/// Every test of a module, and every case, in the order they run: its
/// name, its export, and for a case, its test's place among those with
/// cases.
fn all_tests(wasm: &[u8]) -> Vec<(String, String, Option<u32>)> {
    let plain = test_names(wasm).into_iter().map(|name| {
        let export = format!("{}{name}", crate::codegen::TEST_PREFIX);
        (name, export, None)
    });
    let cases = super::cases::cases(wasm)
        .into_iter()
        .map(|c| (c.path(), c.export(), Some(c.test)));
    plain.chain(cases).collect()
}

/// The fingerprint of a test (`runtime/kept.rs`): `None` if it can reach
/// the world outside.
fn fingerprint_of(
    prints: &super::kept::Fingerprints,
    export: &str,
    case: Option<u32>,
) -> Option<[u8; 32]> {
    // A case runs its test's `each case`, which calls its body.
    let body = export.replacen("case:", "body:", 1);
    if case.is_some() {
        prints.of(&[export, &body])
    } else {
        prints.of(&[export])
    }
}

/// Each test of a module by name, with its fingerprint: what
/// `ayu test --affected` compares between two versions. `None` for one that
/// can reach the world outside, which always runs.
pub fn fingerprints(wasm: &[u8]) -> Vec<(String, Option<[u8; 32]>)> {
    let prints = super::kept::Fingerprints::new(wasm);
    all_tests(wasm)
        .into_iter()
        .map(|(name, export, case)| {
            let fp = prints
                .as_ref()
                .and_then(|p| fingerprint_of(p, &export, case));
            (name, fp)
        })
        .collect()
}

/// Runs one test, or one case, as [`run_tests_with`] says.
#[allow(clippy::too_many_arguments)]
fn run_one(
    runner: &anyhow::Result<Runner>,
    scheduled: bool,
    seeds: u64,
    name: &str,
    export: &str,
    case: Option<u32>,
    options: &TestOptions,
    sites: &[super::SiteRecord],
) -> TestResult {
    {
        let name = name.to_string();
        let start = std::time::Instant::now();
        let mut failure = None;
        let mut output = Vec::new();
        let mut work = None;
        if scheduled && (options.preemptions.is_some() || options.schedule.is_some()) {
            return run_systematic(runner.as_ref().ok(), name, export, case, options, start);
        }
        let mut failed_seed = None;
        let mut generated = None;
        let mut traces = Vec::new();
        // Every run's, each input of a `for` test's too.
        let reached = std::cell::RefCell::new(Vec::<u64>::new());
        let recorded = std::cell::RefCell::new(Vec::<Vec<String>>::new());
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
                case,
                mutant: options.mutant,
                ..RunOptions::default()
            };
            let once = |choices: Choices, traced: bool| {
                let run = RunOptions {
                    choices: Some(Arc::new(choices)),
                    trace: traced && options.trace,
                    ..run.clone()
                };
                let trace = |host: &super::Host, failed: bool| {
                    host.trace
                        .as_ref()
                        .map(|rec| test_run(&name, rec, sites, failed))
                };
                let result = match runner {
                    Ok(r) => call(r, export, run),
                    Err(e) => Err(anyhow!("{e}")),
                };
                let host = match &result {
                    Ok((_, host)) => Some(host),
                    Err(e) => e.downcast_ref::<Failure>().map(|f| &f.host),
                };
                if let Some(host) = host {
                    let mut all = reached.borrow_mut();
                    for (i, bits) in host.mutants_reached.iter().enumerate() {
                        if all.len() <= i {
                            all.resize(i + 1, 0);
                        }
                        all[i] |= bits;
                    }
                    let mut kept = recorded.borrow_mut();
                    for call in &host.inputs.recorded {
                        if kept.len() < 256 && !kept.contains(call) {
                            kept.push(call.clone());
                        }
                    }
                }
                match result {
                    Ok((_, host)) => Run {
                        trace: trace(&host, false),
                        failure: None,
                        output: host.output,
                        work: host.work,
                        made: host.inputs,
                    },
                    Err(e) => match e.downcast::<Failure>() {
                        Ok(f) => Run {
                            trace: trace(&f.host, true),
                            failure: Some(f.message),
                            output: f.host.output,
                            work: f.host.work,
                            made: f.host.inputs,
                        },
                        Err(e) => Run {
                            trace: None,
                            failure: Some(e.to_string()),
                            output: Vec::new(),
                            work: None,
                            made: Default::default(),
                        },
                    },
                }
            };
            let (r, g, t) = generate(once, seed);
            (failure, output, work) = (r.failure, r.output, r.work);
            generated = g;
            if seed == options.seed || failure.is_some() {
                traces.extend(t);
            }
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
            kept: false,
            traces,
            reached: reached.into_inner(),
            recorded: recorded.into_inner(),
        }
    }
}

/// What a run recorded, as [`crate::trace::otlp_test_json`] sends it: a
/// failure marks the call it stopped in with [`crate::trace::TEST_FAILED`],
/// not with its message.
fn test_run(
    name: &str,
    rec: &crate::trace::Recording,
    sites: &[super::SiteRecord],
    failed: bool,
) -> crate::trace::TestRun {
    let end = rec.now();
    let failure = failed.then_some(crate::trace::TEST_FAILED);
    let mut spans = crate::trace::all_spans(rec, sites, end, failure);
    for s in &mut spans {
        if s.error.is_some() {
            s.error = Some(crate::trace::TEST_FAILED.to_string());
        }
    }
    crate::trace::TestRun {
        name: name.to_string(),
        spans,
        start_unix_nanos: rec.start_unix_nanos,
        end_unix_nanos: rec.start_unix_nanos + end,
        failed,
    }
}

/// How many inputs a `for` test is run with.
pub const RUNS: u64 = 100;

/// How many runs making a failing input smaller may take.
const SHRINK_RUNS: u32 = 2000;

/// One run of a test.
struct Run {
    /// What it did, if it was traced.
    trace: Option<crate::trace::TestRun>,
    failure: Option<String>,
    output: Vec<Value>,
    work: Option<u64>,
    made: super::inputs::Generated,
}

/// Runs a test, and if it is a `for` test, whose run made choices, runs it
/// with [`RUNS`] inputs in all, made from seeds that the schedule seed
/// fixes, until one fails. A failing one is made as small as it can be
/// ([`shrink`]), and run once more to show its inputs. The first run and
/// that last one are traced (`once`'s `true`), and their traces come back
/// with the run.
fn generate(
    once: impl Fn(Choices, bool) -> Run,
    seed: u64,
) -> (Run, Option<Generated>, Vec<crate::trace::TestRun>) {
    let made = |i: u64| Choices {
        prefix: Vec::new(),
        seed: Some(super::mix64(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ i)),
        show: false,
    };
    let mut r = once(made(0), true);
    let traces: Vec<_> = r.trace.take().into_iter().collect();
    if r.made.made.is_empty() || r.made.once {
        return (r, None, traces);
    }
    let mut runs = 1;
    while r.failure.is_none() && runs < RUNS {
        r = once(made(runs), false);
        runs += 1;
    }
    if r.failure.is_none() {
        let g = Generated {
            runs,
            inputs: Vec::new(),
        };
        return (r, Some(g), traces);
    }
    let smallest = shrink(&|c| once(c, false), r.made.made);
    let mut r = once(
        Choices {
            prefix: smallest,
            seed: None,
            show: true,
        },
        true,
    );
    let traces = traces.into_iter().chain(r.trace.take()).collect();
    let inputs = r.made.inputs.clone();
    (r, Some(Generated { runs, inputs }), traces)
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
    case: Option<u32>,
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
            case,
            mutant: options.mutant,
            ..RunOptions::default()
        };
        let (failure, output) = match call(runner, export, run) {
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
        kept: false,
        traces: Vec::new(),
        reached: Vec::new(),
        recorded: Vec::new(),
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
