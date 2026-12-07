//! The `ayu:scale` imports of the prelude's `assert_scales` (SPEC §12.2):
//! the work a call does, counted in instructions with Wasmtime's fuel, at
//! three sizes, and whether it grows faster than the program says.
//!
//! Counting is deterministic: the same module and input run the same
//! instructions on every machine, so the assertion never depends on how
//! busy the machine is. Fuel is on in the engines of `ayu test`
//! ([`super::Runner::for_tests`]), which also stops a thread that runs more
//! than `--max-work` instructions (see [`out_of_work`]); `ayu run` has none.

use super::Host;
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker, Store};

/// The fuel of a store with no limit: more than any run uses.
pub(super) const FUEL: u64 = i64::MAX as u64;

/// How many instructions one thread of a test may run unless `ayu test
/// --max-work` says (SPEC §12.2): a test that runs longer probably loops
/// forever. The largest test in the repository runs about a tenth of it.
/// Only the test runner uses it, which a runner without a compiler leaves out.
#[cfg(feature = "runner")]
pub const MAX_WORK: u64 = 50_000_000_000;

/// How much more than the growth class's own ratio the work may grow.
pub const SLACK: f64 = 1.5;

/// The sizes are `n`, `FACTOR * n` and `FACTOR * FACTOR * n`.
pub const FACTOR: i64 = 4;

/// What one thread's `assert_scales` has measured so far.
#[derive(Debug, Default)]
pub struct Scaling {
    /// Instructions run before the fuel was last set, and how much it was
    /// set to: the instructions run so far are `before + (set - left)`.
    before: u64,
    set: u64,
    /// The class being checked (`Growth`, as the prelude numbers it).
    growth: i64,
    sizes: [i64; 3],
    work: [u64; 3],
    /// The step being measured: 0, 1 or 2.
    step: usize,
    /// Why the assertion failed, for the run's failure.
    pub(super) failure: Option<String>,
    /// The instructions run when the step being measured started.
    started: Option<u64>,
    /// In the last step: the most it may run, past which the host stops it.
    limit: Option<u64>,
    /// The most this thread may run in all ([`MAX_WORK`]).
    cap: u64,
    /// Later schedules of `ayu test --explore` and `--systematic` do not
    /// measure again: the first one did.
    pub(super) skip: bool,
}

impl Scaling {
    /// The fuel left for the rest of the thread's run, after `done`.
    fn rest(&self, done: u64) -> u64 {
        self.cap.saturating_sub(done)
    }

    /// The message of a run stopped by fuel in the last step, which ran
    /// more than the class allows.
    pub(super) fn stopped(&self) -> Option<String> {
        let limit = self.limit?;
        let [n1, n2, n3] = self.sizes;
        let [w1, w2, _] = self.work;
        Some(format!(
            "grows faster than {}: {} -> {} instructions, {} -> {}, {} -> more than {} (stopped there: {} allows no more)",
            class_name(self.growth),
            num(n1 as u64),
            num(w1),
            num(n2 as u64),
            num(w2),
            num(n3 as u64),
            num(limit),
            class_name(self.growth),
        ))
    }
}

/// Gives a new store its fuel, `cap` instructions (or as good as no limit),
/// if its engine counts it.
pub(super) fn fill(store: &mut Store<Host>, cap: Option<u64>) {
    let cap = cap.unwrap_or(FUEL).min(FUEL);
    if store.set_fuel(cap).is_ok() {
        let s = &mut store.data_mut().scale;
        s.before = 0;
        s.set = cap;
        s.cap = cap;
    }
}

/// The instructions a store has run, if its engine counts them.
pub(super) fn work_of(store: &Store<Host>) -> Option<u64> {
    let left = store.get_fuel().ok()?;
    let s = &store.data().scale;
    Some(s.before + s.set.saturating_sub(left))
}

/// Why a thread stopped, if it ran out of fuel: it ran more than its
/// `--max-work` (a run stopped by `assert_scales` says why itself).
pub(super) fn out_of_work(e: &wasmtime::Error, host: &Host) -> Option<String> {
    let s = &host.scale;
    (e.downcast_ref::<wasmtime::Trap>() == Some(&wasmtime::Trap::OutOfFuel) && s.limit.is_none())
        .then(|| {
            format!(
                "did more than {} instructions of work, and was stopped: it may loop forever (raise the limit with `ayu test --max-work N`)",
                num(s.cap)
            )
        })
}

