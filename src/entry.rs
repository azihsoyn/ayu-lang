//! How a program's `main` ends (SPEC §6.1, "Exit status"). `main` may
//! return nothing (the status is 0), an `Int` (the status, from 0 to 255),
//! or a `Result[(), String]` (0, or the error on standard error and 1).
//!
//! For the last, the compiler adds `ayu_main_status`, which calls `main`
//! and makes the status ([`crate::package`]); a run calls it in place of
//! `main`. The build says which in the custom section `ayu:main`, which an
//! executable keeps with its precompiled code, so the runner knows without
//! the module's exports.

use crate::typeck::TProgram;
use crate::types::Types;

/// The custom section that says how `main` ends.
pub const SECTION: &str = "ayu:main";

/// What a run calls for a `main` that returns a `Result`.
pub const STATUS_EXPORT: &str = "ayu_main_status";

/// What `main` returns that makes the exit status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    /// An `Int`: the status.
    Int,
    /// A `Result[(), String]`, which [`STATUS_EXPORT`] makes a status.
    Result,
}

impl Ends {
    /// How the main package's `main` in `program` ends; `None` when it
    /// returns nothing or something that is not a status.
    pub fn of_program(program: &TProgram) -> Option<Ends> {
        if program.funcs.iter().any(|f| f.name == STATUS_EXPORT) {
            return Some(Ends::Result);
        }
        program
            .funcs
            .iter()
            .find(|f| f.name == "main" && f.package.is_empty() && !f.prelude && f.params.is_empty())
            .filter(|f| f.ret == Types::INT)
            .map(|_| Ends::Int)
    }

    pub fn encode(self) -> &'static str {
        match self {
            Ends::Int => "int",
            Ends::Result => "result",
        }
    }

    /// What the section of `wasm` says, or `None` without one (a module
    /// built by hand, or before exit statuses).
    pub fn of_module(wasm: &[u8]) -> Option<Ends> {
        match crate::peers::section_text(wasm, SECTION).ok()??.as_str() {
            "int" => Some(Ends::Int),
            "result" => Some(Ends::Result),
            _ => None,
        }
    }
}

/// The function a run of `name` calls: [`STATUS_EXPORT`] for a `main`
/// that returns a `Result`, else `name`.
pub fn entry(name: &str, ends: Option<Ends>) -> &str {
    if name == "main" && ends == Some(Ends::Result) {
        STATUS_EXPORT
    } else {
        name
    }
}

/// The exit status of a run of `entry` that returned `result`; `None` when
/// what it returned is not a status (a function other than `main`, which
/// `ayu run` names and prints the result of).
pub fn status(entry: &str, ends: Option<Ends>, result: Option<i64>) -> Option<Result<i32, String>> {
    let is_status = entry == STATUS_EXPORT || (entry == "main" && ends == Some(Ends::Int));
    if entry != "main" && !is_status {
        return None;
    }
    if !is_status {
        return Some(Ok(0));
    }
    let v = result.unwrap_or(0);
    Some(u8::try_from(v).map(i32::from).map_err(|_| {
        format!("main returned {v}, which is not an exit status: one is from 0 to 255")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses() {
        assert_eq!(entry("main", Some(Ends::Result)), STATUS_EXPORT);
        assert_eq!(entry("main", Some(Ends::Int)), "main");
        assert_eq!(status("main", Some(Ends::Int), Some(3)), Some(Ok(3)));
        assert_eq!(status("main", None, None), Some(Ok(0)));
        assert_eq!(status("main", None, Some(704)), Some(Ok(0)));
        assert_eq!(status(STATUS_EXPORT, None, Some(1)), Some(Ok(1)));
        assert_eq!(status("helper", None, Some(5)), None);
        assert!(status("main", Some(Ends::Int), Some(256)).unwrap().is_err());
        assert!(status("main", Some(Ends::Int), Some(-1)).unwrap().is_err());
    }
}
