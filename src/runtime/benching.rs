//! `ayu bench`: the runs that decide how many times a `measure { ... }` goes
//! round, and what they report (SPEC §12.11).

use super::bench::Measured;
use super::{RunOptions, Runner};
use anyhow::Result;
use std::time::Duration;

/// The names of the `bench` blocks in a module compiled with
/// [`crate::compile_benches`], in source order.
pub fn bench_names(wasm: &[u8]) -> Vec<String> {
    let prefix = crate::codegen::BENCH_PREFIX;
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

/// How `ayu bench` measures.
#[derive(Debug, Clone, Copy)]
pub struct BenchOptions {
    /// How long each bench is measured for, over all its samples.
    pub time: Duration,
    /// How many samples of each bench: the result is their median.
    pub samples: usize,
    /// The run's hash seed (SPEC §4, "The hash seed"), the same in every
    /// sample of both modules; `None` leaves the module's own.
    pub hash_seed: Option<u64>,
}

impl Default for BenchOptions {
    fn default() -> Self {
        BenchOptions {
            time: Duration::from_secs(1),
            samples: 5,
            hash_seed: None,
        }
    }
}

/// One module's measurement of a bench: the median sample.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    /// How many times each sample ran the body.
    pub rounds: i64,
    /// For one run of the body, in nanoseconds.
    pub ns: f64,
    pub objects: f64,
    pub bytes: f64,
    /// Half the range of the middle half of the samples, over the median:
    /// a difference below it says nothing.
    pub spread: f64,
    /// The instructions one run of the body runs, counted with fuel after
    /// the timing: the same on every machine, however busy, so a change
    /// in it is the code's. Of the thread that calls `measure`; `None` if
    /// it could not be counted.
    pub instructions: Option<f64>,
}

/// A bench's result: in the module built now, and in the one compared with.
#[derive(Debug)]
pub struct BenchResult {
    pub name: String,
    pub now: Result<Sample, String>,
    /// With `--compare`: `None` if the saved module has no bench by the name.
    pub before: Option<Result<Sample, String>>,
}

/// One call of the bench, its body run `rounds` times.
fn once(runner: &Runner, name: &str, rounds: i64, seed: Option<u64>) -> Result<Measured, String> {
    let export = format!("{}{name}", crate::codegen::BENCH_PREFIX);
    let options = RunOptions {
        hash_seed: seed,
        ..RunOptions::default()
    };
    let (_, host) = runner
        .call_rounds(&export, &[], options, rounds)
        .map_err(|e| format!("{e}"))?;
    Ok(host.bench)
}

/// The instructions one round of the bench runs, on a runner that counts
/// them: one round and three are run, and half the difference leaves out
/// what the bench does before its `measure`.
fn instructions(runner: &Runner, name: &str, seed: Option<u64>) -> Option<f64> {
    let export = format!("{}{name}", crate::codegen::BENCH_PREFIX);
    let work = |rounds| {
        let options = RunOptions {
            hash_seed: seed,
            ..RunOptions::default()
        };
        let (_, host) = runner.call_rounds(&export, &[], options, rounds).ok()?;
        host.work
    };
    let (one, three) = (work(1)?, work(3)?);
    Some(three.saturating_sub(one) as f64 / 2.0)
}

/// One more round of each bench that ran, in `traced`, the benches built
/// with trace points (SPEC §12.11): what its code did, to show where the
/// time goes. The call is the whole bench, so what it does before its
/// `measure` is there too. A bench that fails here is left out.
pub fn trace_benches(
    traced: &[u8],
    results: &[BenchResult],
    seed: Option<u64>,
) -> Result<Vec<crate::trace::TestRun>> {
    let runner = Runner::new(traced)?;
    let sites = super::sites(traced);
    let mut runs = Vec::new();
    for r in results.iter().filter(|r| r.now.is_ok()) {
        let export = format!("{}{}", crate::codegen::BENCH_PREFIX, r.name);
        let options = RunOptions {
            hash_seed: seed,
            trace: true,
            ..RunOptions::default()
        };
        let Ok((_, host)) = runner.call_rounds(&export, &[], options, 1) else {
            continue;
        };
        let Some(rec) = host.trace.as_ref() else {
            continue;
        };
        let end = rec.now();
        runs.push(crate::trace::TestRun {
            name: r.name.clone(),
            spans: crate::trace::all_spans(rec, &sites, end, None),
            start_unix_nanos: rec.start_unix_nanos,
            end_unix_nanos: rec.start_unix_nanos + end,
            failed: false,
        });
    }
    Ok(runs)
}

