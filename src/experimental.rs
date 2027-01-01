//! Experimental features (SPEC §13.9). A program turns one on by name in
//! its `ayu.toml`:
//!
//! ```toml
//! [experimental]
//! features = ["otel-development"]
//! ```
//!
//! An experimental feature may change or go away in any release, which is
//! what turning it on accepts. Each package is checked against its own
//! module's list, and a program builds only when the project's list names
//! every feature its dependencies use: whether a program holds something
//! that may break is known before it is built, by whoever builds it.
//!
//! Every feature is listed in [`FEATURES`], as version-gated changes are in
//! [`crate::lang_version::CHANGES`].

use std::collections::BTreeSet;

/// Where a feature is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// It may change or go away in any release.
    Experimental,
    /// It became stable in the release `since`: naming it only warns.
    Stable { since: &'static str },
    /// It was taken out in the release `since`, for `why`: naming it is an
    /// error.
    Removed {
        since: &'static str,
        why: &'static str,
    },
}

/// An experimental feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feature {
    /// The name `[experimental] features` takes, stable once released.
    pub name: &'static str,
    /// What it covers: syntax, a standard package's API, a command, or
    /// names in what a program exports.
    pub covers: &'static str,
    /// The release it came in.
    pub since: &'static str,
    pub state: State,
    /// Whether a file may turn it on for itself, with
    /// `@experimental(name)` at its top: syntax may, being the file's own;
    /// what reaches a whole program (names it exports) is turned on in
    /// `ayu.toml`.
    pub in_a_file: bool,
    /// The declarations of standard packages it is, by the name a program
    /// calls them with (`std/json.index`, while `json_doc` was
    /// experimental): using one without turning the feature on is an error,
    /// at the use.
    pub declarations: &'static [&'static str],
}

/// `otel-development`: writes the OpenTelemetry names still in development
/// under a version that leaves them out (`thread.id` under 1.45, §12.7).
pub const OTEL_DEVELOPMENT: &str = "otel-development";

/// `markup`, stable: elements written in Ayu code, `<p>${x}</p>`, read into
/// calls of `std/html` (SPEC §10.4).
pub const MARKUP: &str = "markup";

/// `updates`, stable: an app's page updated from what each message changes,
/// worked out by the compiler from `update` and `view` (SPEC §10.4).
pub const UPDATES: &str = "updates";

/// `json_doc`, stable: std/json's `Doc`, a JSON text read into a tape and
/// walked without making a tree, made by `json.index` and `json.index_bytes`.
pub const JSON_DOC: &str = "json_doc";

/// Every experimental feature, the ended ones included, oldest first.
pub const FEATURES: &[Feature] = &[
    Feature {
        name: OTEL_DEVELOPMENT,
        covers: "names that OpenTelemetry has in development, in what a program exports: \
                 `thread.id` under [standards] otel = \"1.45\" (SPEC §12.7)",
        since: "0.0.1",
        state: State::Experimental,
        in_a_file: false,
        declarations: &[],
    },
    Feature {
        name: MARKUP,
        covers: "syntax: markup in Ayu code, `<p>${x}</p>` with `$if`, `$for` and `$match`, \
                 read into calls of std/html (SPEC §10.4)",
        since: "0.0.1",
        state: State::Stable { since: "0.0.1" },
        in_a_file: true,
        declarations: &[],
    },
    Feature {
        name: UPDATES,
        covers: "an app's page updated from what each message changes, as the compiler \
                 works it out from `update` and `view` (SPEC §10.4)",
        since: "0.0.1",
        state: State::Stable { since: "0.0.1" },
        in_a_file: false,
        declarations: &[],
    },
    Feature {
        name: JSON_DOC,
        covers: "a standard package's API: std/json's `Doc`, a JSON text read into a tape \
                 and walked without making a tree, made by `json.index` and \
                 `json.index_bytes` (docs/std/json.md)",
        since: "0.0.1",
        state: State::Stable { since: "0.0.1" },
        // What a file calls is its own: it reaches no other file.
        in_a_file: true,
        declarations: &[],
    },
];

/// The features a file turns on for itself with `@experimental(...)`,
/// checked: each is one the compiler knows, not removed, and one a file may
/// turn on. One that became stable is warned about, once per process.
pub fn in_a_file(
    names: &[(String, crate::error::Span)],
) -> Result<Enabled, crate::error::CompileError> {
    let mut on = BTreeSet::new();
    for (name, at) in names {
        let err = |m: String| Err(crate::error::CompileError::new(*at, m));
        match find(name) {
            None => {
                return err(format!(
                    "'{name}' is not an experimental feature; the compiler knows {}",
                    known()
                ));
            }
            Some(f) => match f.state {
                State::Stable { since } => warn_once(format!(
                    "'{name}' is stable since {since}; take out `@experimental({name})`"
                )),
                State::Removed { since, why } => {
                    return err(format!(
                        "the experimental feature '{name}' was removed in {since}: {why}"
                    ));
                }
                State::Experimental if !f.in_a_file => {
                    return err(format!(
                        "'{name}' reaches a whole program, so it is turned on in ayu.toml's [experimental] features, not in a file"
                    ));
                }
                State::Experimental => {
                    if !on.insert(name.clone()) {
                        return err(format!("'{name}' is turned on twice"));
                    }
                }
            },
        }
    }
    Ok(Enabled(on))
}

