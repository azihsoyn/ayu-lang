//! The checks of the standard packages that the verifier proves, worked out
//! when the compiler is built (SPEC §7.1, "Proved once for every build").
//!
//! The standard packages are built into the compiler, so what `--verify`
//! proves of them is the same for every program. `src/std/proved.txt` lists
//! those checks, each package under a hash of what its proofs rest on: its
//! own files, those of the standard packages it imports, and the parts of
//! the prelude its functions reach.
//! A build of any program leaves them out, as `ayu build --verify` would; a
//! package whose sources no longer match its hash (edited, and the list not
//! written again) keeps all of its checks: the hash is of the sources built
//! into this compiler, so it is checked by every build, not only by the test.
//! `tests/std_proofs.rs` fails when the list's hashes are stale; with
//! `-- --ignored` it also checks that the verifier refutes nothing listed,
//! and with `AYU_BLESS=1` rewrites the list.
//!
//! A check is named by its function, its kind, its text and which of the
//! function's checks of that kind and text it is, so that the list does not
//! depend on the program it was worked out in.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use crate::typeck::{Callee, TExprKind, TProgram};

/// The list, as built into the compiler.
const PROVED: &str = include_str!("std/proved.txt");

/// A check: function, kind, text, and which of the function's checks of
/// that kind and text it is.
type Key = (String, String, String, usize);

/// FNV-1a, 64 bits: stable across builds and platforms.
fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// The standard packages a source imports.
fn imports(src: &str) -> Vec<&str> {
    src.lines()
        .filter_map(|l| l.trim().strip_prefix("import \""))
        .filter_map(|l| l.split('"').next())
        .filter(|p| p.starts_with("std/"))
        .collect()
}

/// The prelude in parts: each declaration at the start of a line with what
/// follows it up to the next, without comment lines (a comment changes no
/// proof). A part is keyed by what it declares: `fn` and its name, `impl`
/// and its first line, or `decl` for a type, a trait or a capability.
fn prelude_parts() -> &'static [(String, String)] {
    static PARTS: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
        let mut parts: Vec<(String, String)> = Vec::new();
        for line in crate::PRELUDE.lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            let starts = line.starts_with(|c: char| c.is_ascii_alphabetic() || c == '@');
            if starts || parts.is_empty() {
                let head = line.strip_prefix("pub ").unwrap_or(line);
                let key = if let Some(rest) = head.strip_prefix("fn ") {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    format!("fn {name}")
                } else if head.starts_with("impl") {
                    head.to_string()
                } else {
                    "decl".to_string()
                };
                parts.push((key, String::new()));
            }
            let text = &mut parts.last_mut().expect("a part").1;
            text.push_str(line);
            text.push('\n');
        }
        parts
    });
    &PARTS
}

/// The parts of the prelude that the functions named `reached` (prelude
/// functions, as `TFunc::name` gives them) stand on, hashed into `h`, with
/// the declarations of types, traits and capabilities, which any may use.
/// A name no part is found for hashes the whole prelude: what cannot be
/// placed is taken to rest on everything.
fn prelude_hash(reached: &[String], h: u64) -> u64 {
    let parts = prelude_parts();
    let mut take = vec![false; parts.len()];
    for (i, (key, _)) in parts.iter().enumerate() {
        take[i] = key == "decl";
    }
    for name in reached {
        let name = name.split('[').next().unwrap_or(name);
        let mut found = false;
        let closure_of = name.split_once('.').map(|(f, _)| f);
        if let Some(f) = closure_of
            && parts
                .iter()
                .any(|(key, _)| key.strip_prefix("fn ") == Some(f))
        {
            // A closure (`array_sort.fn1`): in its function's part.
            for (i, (key, _)) in parts.iter().enumerate() {
                if key.strip_prefix("fn ") == Some(f) {
                    take[i] = true;
                    found = true;
                }
            }
        } else if let Some((ty, _)) = name.split_once('.') {
            // A method: every impl for its type.
            for (i, (key, _)) in parts.iter().enumerate() {
                if key.starts_with("impl")
                    && key
                        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .any(|w| w == ty)
                {
                    take[i] = true;
                    found = true;
                }
            }
        } else {
            for (i, (key, _)) in parts.iter().enumerate() {
                if key.strip_prefix("fn ") == Some(name) {
                    take[i] = true;
                    found = true;
                }
            }
        }
        if !found {
            return fnv(crate::PRELUDE.as_bytes(), h);
        }
    }
    let mut h = h;
    for (i, (_, text)) in parts.iter().enumerate() {
        if take[i] {
            h = fnv(text.as_bytes(), h);
        }
    }
    h
}

