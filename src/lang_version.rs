//! Language versions (SPEC §13.7). A package says which version of Ayu it is
//! written for, in its `ayu.toml`:
//!
//! ```toml
//! [package]
//! ayu = "0.1"
//! ```
//!
//! Each package is compiled with its own version, as Go modules have their
//! `go` line and Rust crates their edition: a dependency written for an older
//! version keeps compiling as it was written, inside a program that uses a
//! newer one. A version may change syntax and semantics, checked per package
//! where the package is compiled; never the ABI, nor what a value means
//! where it crosses from one package to another.
//!
//! Every change gated by version is listed in [`CHANGES`], with the version
//! that introduced it; a stage of the compiler asks
//! `versions.of(package).has(&CHANGE)` for the package it is compiling.

use std::collections::HashMap;
use std::fmt;

/// A language version, `MAJOR.MINOR` (`"0.1"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LangVersion {
    pub major: u32,
    pub minor: u32,
}

/// The newest version this compiler compiles, and the one a program without
/// an `ayu.toml` is written for.
pub const CURRENT: LangVersion = LangVersion { major: 0, minor: 1 };

/// The oldest version this compiler still compiles, and what a manifest that
/// does not say is taken to mean.
pub const OLDEST: LangVersion = LangVersion { major: 0, minor: 1 };

impl LangVersion {
    pub const fn new(major: u32, minor: u32) -> LangVersion {
        LangVersion { major, minor }
    }

    /// `"0.1"`. Leading zeros, a patch number and anything else are refused.
    pub fn parse(s: &str) -> Option<LangVersion> {
        let (major, minor) = s.split_once('.')?;
        let number = |n: &str| {
            let plain = !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_digit())
                && (n == "0" || !n.starts_with('0'));
            plain.then(|| n.parse().ok()).flatten()
        };
        Some(LangVersion::new(number(major)?, number(minor)?))
    }

    /// Whether code written for this version gets `change`.
    pub fn has(self, change: &Change) -> bool {
        self >= change.since
    }
}

impl fmt::Display for LangVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// A change in syntax or semantics that a package gets only when its
/// version is `since` or later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// A short name, stable once released: `ayu version --changes` lists it.
    pub id: &'static str,
    /// The version that introduced it.
    pub since: LangVersion,
    /// What changes, for a reader moving a package to `since`.
    pub description: &'static str,
}

/// Every version-gated change, oldest first. Empty while no change has been
/// gated: before 1.0 a breaking change may still land for every version at
/// once (SPEC §13.7).
pub const CHANGES: &[Change] = &[];

/// The changes in `changes` that a package moving from version `from` to
/// `to` gets, oldest first.
pub fn between(changes: &[Change], from: LangVersion, to: LangVersion) -> Vec<Change> {
    changes
        .iter()
        .filter(|c| c.since > from && c.since <= to)
        .copied()
        .collect()
}

/// The version of each package of a program, by the package's import path
/// (`""` for the main package). Standard packages, the prelude and code the
/// compiler writes are compiled with [`CURRENT`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versions {
    pub main: LangVersion,
    pub packages: HashMap<String, LangVersion>,
}

impl Default for Versions {
    fn default() -> Versions {
        Versions {
            main: CURRENT,
            packages: HashMap::new(),
        }
    }
}

impl Versions {
    /// The version the package at `path` is compiled with.
    pub fn of(&self, path: &str) -> LangVersion {
        if path.is_empty() {
            return self.main;
        }
        self.packages.get(path).copied().unwrap_or(CURRENT)
    }

    /// The version a function is compiled with: the prelude's are
    /// [`CURRENT`], others their package's.
    pub fn of_fn(&self, f: &crate::ast::FnDecl) -> LangVersion {
        if f.prelude {
            CURRENT
        } else {
            self.of(&f.package)
        }
    }
}

