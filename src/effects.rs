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
}

impl Effect {
    pub const ALL: [Effect; 9] = [
        Effect::Stdio,
        Effect::Fs,
        Effect::Net,
        Effect::Clock,
        Effect::Random,
        Effect::Env,
        Effect::Spawn,
        Effect::Ffi,
        Effect::Dom,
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
        }
    }

    pub fn from_name(name: &str) -> Option<Effect> {
        Effect::ALL.into_iter().find(|e| e.name() == name)
    }

    fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// A set of capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Effects(u32);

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

    pub fn iter(self) -> impl Iterator<Item = Effect> {
        Effect::ALL.into_iter().filter(move |e| self.contains(*e))
    }

    // Capability variables (`fn map[T, U, e](...) with e`) use the bits after
    // the capabilities': the `i`-th effect parameter of the function being
    // checked is bit `VAR_SHIFT + i`. Bit 31 marks an open set while a call's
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
}

/// Capability variables follow the capabilities.
const VAR_SHIFT: u32 = Effect::ALL.len() as u32;
const OPEN_BIT: u32 = 1 << 31;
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
        let mut names: Vec<String> = self.iter().map(|e| e.name().to_string()).collect();
        names.extend(self.vars().map(var_name));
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