/// The instructions this thread has run, or `None` if its engine does not
/// count them.
fn done(caller: &Caller<'_, Host>) -> Option<u64> {
    let left = caller.get_fuel().ok()?;
    let s = &caller.data().scale;
    Some(s.before + s.set.saturating_sub(left))
}

/// Sets the fuel left to `fuel`, keeping the count of what was run.
fn refill(caller: &mut Caller<'_, Host>, fuel: u64) -> wasmtime::Result<()> {
    let now = done(caller).unwrap_or(0);
    caller.set_fuel(fuel)?;
    let s = &mut caller.data_mut().scale;
    s.before = now;
    s.set = fuel;
    Ok(())
}

/// A failure of `assert_scales`, with where it was called, from the call
/// path of the trap: `assert_scales failed in test "parse": grows ...`.
pub(super) fn failed(why: &str, e: &wasmtime::Error) -> String {
    let caller = e.downcast_ref::<wasmtime::WasmBacktrace>().and_then(|bt| {
        let names: Vec<&str> = bt.frames().iter().filter_map(|f| f.func_name()).collect();
        let at = names.iter().position(|n| n.starts_with("assert_scales"))?;
        names.get(at + 1).copied()
    });
    match caller {
        Some(c) => format!("assert_scales failed in {c}: {why}"),
        None => format!("assert_scales failed: {why}"),
    }
}

pub(super) fn class_name(growth: i64) -> &'static str {
    match growth {
        0 => "constant",
        1 => "logarithmic",
        2 => "linear",
        3 => "n log n",
        _ => "quadratic",
    }
}

/// How many times the work added from the second size to the third is
/// that added from the first to the second, for work that grows exactly as
/// the class says, at sizes from `n`.
pub fn expected_ratio(growth: i64, n: i64) -> f64 {
    let k = FACTOR as f64;
    match growth {
        0 => 0.0,
        1 => 1.0,
        2 => k,
        3 => {
            let f = |x: f64| x * x.ln();
            let n = n as f64;
            (f(k * k * n) - f(k * n)) / (f(k * n) - f(n))
        }
        _ => k * k,
    }
}

/// The most the third size may add to the second's work: the class's ratio
/// with [`SLACK`] times what the second added to the first, and the work
/// at the first size, so that a step (a table that grows, a tree one level
/// deeper) does not fail work that grows as it should.
pub fn allowed_added(growth: i64, n: i64, work: [u64; 2]) -> f64 {
    let [w1, w2] = work;
    let added = w2.saturating_sub(w1) as f64;
    SLACK * expected_ratio(growth, n) * added + w1 as f64
}

/// Whether work measured at `n`, `4n` and `16n` grows as `growth` allows,
/// and if not, why.
pub fn verdict(growth: i64, sizes: [i64; 3], work: [u64; 3]) -> Result<(), String> {
    let [n1, n2, n3] = sizes;
    let [w1, w2, w3] = work;
    let added = w3 as f64 - w2 as f64;
    let allowed = allowed_added(growth, n1, [w1, w2]);
    if added <= allowed {
        return Ok(());
    }
    let class = class_name(growth);
    let ratio = SLACK * expected_ratio(growth, n1);
    let first = w2 as f64 - w1 as f64;
    let why = if ratio > 0.0 && first > 0.0 {
        format!(
            "from {} to {} it added x{:.1} what it added from {} to {}, where {class} allows x{}",
            num(n2 as u64),
            num(n3 as u64),
            added / first,
            num(n1 as u64),
            num(n2 as u64),
            short(ratio),
        )
    } else {
        format!(
            "from {} to {} it added {} instructions, where {class} allows {}",
            num(n2 as u64),
            num(n3 as u64),
            num(added as u64),
            num(allowed as u64),
        )
    };
    Err(format!(
        "grows faster than {class}: {} -> {} instructions, {} -> {}, {} -> {}: {why}",
        num(n1 as u64),
        num(w1),
        num(n2 as u64),
        num(w2),
        num(n3 as u64),
        num(w3),
    ))
}