/// What an `ayu.toml` says about the language version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declared {
    /// `ayu = "0.1"` in `[package]`.
    Version(LangVersion),
    /// The manifest has no `ayu` field.
    Missing,
}

/// Reads `ayu = "..."` in the `[package]` of an `ayu.toml`.
pub fn declared(toml: &str) -> Result<Declared, String> {
    let mut section = String::new();
    for (n, line) in toml.lines().enumerate() {
        let line = strip_comment(line);
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            continue;
        }
        if section != "package" {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().trim_matches('"') != "ayu" {
            continue;
        }
        let value = value.trim();
        let text = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .ok_or_else(|| {
                format!(
                    "line {}: the language version is a string, as in ayu = \"{CURRENT}\"",
                    n + 1
                )
            })?;
        let version = LangVersion::parse(text).ok_or_else(|| {
            format!(
                "line {}: {text:?} is not a language version like \"{CURRENT}\"",
                n + 1
            )
        })?;
        return Ok(Declared::Version(version));
    }
    Ok(Declared::Missing)
}

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return line[..i].trim(),
            _ => {}
        }
    }
    line.trim()
}

/// The version a package is compiled with, from its manifest (`None` when it
/// has no `ayu.toml`), and a warning when the manifest does not say:
///
/// - No manifest: [`CURRENT`]. A file or directory on its own is written for
///   the compiler at hand.
/// - A manifest without `ayu`: [`OLDEST`], with a warning to add the field.
///   When the manifest was written cannot be known, so the package is read
///   as the oldest code this compiler still compiles.
/// - A version newer than [`CURRENT`] or older than [`OLDEST`]: an error.
///
/// `what` names the package in messages: `this package`, or a module path.
pub fn resolve(toml: Option<&str>, what: &str) -> Result<(LangVersion, Option<String>), String> {
    let Some(toml) = toml else {
        return Ok((CURRENT, None));
    };
    match declared(toml).map_err(|e| format!("ayu.toml: {e}"))? {
        Declared::Missing => Ok((
            OLDEST,
            Some(format!(
                "does not say which version of Ayu {what} is written for, so it is compiled as {OLDEST}, the oldest this compiler supports; add `ayu = \"{CURRENT}\"` under [package]"
            )),
        )),
        Declared::Version(v) => check(v, what).map(|v| (v, None)),
    }
}

/// `v`, if this compiler compiles it.
pub fn check(v: LangVersion, what: &str) -> Result<LangVersion, String> {
    if v > CURRENT {
        return Err(format!(
            "{what} needs ayu {v}; this compiler supports up to {CURRENT}: update the compiler"
        ));
    }
    if v < OLDEST {
        return Err(format!(
            "{what} is written for ayu {v}, which this compiler no longer supports; the oldest it compiles is {OLDEST}"
        ));
    }
    Ok(v)
}

