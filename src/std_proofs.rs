//! The checks of the standard packages that the verifier proves, worked out
//! when the compiler is built (SPEC §7.1, "Proved once for every build").
//!
//! The standard packages are built into the compiler, so what `--verify`
//! proves of them is the same for every program. `src/std/proved.txt` lists
//! those checks, each package under a hash of what its proofs rest on: its
//! own files, those of the standard packages it imports, and the prelude.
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

/// What a package's proofs rest on, hashed: its files, those of the
/// standard packages it imports (and theirs), and the prelude.
pub fn source_hash(package: &str) -> Option<u64> {
    let mut seen = vec![package.to_string()];
    let mut i = 0;
    let mut h = fnv(crate::PRELUDE.as_bytes(), 0xcbf2_9ce4_8422_2325);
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
            let mut parts = rest.split(' ');
            let (Some(path), Some(hash)) = (parts.next(), parts.next()) else {
                current = false;
                continue;
            };
            current = source_hash(path).map(|h| format!("{h:016x}")).as_deref() == Some(hash);
        } else if current
            && let [func, kind, n, text] = line.splitn(4, '\t').collect::<Vec<_>>()[..]
            && let Ok(n) = n.parse()
        {
            out.insert((func.to_string(), kind.to_string(), text.to_string(), n));
        }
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
    crate::check_with_before(&src, crate::Mode::Build, |prog| {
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
    let mut text = String::from(
        "# The checks of the standard packages that `--verify` proves (see src/std_proofs.rs).\n# Generated: AYU_BLESS=1 cargo test --test std_proofs -- --ignored\n",
    );
    for path in crate::package::std_paths() {
        let hash = source_hash(path).expect("a standard package");
        text += &format!("package {path} {hash:016x}\n");
        for (_, (func, kind, check, n)) in found.iter().filter(|(p, _)| p == path) {
            text += &format!("{func}\t{kind}\t{n}\t{check}\n");
        }
    }
    Ok(text)
}

/// The packages a list names whose hash is not that of the sources built
/// in, and the standard packages it leaves out: a list to write again.
pub fn stale(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut named = Vec::new();
    for line in list.lines() {
        if let Some(rest) = line.strip_prefix("package ") {
            let mut parts = rest.split(' ');
            let (path, hash) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            named.push(path.to_string());
            if source_hash(path).map(|h| format!("{h:016x}")).as_deref() != Some(hash) {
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