/// Finds how many rounds take `goal`, as Go's `testing` does: from one
/// round, each run's time says how many the next one tries.
fn calibrate(
    runner: &Runner,
    name: &str,
    goal: Duration,
    seed: Option<u64>,
) -> Result<i64, String> {
    // A first call is a cold one (the instance's memory, the caches), and on
    // a busy machine it alone can take the goal: measured, it would leave
    // the bench at one round, whatever one round costs warm.
    once(runner, name, 1, seed)?;
    let mut rounds = 1i64;
    let mut again = true;
    loop {
        let m = once(runner, name, rounds, seed)?;
        // One round that takes the goal is measured once more: a pause of
        // the machine in that round would otherwise decide the count.
        if m.time >= goal && rounds == 1 && std::mem::take(&mut again) {
            continue;
        }
        if m.time >= goal || rounds >= 1_000_000_000 {
            return Ok(rounds);
        }
        rounds = next_rounds(rounds, m.time, goal);
    }
}

/// How many rounds to try after `rounds`, which took `time`, less than
/// `goal`: a fifth more than would take the goal, so at least a fifth more
/// than now, however short a round is, and at most 100 times as many.
fn next_rounds(rounds: i64, time: Duration, goal: Duration) -> i64 {
    let per = time.as_nanos() as f64 / rounds as f64;
    // (No time at all gives infinity, which becomes the largest `i64`.)
    let want = (goal.as_nanos() as f64 / per * 1.2) as i64;
    want.clamp(rounds + 1, rounds.saturating_mul(100))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body of nothing takes a third of a nanosecond a round, or less: the
    /// count still reaches the goal in a few steps.
    #[test]
    fn a_round_of_no_time_is_calibrated_in_a_few_steps() {
        let goal = Duration::from_millis(10);
        for picos in [0, 1, 50, 300, 499, 500, 2_000, 3_000_000] {
            let mut rounds = 1i64;
            let mut steps = 0;
            loop {
                let time = Duration::from_nanos(rounds as u64 * picos / 1000);
                if time >= goal || rounds >= 1_000_000_000 {
                    break;
                }
                rounds = next_rounds(rounds, time, goal);
                steps += 1;
                assert!(steps < 10, "{picos} ps: still at {rounds} rounds");
            }
        }
    }
}

fn summarize(rounds: i64, mut samples: Vec<Measured>) -> Sample {
    samples.sort_by_key(|m| m.time);
    let per = |m: &Measured| m.time.as_nanos() as f64 / rounds as f64;
    let mid = &samples[samples.len() / 2];
    let quartiles = per(&samples[samples.len() * 3 / 4]) - per(&samples[samples.len() / 4]);
    Sample {
        rounds,
        ns: per(mid),
        objects: mid.objects as f64 / rounds as f64,
        bytes: mid.bytes as f64 / rounds as f64,
        spread: quartiles / 2.0 / per(mid).max(1e-9),
        instructions: None,
    }
}

/// Measures the benches whose names contain `filter`. With `before`, a
/// module saved earlier, each sample of a bench is taken from both modules
/// in turn, so that what else the machine does falls on both alike.
pub fn run_benches(
    wasm: &[u8],
    before: Option<&[u8]>,
    filter: &str,
    options: BenchOptions,
) -> Result<Vec<BenchResult>> {
    let now = Runner::new(wasm)?;
    let old = before.map(Runner::new).transpose()?;
    let old_names = before.map(bench_names).unwrap_or_default();
    let samples = options.samples.max(1);
    let goal = options.time / samples as u32;
    let mut out = Vec::new();
    for name in bench_names(wasm) {
        if !name.contains(filter) {
            continue;
        }
        let old = old.as_ref().filter(|_| old_names.contains(&name));
        let measure = || -> Result<(Sample, Option<Sample>), String> {
            let seed = options.hash_seed;
            let rounds = calibrate(&now, &name, goal, seed)?;
            let old_rounds = old.map(|o| calibrate(o, &name, goal, seed)).transpose()?;
            let (mut a, mut b) = (Vec::new(), Vec::new());
            for _ in 0..samples {
                if let (Some(o), Some(r)) = (old, old_rounds) {
                    b.push(once(o, &name, r, seed)?);
                }
                a.push(once(&now, &name, rounds, seed)?);
            }
            Ok((summarize(rounds, a), old_rounds.map(|r| summarize(r, b))))
        };
        out.push(match measure() {
            Ok((a, b)) => BenchResult {
                name,
                now: Ok(a),
                before: b.map(Ok),
            },
            Err(e) => BenchResult {
                name,
                now: Err(e),
                before: None,
            },
        });
    }
    // Counted once the timing is done, so that compiling the module again
    // for an engine with fuel takes nothing from it.
    count(&mut out, wasm, |r| r.now.as_mut().ok(), options.hash_seed)?;
    if let Some(before) = before {
        count(
            &mut out,
            before,
            |r| match &mut r.before {
                Some(Ok(s)) => Some(s),
                _ => None,
            },
            options.hash_seed,
        )?;
    }
    Ok(out)
}