/// `1234567` as `1,234,567`.
fn num(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A ratio as short as it can be said: `6`, `7.3`.
fn short(x: f64) -> String {
    if (x - x.round()).abs() < 0.05 {
        format!("{}", x.round())
    } else {
        format!("{x:.1}")
    }
}

/// Links the `ayu:scale` imports.
pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    let m = crate::codegen::SCALE_MODULE;
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(m, "scale_counting", |caller: Caller<'_, Host>| {
            if caller.data().scale.skip {
                return Ok(0);
            }
            match done(&caller) {
                Some(_) => Ok(1),
                None => Err(err!(
                    "assert_scales counts the instructions a call runs, which only `ayu test` does: this host does not count them"
                )),
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "scale_start",
            |mut caller: Caller<'_, Host>, growth: i64, step: i64, n: i64| {
                if !(0..3).contains(&step) {
                    return Err(err!("assert_scales: no step {step}"));
                }
                if step == 0 && n < 1 {
                    return Err(err!("assert_scales: `from:` is {n}; it must be at least 1"));
                }
                let step = step as usize;
                {
                    let s = &mut caller.data_mut().scale;
                    s.growth = growth;
                    s.step = step;
                    s.sizes[step] = n;
                    s.limit = None;
                }
                // The last step stops once it has run more than it may: a
                // loop that grows much faster than allowed does not have to
                // run to its end to fail.
                if step == 2 && caller.data().tid == 0 {
                    let s = &caller.data().scale;
                    let most = allowed_added(growth, s.sizes[0], [s.work[0], s.work[1]]);
                    let limit = (s.work[1] as f64 + most).min(FUEL as f64 / 2.0) as u64;
                    // A margin for the calls on the way in and out. Past
                    // the thread's `--max-work`, that is what stops it.
                    let rest = s.rest(done(&caller).unwrap_or(0));
                    if limit + 1000 < rest {
                        refill(&mut caller, limit + 1000)?;
                        caller.data_mut().scale.limit = Some(limit);
                    }
                }
                let now = done(&caller).unwrap_or(0);
                caller.data_mut().scale.started = Some(now);
                Ok(())
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "scale_stop", |mut caller: Caller<'_, Host>| {
            let now = done(&caller).unwrap_or(0);
            let limited = caller.data().scale.limit.is_some();
            if limited {
                let rest = caller.data().scale.rest(now);
                refill(&mut caller, rest)?;
            }
            let s = &mut caller.data_mut().scale;
            s.limit = None;
            let Some(started) = s.started.take() else {
                return Err(err!("assert_scales: a step stopped that did not start"));
            };
            s.work[s.step] = now - started;
            if s.step == 2
                && let Err(why) = verdict(s.growth, s.sizes, s.work)
            {
                s.failure = Some(why.clone());
                return Err(err!("{why}"));
            }
            Ok(())
        })
        .map_err(e)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(num(0), "0");
        assert_eq!(num(999), "999");
        assert_eq!(num(1000), "1,000");
        assert_eq!(num(1234567), "1,234,567");
    }

    #[test]
    fn work_that_grows_as_declared_passes() {
        let at = |f: &dyn Fn(f64) -> f64, n: i64| {
            [n, 4 * n, 16 * n].map(|x| (100.0 + f(x as f64)) as u64)
        };
        let n = 1000;
        let sizes = [n, 4 * n, 16 * n];
        let lin = |x: f64| 30.0 * x;
        let nlogn = |x: f64| 5.0 * x * x.ln();
        let quad = |x: f64| x * x;
        let log = |x: f64| 20.0 * x.ln();
        assert!(verdict(2, sizes, at(&lin, n)).is_ok());
        assert!(verdict(3, sizes, at(&nlogn, n)).is_ok());
        assert!(verdict(4, sizes, at(&quad, n)).is_ok());
        assert!(verdict(1, sizes, at(&log, n)).is_ok());
        assert!(verdict(0, sizes, at(&|_| 50.0, n)).is_ok());
        // Faster than declared fails.
        assert!(verdict(2, sizes, at(&quad, n)).is_err());
        assert!(verdict(1, sizes, at(&lin, n)).is_err());
        assert!(verdict(0, sizes, at(&lin, n)).is_err());
        assert!(verdict(4, sizes, at(&|x| x * x * x / 1000.0, n)).is_err());
        let why = verdict(2, sizes, at(&quad, n)).unwrap_err();
        assert!(
            why.starts_with("grows faster than linear: 1,000 -> "),
            "{why}"
        );
        assert!(why.contains("linear allows x6"), "{why}");
    }
}