/// Prints `warning` unless this process printed it before.
fn warn_once(warning: String) {
    static WARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED.lock().unwrap_or_else(|e| e.into_inner());
    if !warned.contains(&warning) {
        eprintln!("warning: {warning}");
        warned.push(warning);
    }
}

/// The feature named `name`, if the compiler knows it.
pub fn find(name: &str) -> Option<&'static Feature> {
    FEATURES.iter().find(|f| f.name == name)
}

/// The names in an `ayu.toml`'s `[experimental] features`, as written:
/// empty when there is no such table.
pub fn declared(toml: &str) -> Result<Vec<String>, String> {
    let mut in_table = false;
    let mut lines = toml.lines();
    while let Some(line) = lines.next() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') && !line.starts_with("[\"") {
            in_table = line == "[experimental]";
            continue;
        }
        if !in_table {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "features" {
            return Err(format!(
                "[experimental]: '{}' is not a key; it takes features",
                key.trim()
            ));
        }
        // An array, which may go on over lines.
        let mut text = value.trim().to_string();
        while !text.contains(']') {
            match lines.next() {
                Some(more) => text += more.split('#').next().unwrap_or(""),
                None => break,
            }
        }
        return names(&text);
    }
    Ok(Vec::new())
}

/// `["a", "b"]`.
fn names(text: &str) -> Result<Vec<String>, String> {
    let bad = || {
        format!(
            "[experimental]: features is a list of names, as `features = [\"{OTEL_DEVELOPMENT}\"]`, not `{text}`"
        )
    };
    let inner = text
        .trim()
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .ok_or_else(bad)?;
    inner
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| {
            n.strip_prefix('"')
                .and_then(|n| n.strip_suffix('"'))
                .filter(|n| !n.contains('"'))
                .map(str::to_string)
                .ok_or_else(bad)
        })
        .collect()
}

/// The features a package's manifest turns on, checked: a name the
/// compiler does not know, or that was removed, is an error; one that
/// became stable gives a warning. `whose` names the manifest in messages.
pub fn turned_on(toml: &str, whose: &str) -> Result<(Enabled, Vec<String>), String> {
    let mut on = BTreeSet::new();
    let mut warnings = Vec::new();
    for name in declared(toml).map_err(|e| format!("{whose}: {e}"))? {
        match find(&name).map(|f| f.state) {
            Some(State::Experimental) => {
                on.insert(name);
            }
            Some(State::Stable { since }) => warnings.push(format!(
                "{whose}: '{name}' is stable since {since}; take it out of [experimental] features"
            )),
            Some(State::Removed { since, why }) => {
                return Err(format!(
                    "{whose}: the experimental feature '{name}' was removed in {since}: {why}"
                ));
            }
            None => {
                return Err(format!(
                    "{whose}: '{name}' is not an experimental feature; the compiler knows {}",
                    known()
                ));
            }
        }
    }
    Ok((Enabled(on), warnings))
}

/// The names of the features still experimental, for a message.
fn known() -> String {
    let names: Vec<&str> = FEATURES
        .iter()
        .filter(|f| f.state == State::Experimental)
        .map(|f| f.name)
        .collect();
    if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    }
}

/// The experimental features a package has turned on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Enabled(pub BTreeSet<String>);

impl Enabled {
    pub fn has(&self, name: &str) -> bool {
        self.0.contains(name)
    }
}

