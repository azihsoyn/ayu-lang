//! The `ayu:gen` imports of the prelude's `Arbitrary` (SPEC §12.2): the
//! choices the inputs of a `for` test are made of.
//!
//! A run is given a list of choices to replay and, past its end, either
//! makes new ones from a seed or answers 0, the simplest. It records the
//! choices it made, so that the test runner can replay a failing run, and
//! make its inputs smaller by trying fewer or smaller choices
//! ([`super::testing`]).

use super::Host;
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::sync::Arc;
use wasmtime::{Caller, Linker};

/// The most choices one run makes; past them every choice is 0, which ends
/// whatever is being made.
pub const MAX_CHOICES: usize = 1 << 16;

/// The choices a run of a `for` test is given (see [`super::RunOptions`]).
#[derive(Debug, Clone, Default)]
pub struct Choices {
    /// Replayed first, each made smaller than its bound if it is not.
    pub prefix: Vec<u64>,
    /// Makes the choices past the prefix; without it they are 0.
    pub seed: Option<u64>,
    /// Ask the inputs for their text, to show a failure.
    pub show: bool,
}

/// One run's side of the choices.
#[derive(Debug, Default)]
pub struct Generated {
    given: Option<Arc<Choices>>,
    rng: u64,
    /// The choices this run made, in order.
    pub made: Vec<u64>,
    /// Each input's text, `xs = [1, 2]`, when they were asked for.
    pub inputs: Vec<String>,
    /// The test runs once (`gen_once`): it measures `cost`.
    pub once: bool,
    text: Vec<char>,
    /// The calls whose arguments were recorded (`gen_record`, which `ayu
    /// diff --inputs --from` puts in the functions it compares): each the
    /// function's number, then each argument as a program writes it.
    pub recorded: Vec<Vec<String>>,
    /// The call being recorded, and its argument being written.
    call: Vec<String>,
    arg: String,
    /// How many calls of each function were asked to be recorded.
    asked: std::collections::HashMap<i64, u32>,
}

/// The most calls of one function a run records: a function called in a
/// loop gives its first ones.
pub const RECORDED_PER_RUN: u32 = 16;

/// The longest text of one recorded call's arguments; a longer call is left
/// out.
pub const RECORDED_TEXT: usize = 2000;

impl Generated {
    pub(super) fn new(given: Option<Arc<Choices>>) -> Generated {
        let rng = given.as_ref().and_then(|c| c.seed).unwrap_or(0);
        Generated {
            given,
            rng: super::mix64(rng ^ 0x3c6e_f372_fe94_f82b),
            ..Generated::default()
        }
    }

    fn draw(&mut self, below: u64) -> u64 {
        let i = self.made.len();
        let given = self.given.as_ref().expect("checked by the caller");
        let c = if i >= MAX_CHOICES {
            0
        } else if let Some(&c) = given.prefix.get(i) {
            c.min(below - 1)
        } else if given.seed.is_some() {
            // SplitMix64.
            self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
            super::mix64(self.rng) % below
        } else {
            0
        };
        self.made.push(c);
        c
    }
}

/// Links the `ayu:gen` imports.
pub(super) fn link(linker: &mut Linker<Host>) -> Result<()> {
    let m = crate::codegen::GEN_MODULE;
    let e = |e: wasmtime::Error| anyhow!("{e}");
    let outside =
        || err!("inputs are generated only for a `for` test, which `ayu test` runs (SPEC §12.2)");
    linker
        .func_wrap(
            m,
            "gen_draw",
            move |mut caller: Caller<'_, Host>, below: i64| {
                let g = &mut caller.data_mut().inputs;
                if g.given.is_none() {
                    return Err(outside());
                }
                if below < 1 {
                    return Err(err!("gen_draw: no choice below {below}"));
                }
                Ok(g.draw(below as u64) as i64)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "gen_once", move |mut caller: Caller<'_, Host>| {
            let g = &mut caller.data_mut().inputs;
            if g.given.is_none() {
                return Err(outside());
            }
            g.once = true;
            Ok(())
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "gen_showing",
            move |caller: Caller<'_, Host>| match &caller.data().inputs.given {
                Some(c) => Ok(c.show as i32),
                None => Err(outside()),
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "gen_text", |mut caller: Caller<'_, Host>, c: i64| {
            let g = &mut caller.data_mut().inputs;
            if c < 0 {
                let text = std::mem::take(&mut g.text);
                g.inputs.push(text.into_iter().collect());
            } else {
                g.text.push(char::from_u32(c as u32).unwrap_or('\u{fffd}'));
            }
            Ok(())
        })
        .map_err(e)?;
    // Recording the arguments of calls, in any test (`ayu diff --inputs
    // --from`): whether one more call of function `f` is wanted, then its
    // number and arguments, a character at a time.
    linker
        .func_wrap(
            m,
            "gen_recording",
            |mut caller: Caller<'_, Host>, f: i64| {
                let asked = caller.data_mut().inputs.asked.entry(f).or_insert(0);
                *asked += 1;
                Ok((*asked <= RECORDED_PER_RUN) as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "gen_recorded", |mut caller: Caller<'_, Host>, c: i64| {
            let g = &mut caller.data_mut().inputs;
            match c {
                // An argument ends.
                -1 => {
                    let arg = std::mem::take(&mut g.arg);
                    g.call.push(arg);
                }
                // The call ends.
                -2 => {
                    let call = std::mem::take(&mut g.call);
                    if call.iter().map(String::len).sum::<usize>() <= RECORDED_TEXT {
                        g.recorded.push(call);
                    }
                }
                // Past the longest kept, the call is left out anyway.
                _ if g.arg.len() > RECORDED_TEXT => {}
                c => g.arg.push(char::from_u32(c as u32).unwrap_or('\u{fffd}')),
            }
            Ok(())
        })
        .map_err(e)?;
    Ok(())
}