/// The text of `ayu version --changes`: every gated change, or a line saying
/// there is none.
pub fn describe_changes(changes: &[Change]) -> String {
    if changes.is_empty() {
        return format!(
            "no version-gated changes yet: every version from {OLDEST} to {CURRENT} compiles the same\n"
        );
    }
    let width = changes.iter().map(|c| c.id.len()).max().unwrap_or(0);
    changes
        .iter()
        .map(|c| {
            format!(
                "{:<5} {:<width$}  {}\n",
                c.since.to_string(),
                c.id,
                c.description
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A change used only here, to try the registry with one entry.
    const DEMO: Change = Change {
        id: "demo_change",
        since: LangVersion::new(0, 2),
        description: "a change for the tests",
    };

    #[test]
    fn versions_parse_and_compare() {
        assert_eq!(LangVersion::parse("0.1"), Some(LangVersion::new(0, 1)));
        assert_eq!(LangVersion::parse("1.10"), Some(LangVersion::new(1, 10)));
        for bad in ["", "1", "0.1.0", "v0.1", "01.1", "0.x", " 0.1"] {
            assert_eq!(LangVersion::parse(bad), None, "{bad}");
        }
        assert!(LangVersion::new(0, 10) > LangVersion::new(0, 9));
        assert_eq!(CURRENT.to_string(), "0.1");
        assert!(OLDEST <= CURRENT);
    }

    #[test]
    fn the_manifest_says_the_version() {
        let toml = "[package]\nname = \"x\"\nayu = \"0.1\" # the language\n";
        assert_eq!(resolve(Some(toml), "this package"), Ok((CURRENT, None)));
        // Another section's `ayu` is not the language version.
        let other = "[package]\nname = \"x\"\n[lint]\nayu = \"9.9\"\n";
        assert_eq!(declared(other), Ok(Declared::Missing));
        // No manifest: the compiler's own version, without a warning.
        assert_eq!(resolve(None, "this package"), Ok((CURRENT, None)));
    }

    #[test]
    fn a_manifest_that_does_not_say_is_the_oldest_with_a_warning() {
        let (v, warning) = resolve(Some("[package]\nname = \"x\"\n"), "this package").unwrap();
        assert_eq!(v, OLDEST);
        let warning = warning.expect("a warning");
        assert!(
            warning.contains("add `ayu = \"0.1\"` under [package]"),
            "{warning}"
        );
        assert_eq!(resolve(Some(""), "this package").unwrap().0, OLDEST);
    }

    #[test]
    fn a_version_the_compiler_does_not_know_is_an_error() {
        let newer = resolve(Some("[package]\nayu = \"0.2\"\n"), "this package").unwrap_err();
        assert_eq!(
            newer,
            "this package needs ayu 0.2; this compiler supports up to 0.1: update the compiler"
        );
        let older = resolve(Some("[package]\nayu = \"0.0\"\n"), "github.com/a/b").unwrap_err();
        assert!(
            older.contains("github.com/a/b is written for ayu 0.0"),
            "{older}"
        );
        let bad = resolve(Some("[package]\nayu = \"v1\"\n"), "this package").unwrap_err();
        assert!(
            bad.contains("line 2: \"v1\" is not a language version"),
            "{bad}"
        );
        let number = resolve(Some("[package]\nayu = 0.1\n"), "this package").unwrap_err();
        assert!(number.contains("is a string"), "{number}");
    }

    #[test]
    fn a_change_is_gated_by_the_package_version() {
        assert!(!LangVersion::new(0, 1).has(&DEMO));
        assert!(LangVersion::new(0, 2).has(&DEMO));
        assert!(LangVersion::new(1, 0).has(&DEMO));
        let versions = Versions {
            main: LangVersion::new(0, 2),
            packages: HashMap::from([("github.com/a/b".into(), LangVersion::new(0, 1))]),
        };
        assert!(versions.of("").has(&DEMO));
        assert!(!versions.of("github.com/a/b").has(&DEMO));
        // A standard package is the compiler's own.
        assert_eq!(versions.of("std/json"), CURRENT);
    }

    #[test]
    fn the_registry_lists_its_changes() {
        // No change is gated yet.
        assert!(CHANGES.is_empty());
        assert!(describe_changes(CHANGES).starts_with("no version-gated changes"));
        let listed = describe_changes(&[DEMO]);
        assert_eq!(listed, "0.2   demo_change  a change for the tests\n");
        let one = [DEMO];
        let moved = between(&one, LangVersion::new(0, 1), LangVersion::new(0, 2));
        assert_eq!(moved, vec![DEMO]);
        assert!(between(&one, LangVersion::new(0, 2), LangVersion::new(0, 3)).is_empty());
        // Ids are unique, and in the order they came.
        for pair in CHANGES.windows(2) {
            assert!(pair[0].since <= pair[1].since);
        }
        let mut ids: Vec<&str> = CHANGES.iter().map(|c| c.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), CHANGES.len());
    }
}
