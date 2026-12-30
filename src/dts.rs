//! The types of a JavaScript library, from the TypeScript declaration file
//! beside it (SPEC §10.4): `vendor/chart.d.ts` of `vendor/chart.js`. A
//! program that is checked is gone over once more, for what it does with the
//! library's values: a member that is not there, an option of another name, a
//! text where a number goes ([`check`]).
//!
//! It is no TypeScript compiler. It answers one question, whether a type has a
//! member of a name and of what type ([`types`]), and what it does not
//! understand is not known, which is never an error.

mod check;
mod read;
mod types;

pub use check::{Uses, check};

/// Whether a file of this name may be a library's type definitions.
pub fn is_file(name: &str) -> bool {
    [".d.ts", ".d.mts"].iter().any(|e| name.ends_with(e))
}