/// Fills in the instructions of the samples `of` picks, with a runner of
/// `wasm` that counts them.
fn count(
    results: &mut [BenchResult],
    wasm: &[u8],
    of: impl Fn(&mut BenchResult) -> Option<&mut Sample>,
    seed: Option<u64>,
) -> Result<()> {
    if results.iter_mut().all(|r| of(r).is_none()) {
        return Ok(());
    }
    let runner = Runner::for_tests(wasm)?;
    for r in results.iter_mut() {
        let name = r.name.clone();
        if let Some(s) = of(r) {
            s.instructions = instructions(&runner, &name, seed);
        }
    }
    Ok(())
}

/// A time for a person: `12.3 ns`, `4.56 µs`, `7.8 ms`.
pub fn time_text(ns: f64) -> String {
    match ns {
        n if n < 1e3 => format!("{n:.1} ns"),
        n if n < 1e6 => format!("{:.2} µs", n / 1e3),
        n if n < 1e9 => format!("{:.2} ms", n / 1e6),
        n => format!("{:.2} s", n / 1e9),
    }
}

/// A count for one run of the body: whole, unless the runs differ.
fn count_text(x: f64) -> String {
    if (x - x.round()).abs() < 0.005 {
        format!("{x:.0}")
    } else {
        format!("{x:.2}")
    }
}

/// Instructions for the table: whole, or `-` where they were not counted.
fn instructions_text(x: Option<f64>) -> String {
    x.map_or("-".into(), count_text)
}

/// The table `ayu bench` prints. `same` says the module compared with is
/// byte for byte the one built now.
pub fn report(results: &[BenchResult], compared: bool, same: bool) -> String {
    let width = results
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(0)
        .max(5);
    let mut out = String::new();
    let pad = |name: &str| format!("{name}{}", " ".repeat(width - name.chars().count()));
    if compared {
        out += &format!(
            "{}  {:>10}  {:>10}  {:>7}  {:>15}  {:>17}  {:>25}\n",
            pad("bench"),
            "before",
            "after",
            "change",
            "objects",
            "bytes",
            "instructions"
        );
    } else {
        out += &format!(
            "{}  {:>10}  {:>6}  {:>9}  {:>9}  {:>12}  {:>11}\n",
            pad("bench"),
            "time",
            "±",
            "objects",
            "bytes",
            "instructions",
            "rounds"
        );
    }
    for r in results {
        let a = match &r.now {
            Ok(a) => a,
            Err(e) => {
                out += &format!("{}  failed: {e}\n", pad(&r.name));
                continue;
            }
        };
        if !compared {
            out += &format!(
                "{}  {:>10}  {:>5.1}%  {:>9}  {:>9}  {:>12}  {:>11}\n",
                pad(&r.name),
                time_text(a.ns),
                a.spread * 100.0,
                count_text(a.objects),
                count_text(a.bytes),
                instructions_text(a.instructions),
                a.rounds
            );
            continue;
        }
        let Some(Ok(b)) = &r.before else {
            out += &format!(
                "{}  {:>10}  {:>10}  {:>7}  {:>15}  {:>17}  {:>25}  not in the saved module\n",
                pad(&r.name),
                "",
                time_text(a.ns),
                "",
                count_text(a.objects),
                count_text(a.bytes),
                instructions_text(a.instructions)
            );
            continue;
        };
        let change = a.ns / b.ns.max(1e-9) - 1.0;
        let arrow = |x: f64, y: f64| {
            if count_text(x) == count_text(y) {
                count_text(y)
            } else {
                format!("{} -> {}", count_text(x), count_text(y))
            }
        };
        let instructions = if a.instructions == b.instructions {
            instructions_text(a.instructions)
        } else {
            format!(
                "{} -> {}",
                instructions_text(b.instructions),
                instructions_text(a.instructions)
            )
        };
        let note = if same {
            "  the same module"
        } else if change.abs() <= a.spread.max(b.spread) {
            "  within the samples' spread"
        } else {
            ""
        };
        out += &format!(
            "{}  {:>10}  {:>10}  {:>+6.1}%  {:>15}  {:>17}  {:>25}{note}\n",
            pad(&r.name),
            time_text(b.ns),
            time_text(a.ns),
            change * 100.0,
            arrow(b.objects, a.objects),
            arrow(b.bytes, a.bytes),
            instructions
        );
    }
    out
}

