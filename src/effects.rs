//! Capabilities (SPEC §6.1).
//!
//! A function's signature lists the capabilities it may use after `with`. A
//! function without a `with` clause is pure. Calling a function, or a builtin,
//! requires the caller to declare every capability the callee needs.
//!
//! `Panic` and `Diverge` are reserved: they will be tracked once the verifier
//! can rule out traps and non-termination; until then they are not inferred.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Effect {
    Stdio,
    Fs,
    Net,
    Clock,
    Random,
    Env,
    Spawn,
    Ffi,
    /// A web page's document: drawing it and reading the event being handled.
    Dom,
    /// A database, through a driver in the host (`std/db`).
    Db,
    /// Structured logs: `log_info(t"...")` and the other levels.
    Log,
    /// Running other programs, the ones `[process]` lists (`std/process`).
    Process,
    /// Taking signals: SIGHUP to reload, ^C to clean up (`std/signal`).
    Signal,
    /// What only a test does to the run it is in: its environment, where
    /// its clock starts, and setup done once (`set_env`, `start_at`,
    /// `test_once`). `main` and an exported function do not take it.
    Test,
}

impl Effect {
    pub const ALL: [Effect; 14] = [
        Effect::Stdio,
        Effect::Fs,
        Effect::Net,
        Effect::Clock,
        Effect::Random,
        Effect::Env,
        Effect::Spawn,
        Effect::Ffi,
        Effect::Dom,
        Effect::Db,
        Effect::Log,
        Effect::Process,
        Effect::Signal,
        Effect::Test,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Effect::Stdio => "Stdio",
            Effect::Fs => "Fs",
            Effect::Net => "Net",
            Effect::Clock => "Clock",
            Effect::Random => "Random",
            Effect::Env => "Env",
            Effect::Spawn => "Spawn",
            Effect::Ffi => "Ffi",
            Effect::Dom => "Dom",
            Effect::Db => "Db",
            Effect::Log => "Log",
            Effect::Process => "Process",
            Effect::Signal => "Signal",
            Effect::Test => "Test",
        }
    }

    /// The Wasm import module that host functions for this capability live in.
    pub fn import_module(self) -> &'static str {
        match self {
            Effect::Stdio => "ayu:stdio",
            Effect::Fs => "ayu:fs",
            Effect::Net => "ayu:net",
            Effect::Clock => "ayu:clock",
            Effect::Random => "ayu:random",
            Effect::Env => "ayu:env",
            Effect::Spawn => "ayu:spawn",
            Effect::Ffi => "ayu:ffi",
            Effect::Dom => "ayu:dom",
            Effect::Db => "ayu:db",
            Effect::Log => "ayu:log",
            Effect::Process => "ayu:process",
            Effect::Signal => "ayu:signal",
            Effect::Test => "ayu:test",
        }
    }

    pub fn from_name(name: &str) -> Option<Effect> {
        Effect::ALL.into_iter().find(|e| e.name() == name)
    }

    fn bit(self) -> u64 {
        1 << self as u64
    }
}

/// The most capabilities a program may declare of its own (`capability X`).
pub const MAX_DECLARED: usize = 32;

thread_local! {
    /// The capabilities the program being compiled declares, by index: their
    /// names, and the index of each name as items are found (`path.Name` for
    /// a public one of an imported package, `path:Name` for a private one).
    static DECLARED: std::cell::RefCell<(Vec<String>, std::collections::HashMap<String, usize>)> =
        Default::default();
}

/// The declared capabilities as they are on this thread, for
/// [`set_declared`] on another: the compiler runs on a thread of its own
/// (`crate::on_compiler_stack`), and its caller names them after.
pub(crate) fn declared() -> (Vec<String>, std::collections::HashMap<String, usize>) {
    DECLARED.with(|d| d.borrow().clone())
}

/// Makes `declared` this thread's declared capabilities.
pub(crate) fn set_declared(declared: (Vec<String>, std::collections::HashMap<String, usize>)) {
    DECLARED.with(|d| *d.borrow_mut() = declared);
}

/// Starts the list of declared capabilities over, for a new program.
pub fn clear_declared() {
    DECLARED.with(|d| *d.borrow_mut() = Default::default());
}

/// Declares capability `key` (as items are keyed), shown as `shown`: its
/// set, or `None` if there are too many.
pub fn declare(key: &str, shown: &str) -> Option<Effects> {
    DECLARED.with(|d| {
        let mut d = d.borrow_mut();
        let i = d.0.len();
        if i >= MAX_DECLARED {
            return None;
        }
        d.0.push(shown.to_string());
        d.1.insert(key.to_string(), i);
        Some(Effects::declared(i))
    })
}

/// The declared capability keyed `key`, if there is one.
pub fn find_declared(key: &str) -> Option<Effects> {
    DECLARED.with(|d| d.borrow().1.get(key).map(|&i| Effects::declared(i)))
}

/// Whether some declared capability is keyed `key`.
pub fn is_declared(key: &str) -> bool {
    DECLARED.with(|d| d.borrow().1.contains_key(key))
}

/// The name declared capability `i` is shown with.
fn declared_name(i: usize) -> String {
    DECLARED.with(|d| {
        d.borrow()
            .0
            .get(i)
            .cloned()
            .unwrap_or_else(|| format!("capability {i}"))
    })
}

/// A set of capabilities: the built-in ones, then those the program
/// declares, then capability variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Effects(u64);