/// The prelude functions a list names that no part of the prelude is
/// found for: each makes its package's hash cover the whole prelude, so a
/// change anywhere in it makes the list stale for that package.
#[doc(hidden)]
pub fn unplaced(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in list.lines() {
        if let Some((_, _, reached)) = line.strip_prefix("package ").and_then(header) {
            for name in reached {
                let h = prelude_hash(std::slice::from_ref(&name), 1);
                if h == fnv(crate::PRELUDE.as_bytes(), 1) {
                    out.push(name);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// What a package's proofs rest on, hashed: its files, those of the
/// standard packages it imports (and theirs), and the parts of the prelude
/// in `reached` (see [`prelude_hash`]).
pub fn source_hash(package: &str, reached: &[String]) -> Option<u64> {
    let mut seen = vec![package.to_string()];
    let mut i = 0;
    let mut h = prelude_hash(reached, 0xcbf2_9ce4_8422_2325);
    while i < seen.len() {
        let files = crate::package::std_files(&seen[i])?;
        h = fnv(seen[i].as_bytes(), h);
        for (name, text) in files {
            h = fnv(name.as_bytes(), h);
            h = fnv(text.as_bytes(), h);
            for p in imports(text) {
                if !seen.iter().any(|s| s == p) {
                    seen.push(p.to_string());
                }
            }
        }
        i += 1;
    }
    Some(h)
}

/// The list, read: the proved checks of each package whose hash matches
/// the sources built in.
static LISTED: LazyLock<HashSet<Key>> = LazyLock::new(|| read(PROVED));

/// Reads a list: the checks of each package whose hash matches the
/// sources built into the compiler. A package edited since the list was
/// written has another hash, so none of its checks is read: it keeps them
/// all until the list is written again.
fn read(list: &str) -> HashSet<Key> {
    let mut out = HashSet::new();
    let mut current = false;
    for line in list.lines() {
        if let Some(rest) = line.strip_prefix("package ") {
            let Some((path, hash, reached)) = header(rest) else {
                current = false;
                continue;
            };
            current = source_hash(path, &reached)
                .map(|h| format!("{h:016x}"))
                .as_deref()
                == Some(hash);
        } else if current
            && let [func, kind, n, text] = line.splitn(4, '\t').collect::<Vec<_>>()[..]
            && let Ok(n) = n.parse()
        {
            out.insert((func.to_string(), kind.to_string(), text.to_string(), n));
        }
    }
    out
}

/// A package's line, after `package `: its path, its hash, and the prelude
/// functions it reaches (`prelude=a,b`).
fn header(rest: &str) -> Option<(&str, &str, Vec<String>)> {
    let mut parts = rest.split(' ');
    let (path, hash) = (parts.next()?, parts.next()?);
    let reached = match parts.next() {
        Some(r) => r
            .strip_prefix("prelude=")?
            .split(',')
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .collect(),
        None => Vec::new(),
    };
    Some((path, hash, reached))
}

/// The prelude functions each standard package's functions reach, through
/// the calls of the typed program (those the compiler adds included), by
/// name, sorted.
fn reached_prelude(prog: &TProgram) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    for path in crate::package::std_paths() {
        let mut seen = vec![false; prog.funcs.len()];
        let mut stack: Vec<usize> = (0..prog.funcs.len())
            .filter(|&i| prog.funcs[i].package == path && !prog.funcs[i].prelude)
            .collect();
        let mut names = std::collections::BTreeSet::new();
        while let Some(i) = stack.pop() {
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            let f = &prog.funcs[i];
            // By the name declared, without the instance's type arguments
            // (`Map.get[String, Int]` is `Map.get`), which may hold spaces.
            if f.prelude {
                names.insert(f.name.split('[').next().unwrap_or(&f.name).to_string());
            }
            let contracts = f
                .requires
                .iter()
                .chain(&f.ensures)
                .chain(&f.same)
                .map(|(_, e)| e);
            for body in std::iter::once(&f.body).chain(contracts).chain(&f.trusted) {
                crate::verify::each_expr(body, &mut |e| match &e.kind {
                    TExprKind::Call(Callee::Func(g), _)
                    | TExprKind::Spawn {
                        callee: Callee::Func(g),
                        ..
                    }
                    | TExprKind::MakeClosure { func: g, .. } => stack.push(*g),
                    _ => {}
                });
            }
        }
        out.insert(path.to_string(), names.into_iter().collect());
    }
    out
}

/// The key of each site of a standard package's function, by site id.
fn keys(prog: &TProgram) -> HashMap<u32, (String, Key)> {
    let package: HashMap<&str, &str> = prog
        .funcs
        .iter()
        .map(|f| (f.name.as_str(), f.package.as_str()))
        .collect();
    let mut count: HashMap<(String, String, String), usize> = HashMap::new();
    let mut out = HashMap::new();
    for (i, site) in prog.sites.iter().enumerate() {
        let Some(pkg) = package
            .get(site.func.as_str())
            .filter(|p| p.starts_with("std/"))
        else {
            continue;
        };
        let kind = format!("{:?}", site.kind);
        // One line of the list each.
        let text = site
            .text
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\t', "\\t");
        let n = count
            .entry((site.func.clone(), kind.clone(), text.clone()))
            .or_insert(0);
        out.insert(
            i as u32 + 1,
            (pkg.to_string(), (site.func.clone(), kind, text, *n)),
        );
        *n += 1;
    }
    out
}

/// Leaves out of `prog` the checks of the standard packages that the list
/// says are proved. A `requires` goes only where every function that calls
/// it is a standard package's, outside a closure or a test: the others are
/// not verified. Returns how many checks went, contract and overflow.
pub fn apply(prog: &mut TProgram) -> usize {
    apply_from(prog, &LISTED)
}

/// [`apply`] with the list `list` in place of the one built in: for the
/// tests of what a list that no longer matches its package does.
#[doc(hidden)]
pub fn apply_list(prog: &mut TProgram, list: &str) -> usize {
    apply_from(prog, &read(list))
}

fn apply_from(prog: &mut TProgram, listed: &HashSet<Key>) -> usize {
    if listed.is_empty() {
        return 0;
    }
    let keys = keys(prog);
    let mut erased: HashSet<u32> = keys
        .iter()
        .filter(|(_, (_, k))| listed.contains(k))
        .map(|(site, _)| *site)
        .collect();
    if erased.is_empty() {
        return 0;
    }
    let mut unverified = HashSet::new();
    for f in &prog.funcs {
        if f.closure || f.prelude || f.test.is_some() || !f.package.starts_with("std/") {
            crate::verify::each_expr(&f.body, &mut |e| {
                if let TExprKind::Call(Callee::Func(g), _) = &e.kind {
                    unverified.insert(*g);
                }
            });
        }
    }
    for (fi, f) in prog.funcs.iter().enumerate() {
        if f.export || unverified.contains(&fi) {
            for (site, _) in &f.requires {
                erased.remove(site);
            }
        }
    }
    let (contracts, _, overflow) = crate::verify::erase_sites(prog, &|s| erased.contains(s));
    contracts + overflow
}

/// Works the list out: verifies every standard package's functions, in a
/// program that imports them all, and writes the checks that are proved,
/// as [`apply`] reads them.
/// It runs one solver at a time, in this thread: a few minutes, and no
/// more memory than one goal needs.
pub fn generate() -> Result<String, String> {
    let src: String = crate::package::std_paths()
        .map(|p| format!("import {p:?}\n"))
        .chain(["pub fn main() {}\n".to_string()])
        .collect();
    let mut found: Result<Vec<(String, Key)>, String> = Ok(Vec::new());
    let mut reached = HashMap::new();
    crate::check_with_before(&src, crate::Mode::Build, |prog| {
        reached = reached_prelude(prog);
        found = crate::verify::verify_std(prog).map(|goals| {
            let proved = crate::verify::proved_sites(prog, &goals);
            let keys = keys(prog);
            let mut out: Vec<(String, Key)> =
                proved.iter().filter_map(|s| keys.get(s).cloned()).collect();
            out.sort();
            out
        });
    })
    .map_err(|e| e.to_string())?;
    let found = found?;
    // What a solver proves depends on its version: the list says which
    // made it, the one `tools/z3/VERSION` pins.
    let solver = crate::verify::solver_version().unwrap_or_else(|| "unknown".to_string());
    let mut text = format!(
        "# The checks of the standard packages that `--verify` proves (see src/std_proofs.rs).\n# Generated: AYU_BLESS=1 cargo test --test std_proofs -- --ignored\n# Solver: Z3 {solver}\n",
    );
    for path in crate::package::std_paths() {
        let names = reached.get(path).cloned().unwrap_or_default();
        let hash = source_hash(path, &names).expect("a standard package");
        text += &format!("package {path} {hash:016x} prelude={}\n", names.join(","));
        for (_, (func, kind, check, n)) in found.iter().filter(|(p, _)| p == path) {
            text += &format!("{func}\t{kind}\t{n}\t{check}\n");
        }
    }
    Ok(text)
}

/// `now`, with the lines of each package whose header (path, hash and the
/// prelude functions it reaches) is the same in `old` taken from `old`.
/// What was proved once stays proved for the same sources; only how long
/// the solver takes varies, so a goal at the edge of its time limit would
/// otherwise come and go with each rewrite of the list.
pub fn keep_unchanged(old: &str, now: &str) -> String {
    fn sections(list: &str) -> Vec<(Option<&str>, Vec<&str>)> {
        let mut out: Vec<(Option<&str>, Vec<&str>)> = vec![(None, Vec::new())];
        for line in list.lines() {
            if line.starts_with("package ") {
                out.push((Some(line), Vec::new()));
            } else {
                out.last_mut().unwrap().1.push(line);
            }
        }
        out
    }
    let before = sections(old);
    let mut text = String::new();
    for (header, lines) in sections(now) {
        let kept = header.and_then(|h| before.iter().find(|(o, _)| *o == Some(h)));
        if let Some(h) = header {
            text += h;
            text += "\n";
        }
        for line in kept.map_or(&lines, |(_, l)| l) {
            text += line;
            text += "\n";
        }
    }
    text
}

/// The packages a list names whose hash is not that of the sources built
/// in, and the standard packages it leaves out: a list to write again.
pub fn stale(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut named = Vec::new();
    for line in list.lines() {
        if let Some(rest) = line.strip_prefix("package ") {
            let Some((path, hash, reached)) = header(rest) else {
                continue;
            };
            named.push(path.to_string());
            if source_hash(path, &reached)
                .map(|h| format!("{h:016x}"))
                .as_deref()
                != Some(hash)
            {
                out.push(path.to_string());
            }
        }
    }
    for path in crate::package::std_paths() {
        if !named.iter().any(|n| n == path) {
            out.push(path.to_string());
        }
    }
    out
}

/// The lines of `list` that the verifier now refutes: checks of a function
/// with a goal that fails for some input. A goal the solver gives up on
/// (out of time) is not one: what was proved once stays proved for the
/// same sources, and how long the solver takes depends on the machine.
pub fn refuted(list: &str) -> Result<Vec<String>, String> {
    let src: String = crate::package::std_paths()
        .map(|p| format!("import {p:?}\n"))
        .chain(["pub fn main() {}\n".to_string()])
        .collect();
    let mut found: Result<HashSet<String>, String> = Ok(HashSet::new());
    crate::check_with_before(&src, crate::Mode::Build, |prog| {
        found = crate::verify::verify_std(prog).map(|goals| {
            goals
                .iter()
                .filter(|g| matches!(g.outcome, crate::verify::Outcome::Refuted(_)))
                .map(|g| g.func.clone())
                .collect()
        });
    })
    .map_err(|e| e.to_string())?;
    let failing = found?;
    Ok(list
        .lines()
        .filter(|l| !l.starts_with('#') && !l.starts_with("package "))
        .filter(|l| l.split('\t').next().is_some_and(|f| failing.contains(f)))
        .map(str::to_string)
        .collect())
}
