//! The `Clock`, `Random` and `Env` imports. Every result the program reads
//! is recorded, and a replay answers from the recording: it reads no clock.
//! Under `ayu test` time is virtual (SPEC §8.5): the clocks read the
//! deterministic scheduler's, or the run's own, which only sleeps move.

use super::Data;
use super::cancel::{Cancel, deadline_clock};
use super::memory::{link_take, string_arg};
use super::record::{host_call, leaving_call, left, nothing, replaying, stopper, value};
use super::sched::sched_of;
use crate::replay::{Arg, Asked};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::sync::atomic::Ordering;
use wasmtime::{Caller, Linker};

/// The virtual clock, in nanoseconds, if the run's time is virtual: the
/// deterministic scheduler's, or that of a test run without threads.
fn virtual_ns<T: Data>(caller: &mut Caller<'_, T>) -> Option<u64> {
    if let Some((sched, _)) = sched_of(caller) {
        return Some(sched.now());
    }
    let clock = caller.data_mut().host().virtual_clock.as_ref()?;
    Some(clock.load(Ordering::SeqCst))
}

/// Links the `ayu:clock`, `ayu:random` and `ayu:env` imports.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    use std::time::{Duration, Instant};
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            "ayu:clock",
            "now",
            move |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                let virtual_ns = virtual_ns(&mut caller);
                let o = host_call(&mut caller, "clock.now", nothing, || {
                    // Nanoseconds since 1970, which is what a `Time` holds.
                    if let Some(ns) = virtual_ns {
                        let ns = i64::try_from(ns).unwrap_or(i64::MAX);
                        return value(super::VIRTUAL_EPOCH_NS.saturating_add(ns));
                    }
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default();
                    value(i64::try_from(now.as_nanos()).unwrap_or(i64::MAX))
                })?;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:clock",
            "unique",
            move |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                let reading = unique_now(&mut caller);
                let o = host_call(&mut caller, "clock.unique", nothing, || value(reading))?;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:clock",
            "monotonic",
            move |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                // The clock's zero: the first read of it, by any thread of any run.
                static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
                let virtual_ns = virtual_ns(&mut caller);
                let o = host_call(
                    &mut caller,
                    "clock.monotonic",
                    nothing,
                    || match virtual_ns {
                        Some(ns) => value(i64::try_from(ns).unwrap_or(i64::MAX)),
                        None => value(START.elapsed().as_nanos() as i64),
                    },
                )?;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:clock",
            "sleep",
            // `sleep(d)`: `d` in nanoseconds.
            |mut caller: Caller<'_, T>, ns: i64| -> wasmtime::Result<()> {
                let ns = ns.max(0) as u64;
                // A replay does not wait: what the program saw next is recorded.
                if replaying(&mut caller) {
                    return Ok(());
                }
                let stop = stopper(&mut caller);
                let cancel = Cancel::of(&mut caller);
                // The deterministic scheduler's time is virtual: the thread
                // waits for the clock to reach its time, while others run.
                if let Some((sched, me)) = sched_of(&mut caller) {
                    let until = sched.now().saturating_add(ns);
                    while !cancel.is_set() && sched.now() < until {
                        if sched.sleep(me, until).is_err() {
                            break;
                        }
                    }
                    return Ok(());
                }
                // A test run without threads: the clock moves at once.
                if let Some(clock) = &caller.data_mut().host().virtual_clock {
                    clock.fetch_add(ns, Ordering::SeqCst);
                    return Ok(());
                }
                // In slices, so that the task's cancellation ends the wait.
                // On greent only the green thread waits, on greent's timer.
                let now = Instant::now();
                let until = now
                    .checked_add(Duration::from_nanos(ns))
                    .unwrap_or(now + Duration::from_secs(365 * 24 * 3600));
                while !stop() && !cancel.is_set() {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    T::sleep(&mut caller, left.min(Duration::from_millis(10)))?;
                }
                Ok(())
            },
        )
        .map_err(e)?;
    // A school's deadline, and whether one passed (SPEC §8.2). Not recorded:
    // they are not the program's own reads of the clock.
    linker
        .func_wrap(
            "ayu:clock",
            "deadline",
            // `school(deadline: d)`: `d` in nanoseconds.
            |mut caller: Caller<'_, T>, ns: i64| -> i64 {
                let sched = sched_of(&mut caller).map(|(s, _)| s);
                let at = deadline_clock(sched.as_deref())
                    .saturating_add(ns.max(0))
                    .max(1); // 0 is no deadline
                if let Some(s) = sched {
                    s.add_deadline(at as u64);
                }
                at
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:clock",
            "passed",
            |mut caller: Caller<'_, T>, at: i64| -> i32 {
                let sched = sched_of(&mut caller).map(|(s, _)| s);
                i32::from(deadline_clock(sched.as_deref()) >= at)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:random",
            "bits",
            move |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                let bits = random_bits(&mut caller)?;
                let o = host_call(&mut caller, "random.bits", nothing, || value(bits))?;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    // The same bits, for key material: a recording leaves them out, and a
    // replay asks for them (SPEC §12.8, "Secrets").
    linker
        .func_wrap(
            "ayu:random",
            "secure_bits",
            move |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                let bits = random_bits(&mut caller)?;
                let o = host_call(&mut caller, "random.secure", nothing, || value(bits))?;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:env",
            "arg_count",
            move |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                let n = caller.data_mut().host().args().len() as i64;
                Ok(host_call(&mut caller, "env.arg_count", nothing, || value(n))?.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:env",
            "arg",
            |mut caller: Caller<'_, T>, i: i64| -> wasmtime::Result<i64> {
                let arg = usize::try_from(i)
                    .ok()
                    .and_then(|i| caller.data_mut().host().args().get(i).cloned())
                    .unwrap_or_default();
                leaving_call(
                    &mut caller,
                    "env.arg",
                    || Asked::new(&[Arg::Int(i)]),
                    || left(Ok(arg.into_bytes())),
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:env",
            "list",
            |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                let over: Vec<(String, String)> =
                    caller.data_mut().host().env().unwrap_or_default().to_vec();
                leaving_call(&mut caller, "env.list", nothing, || {
                    // Only what is UTF-8 text, as `String`s are; sorted, so
                    // the order is the same on every host. A test's own
                    // variables are over the process's.
                    let mut vars: Vec<(String, String)> = std::env::vars_os()
                        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                        .filter(|(k, _)| !over.iter().any(|(o, _)| o == k))
                        .collect();
                    vars.extend(over.iter().cloned());
                    vars.sort();
                    let text: Vec<String> = vars.into_iter().flat_map(|(k, v)| [k, v]).collect();
                    left(Ok(text.join("\0").into_bytes()))
                })
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:env",
            "lookup",
            |mut caller: Caller<'_, T>, name: i32| -> wasmtime::Result<i64> {
                let name = string_arg(&mut caller, name);
                let over = caller
                    .data_mut()
                    .host()
                    .env()
                    .and_then(|e| e.iter().find(|(k, _)| *k == name))
                    .map(|(_, v)| v.clone());
                leaving_call(
                    &mut caller,
                    "env.lookup",
                    || Asked::new(&[Arg::Text(&name)]),
                    || match over.clone().map(Ok).unwrap_or_else(|| std::env::var(&name)) {
                        Ok(v) => left(Ok(v.into_bytes())),
                        Err(_) => value(-1),
                    },
                )
            },
        )
        .map_err(e)?;
    link_take(linker, "ayu:env")
}

/// What `unique_now_ns` answers (SPEC §6.1): the time, or one past the
/// last answer if that is greater. A real run keeps the last for the
/// process; a run whose time is virtual keeps its own, in the
/// deterministic scheduler or its host, so a test does not see another's.
fn unique_now<T: Data>(caller: &mut Caller<'_, T>) -> i64 {
    let virtual_ns = virtual_ns(caller);
    let reading = match virtual_ns {
        Some(ns) => super::VIRTUAL_EPOCH_NS.saturating_add(i64::try_from(ns).unwrap_or(i64::MAX)),
        None => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            i64::try_from(now.as_nanos()).unwrap_or(i64::MAX)
        }
    };
    if let Some((sched, _)) = sched_of(caller) {
        return sched.unique(reading);
    }
    if virtual_ns.is_some() {
        let host = caller.data_mut().host();
        host.last_unique = super::after_last(host.last_unique, reading);
        return host.last_unique;
    }
    static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN);
    let mut last = LAST.load(Ordering::SeqCst);
    loop {
        let next = super::after_last(last, reading);
        match LAST.compare_exchange_weak(last, next, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return next,
            Err(now) => last = now,
        }
    }
}

/// 64 random bits (SPEC §6.1): from the operating system's secure random
/// source, or in a test from its stream, which its seed fixes (§8.5). (A
/// replay does not use them: it answers what was recorded.)
fn random_bits<T: Data>(caller: &mut Caller<'_, T>) -> wasmtime::Result<i64> {
    if let Some((sched, _)) = sched_of(caller) {
        return Ok(sched.random_u64() as i64);
    }
    if let Some(stream) = &caller.data_mut().host().test_random {
        let at = stream.fetch_add(super::GOLDEN_GAMMA, Ordering::SeqCst);
        return Ok(super::mix64(at.wrapping_add(super::GOLDEN_GAMMA)) as i64);
    }
    let bits =
        getrandom::u64().map_err(|e| err!("the operating system gave no random bits: {e}"))?;
    Ok(bits as i64)
}