impl BenchResult {
    /// One line of `ayu bench --json`.
    pub fn to_json(&self) -> String {
        let sample = |s: &Result<Sample, String>| match s {
            Ok(s) => format!(
                "{{\"ns\":{:.3},\"objects\":{:.3},\"bytes\":{:.3},\"rounds\":{},\"spread\":{:.4}{}}}",
                s.ns,
                s.objects,
                s.bytes,
                s.rounds,
                s.spread,
                s.instructions
                    .map_or(String::new(), |i| format!(",\"instructions\":{i:.1}"))
            ),
            Err(e) => format!("{{\"error\":{}}}", crate::json::quote(e)),
        };
        let before = match &self.before {
            Some(b) => format!(",\"before\":{}", sample(b)),
            None => String::new(),
        };
        format!(
            "{{\"name\":{},\"now\":{}{before}}}",
            crate::json::quote(&self.name),
            sample(&self.now)
        )
    }
}

/// The metrics an export sends for each bench, with their units: one gauge
/// each, of one run of its `measure` (SPEC §12.11).
pub const METRICS: [(&str, &str, &str); 5] = [
    (
        "ayu.bench.duration",
        "ns",
        "The time one run of the bench's measure takes: the median sample",
    ),
    (
        "ayu.bench.objects",
        "{object}",
        "The objects one run of the bench's measure allocates",
    ),
    (
        "ayu.bench.bytes",
        "By",
        "The bytes one run of the bench's measure allocates",
    ),
    (
        "ayu.bench.spread",
        "1",
        "Half the range of the middle half of the samples, over the median",
    ),
    (
        "ayu.bench.instructions",
        "{instruction}",
        "The instructions one run of the bench's measure runs: the same on every machine",
    ),
];

/// The benches measured now, as OTLP/JSON metrics (SPEC §12.11): for each of
/// [`METRICS`], a gauge with a point for each bench that ran, at
/// `time_unix_nanos`, named by its `ayu.bench.name`. What a bench measured
/// before (`--compare`) is not sent, and neither is a bench that failed.
pub fn otlp_metrics_json(
    results: &[BenchResult],
    service: &str,
    time_unix_nanos: u64,
    otel: crate::semconv::Otel,
) -> String {
    use crate::json::quote;
    use crate::semconv::Name;
    let attr = |name: Name, v: &str| -> String {
        otel.keys(name)
            .into_iter()
            .map(|k| {
                format!(
                    "{{\"key\":{},\"value\":{{\"stringValue\":{}}}}}",
                    quote(k),
                    quote(v)
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let ran: Vec<(&str, &Sample)> = results
        .iter()
        .filter_map(|r| Some((r.name.as_str(), r.now.as_ref().ok()?)))
        .collect();
    let metrics: Vec<String> = METRICS
        .iter()
        .enumerate()
        .map(|(i, (name, unit, description))| {
            let points: Vec<String> = ran
                .iter()
                .filter_map(|(bench, s)| {
                    // A bench whose instructions were not counted has no
                    // point of them.
                    let value = [Some(s.ns), Some(s.objects), Some(s.bytes), Some(s.spread), s.instructions][i]?;
                    Some(format!(
                        "{{\"attributes\":[{}],\"timeUnixNano\":\"{time_unix_nanos}\",\"asDouble\":{}}}",
                        attr(Name::BenchName, bench),
                        if value.is_finite() { value } else { 0.0 }
                    ))
                })
                .collect();
            format!(
                "{{\"name\":{},\"unit\":{},\"description\":{},\"gauge\":{{\"dataPoints\":[{}]}}}}",
                quote(name),
                quote(unit),
                quote(description),
                points.join(",")
            )
        })
        .collect();
    format!(
        "{{\"resourceMetrics\":[{{\"resource\":{{\"attributes\":[{}]}},\"scopeMetrics\":[{{\"scope\":{{\"name\":\"ayu\",\"version\":\"{}\"}},\"metrics\":[{}],\"schemaUrl\":{schema}}}],\"schemaUrl\":{schema}}}]}}",
        attr(Name::ServiceName, service),
        env!("AYU_VERSION"),
        metrics.join(","),
        schema = quote(&otel.version.schema_url()),
    )
}