/// The first use in `items`, of a file that has the features `on`, of a
/// standard declaration of an experimental feature it does not turn on: an
/// error at the use that names the feature and says how to turn it on.
pub fn check_uses(
    items: &[crate::ast::Item],
    on: &Enabled,
) -> Result<(), crate::error::CompileError> {
    use crate::ast::{Block, Expr, ExprKind, Item, Stmt};
    let gated = |name: &str| {
        FEATURES.iter().find(|f| {
            f.state == State::Experimental && !on.has(f.name) && f.declarations.contains(&name)
        })
    };
    let mut found: Option<(crate::error::Span, String, &Feature)> = None;
    let mut look = |e: &Expr| {
        if found.is_some() {
            return;
        }
        if let ExprKind::Call(name, _) | ExprKind::Var(name) = &e.kind
            && let Some(f) = gated(name)
        {
            found = Some((e.span, name.clone(), f));
        }
    };
    let block = |b: &Block, look: &mut dyn FnMut(&Expr)| {
        for s in &b.stmts {
            match s {
                Stmt::Let { value, .. } => crate::budget::walk(value, look),
                Stmt::Expr(e) => crate::budget::walk(e, look),
            }
        }
        if let Some(t) = &b.tail {
            crate::budget::walk(t, look);
        }
    };
    let function = |f: &crate::ast::FnDecl, look: &mut dyn FnMut(&Expr)| {
        crate::budget::walk(&f.body, look);
        for k in &f.contracts {
            crate::budget::walk(&k.expr, look);
        }
        for c in &f.cases {
            block(&c.body, look);
        }
    };
    for item in items {
        match item {
            Item::Fn(f) => function(f, &mut look),
            Item::Trait(t) => t.methods.iter().for_each(|f| function(f, &mut look)),
            _ => {}
        }
    }
    let Some((at, name, f)) = found else {
        return Ok(());
    };
    let shown = name.rsplit_once('/').map_or(name.as_str(), |(_, n)| n);
    Err(crate::error::CompileError::new(
        at,
        format!(
            "'{shown}' is part of the experimental feature '{}', which may change or go away in any release; turn it on with `@experimental({})` at the top of this file, or in ayu.toml's [experimental] features",
            f.name, f.name
        ),
    ))
}

/// The error for a dependency that uses features the project does not turn
/// on, naming each with the dependencies that use it; `None` when the
/// project turns on every one.
pub fn missing(project: &Enabled, deps: &[(String, Enabled)]) -> Option<String> {
    let mut lines = Vec::new();
    for f in FEATURES {
        if project.has(f.name) {
            continue;
        }
        let users: Vec<&str> = deps
            .iter()
            .filter(|(_, e)| e.has(f.name))
            .map(|(d, _)| d.as_str())
            .collect();
        if !users.is_empty() {
            lines.push(format!("'{}' (used by {})", f.name, users.join(", ")));
        }
    }
    (!lines.is_empty()).then(|| {
        format!(
            "dependencies use experimental features that this project does not turn on: {}; add them to [experimental] features in ayu.toml",
            lines.join(", ")
        )
    })
}

/// The list `ayu version --experimental` prints.
pub fn describe(features: &[Feature]) -> String {
    if features.is_empty() {
        return "no experimental features\n".to_string();
    }
    let mut out = String::new();
    for f in features {
        let state = match f.state {
            State::Experimental => "experimental".to_string(),
            State::Stable { since } => format!("stable since {since}"),
            State::Removed { since, .. } => format!("removed in {since}"),
        };
        out += &format!(
            "{}  ({state}, since {})\n    {}\n",
            f.name, f.since, f.covers
        );
        if let State::Removed { why, .. } = f.state {
            out += &format!("    removed: {why}\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_turns_features_on() {
        let (on, w) = turned_on(
            "[package]\nayu = \"0.1\"\n[experimental]\nfeatures = [\"otel-development\"]\n",
            "ayu.toml",
        )
        .unwrap();
        assert!(on.has(OTEL_DEVELOPMENT) && w.is_empty());
        let (on, _) = turned_on(
            "[experimental]\nfeatures = [\n  \"otel-development\", # traces\n]\n",
            "ayu.toml",
        )
        .unwrap();
        assert!(on.has(OTEL_DEVELOPMENT));
        assert_eq!(turned_on("", "ayu.toml").unwrap().0, Enabled::default());
    }

    #[test]
    fn names_the_compiler_does_not_know_are_errors() {
        let e = turned_on(
            "[experimental]\nfeatures = [\"plugin-slots\"]\n",
            "ayu.toml",
        )
        .unwrap_err();
        assert_eq!(
            e,
            "ayu.toml: 'plugin-slots' is not an experimental feature; the compiler knows otel-development"
        );
        let e = turned_on("[experimental]\nfeatures = \"x\"\n", "ayu.toml").unwrap_err();
        assert!(e.contains("is a list of names"), "{e}");
        let e = turned_on("[experimental]\nfeature = []\n", "ayu.toml").unwrap_err();
        assert!(e.contains("'feature' is not a key"), "{e}");
    }

    #[test]
    fn a_project_turns_on_what_its_dependencies_use() {
        let on = |names: &[&str]| Enabled(names.iter().map(|n| n.to_string()).collect());
        let deps = vec![
            ("example.com/a".to_string(), on(&[OTEL_DEVELOPMENT])),
            ("example.com/b".to_string(), on(&[])),
        ];
        assert_eq!(
            missing(&on(&[]), &deps).unwrap(),
            "dependencies use experimental features that this project does not turn on: 'otel-development' (used by example.com/a); add them to [experimental] features in ayu.toml"
        );
        assert_eq!(missing(&on(&[OTEL_DEVELOPMENT]), &deps), None);
    }

    #[test]
    fn every_feature_has_a_unique_name() {
        let mut names: Vec<&str> = FEATURES.iter().map(|f| f.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), FEATURES.len());
        assert!(describe(FEATURES).contains("otel-development  (experimental, since 0.0.1)"));
    }
}