impl Effects {
    pub const NONE: Effects = Effects(0);

    pub fn one(e: Effect) -> Effects {
        Effects(e.bit())
    }

    pub fn contains(self, e: Effect) -> bool {
        self.0 & e.bit() != 0
    }

    pub fn insert(&mut self, e: Effect) {
        self.0 |= e.bit();
    }

    pub fn union(self, other: Effects) -> Effects {
        Effects(self.0 | other.0)
    }

    /// The capabilities in `self` that are not in `other`.
    pub fn minus(self, other: Effects) -> Effects {
        Effects(self.0 & !other.0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The built-in capabilities in the set.
    pub fn iter(self) -> impl Iterator<Item = Effect> {
        Effect::ALL.into_iter().filter(move |e| self.contains(*e))
    }

    /// The program's declared capability with index `i`.
    pub fn declared(i: usize) -> Effects {
        debug_assert!(i < MAX_DECLARED);
        Effects(1 << (DECLARED_SHIFT + i as u32))
    }

    /// The names of the declared capabilities in the set.
    pub fn declared_names(self) -> impl Iterator<Item = String> {
        (0..MAX_DECLARED)
            .filter(move |i| self.0 & (1 << (DECLARED_SHIFT + *i as u32)) != 0)
            .map(declared_name)
    }

    /// The names of all the capabilities in the set, built-in then declared
    /// (not the variables).
    pub fn names(self) -> Vec<String> {
        let mut names: Vec<String> = self.iter().map(|e| e.name().to_string()).collect();
        names.extend(self.declared_names());
        names
    }

    // Capability variables (`fn map[T, U, e](...) with e`) use the bits after
    // the capabilities': the `i`-th effect parameter of the function being
    // checked is bit `VAR_SHIFT + i`. Bit 63 marks an open set while a call's
    // variables are being inferred.

    /// The `i`-th capability variable of the function being checked.
    pub fn var(i: usize) -> Effects {
        debug_assert!(i < MAX_VARS);
        Effects(1 << (VAR_SHIFT + i as u32))
    }

    /// The capabilities without variables.
    pub fn concrete(self) -> Effects {
        Effects(self.0 & ((1 << VAR_SHIFT) - 1))
    }

    /// The indices of the variables in the set.
    pub fn vars(self) -> impl Iterator<Item = usize> {
        (0..MAX_VARS).filter(move |i| self.0 & (1 << (VAR_SHIFT + *i as u32)) != 0)
    }

    pub fn has_vars(self) -> bool {
        self.vars().next().is_some()
    }

    /// Accepts any capabilities: the expected type of an argument whose
    /// capabilities the call infers (see [`Effects::OPEN`]).
    pub fn is_open(self) -> bool {
        self.0 & OPEN_BIT != 0
    }

    pub const OPEN: Effects = Effects(OPEN_BIT);

    /// The open set that stands for the variables of `e`, those of a
    /// function being called: it accepts any capabilities, and shows the
    /// variables' names (`with e`) in errors.
    pub fn open(e: Effects) -> Effects {
        e.vars().fold(Effects::OPEN, |acc, v| {
            Effects(acc.0 | 1 << (OPEN_VAR_SHIFT + v as u32))
        })
    }

    /// The set without the marks of an open one ([`Effects::open`]).
    pub fn closed(self) -> Effects {
        Effects(self.0 & !(OPEN_BIT | (((1 << MAX_VARS) - 1) << OPEN_VAR_SHIFT)))
    }
}

/// Declared capabilities follow the built-in ones, and variables follow them.
const DECLARED_SHIFT: u32 = Effect::ALL.len() as u32;
const VAR_SHIFT: u32 = DECLARED_SHIFT + MAX_DECLARED as u32;
/// The variables an open set stands for, shown in errors only.
const OPEN_VAR_SHIFT: u32 = VAR_SHIFT + MAX_VARS as u32;
const OPEN_BIT: u64 = 1 << 63;
const _: () = assert!(OPEN_VAR_SHIFT + (MAX_VARS as u32) < 63);
/// The most capability variables a function may have.
pub const MAX_VARS: usize = 7;

/// The name a capability variable is shown with: `e`, `e2`, `e3`, ...
pub fn var_name(i: usize) -> String {
    if i == 0 {
        "e".to_string()
    } else {
        format!("e{}", i + 1)
    }
}

impl fmt::Display for Effects {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names = self.names();
        names.extend(self.vars().map(var_name));
        if self.is_open() {
            // The variables of the function being called, as its signature
            // names them; `_` if none is known (never an empty `with `).
            let open: Vec<String> = (0..MAX_VARS)
                .filter(|i| self.0 & (1 << (OPEN_VAR_SHIFT + *i as u32)) != 0)
                .map(var_name)
                .collect();
            if open.is_empty() && names.is_empty() {
                names.push("_".to_string());
            }
            names.extend(open);
        }
        f.write_str(&names.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_and_variables_are_distinct() {
        let all = Effect::ALL
            .iter()
            .fold(Effects::NONE, |a, e| a.union(Effects::one(*e)));
        for i in 0..MAX_VARS {
            let v = Effects::var(i);
            assert_eq!(all.union(v).vars().collect::<Vec<_>>(), [i]);
            assert_eq!(all.union(v).concrete(), all);
            assert!(Effect::ALL.iter().all(|e| !v.contains(*e)));
            assert!(!v.union(all).is_open());
        }
    }
}
