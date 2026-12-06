//! The `ayu:bench` imports that a `bench` block's `measure { ... }` calls
//! (SPEC §12.11). `ayu bench` itself is in [`super::benching`].

use super::Host;
use anyhow::{Result, anyhow};
use std::time::{Duration, Instant};
use wasmtime::{Caller, Linker};

/// What one call of a `bench` block measured.
#[derive(Debug, Default, Clone, Copy)]
pub struct Measured {
    /// How many times `measure` was to run its body, and did.
    pub rounds: i64,
    pub(super) started: Option<Instant>,
    /// From `start` to `stop`.
    pub time: Duration,
    /// What the body's runs allocated together.
    pub objects: i64,
    pub bytes: i64,
}

/// Links the `ayu:bench` imports.
pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            crate::codegen::BENCH_MODULE,
            "start",
            |mut caller: Caller<'_, Host>| -> i64 {
                let b = &mut caller.data_mut().bench;
                b.rounds = b.rounds.max(1);
                // The last thing before the program goes on.
                b.started = Some(Instant::now());
                b.rounds
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            crate::codegen::BENCH_MODULE,
            "stop",
            |mut caller: Caller<'_, Host>, objects: i64, bytes: i64, _word: i64| {
                let now = Instant::now();
                let b = &mut caller.data_mut().bench;
                if let Some(start) = b.started.take() {
                    b.time = now - start;
                    b.objects = objects;
                    b.bytes = bytes;
                }
            },
        )
        .map_err(e)?;
    Ok(())
}
