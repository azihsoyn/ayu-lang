//! `ayu build --selfhost` (SPEC §14, step 15): a program built by the
//! compiler written in Ayu (`selfhost/`) and not by this one.
//!
//! The Ayu compiler reads the prelude, the standard packages and the time
//! zones from `src/`, as it does in the repository. So `ayu` writes them,
//! with the compiler's own sources, into a directory of its home
//! (`$AYU_HOME/selfhost/<hash>`), builds the compiler there once with this
//! compiler, and runs it there for each program. The hash is of all of it
//! and of this `ayu`, so a directory is never used by another.

use std::path::{Path, PathBuf};

mod sources {
    include!(concat!(env!("OUT_DIR"), "/selfhost.rs"));
}

/// The program, from the directory, that builds a module.
pub const COMPILER: &str = "selfhost/codegen";

/// The compiler built, in the directory.
pub const BUILT: &str = "codegen.wasm";

/// What the Ayu compiler reads, by its path from the directory it runs in.
fn files() -> Vec<(String, &'static [u8])> {
    let mut all: Vec<(String, &'static [u8])> = sources::SOURCES
        .iter()
        .map(|(p, b)| (p.to_string(), *b))
        .collect();
    // One file: the prelude is the files of `src/prelude` one after another,
    // as the compiler has it.
    all.push(("src/prelude/prelude.ayu".into(), crate::PRELUDE.as_bytes()));
    for p in crate::package::std_packages() {
        let dir = format!("src/{}", p.path);
        for (name, text) in p.files {
            all.push((format!("{dir}/{name}"), text.as_bytes()));
        }
        all.push((format!("{dir}/ayu.proofs"), p.proofs.as_bytes()));
    }
    all.push(("src/tzdata/zones.bin".into(), crate::tzdata::zones_bin()));
    all
}

/// FNV-1a over `bytes`, from `h`.
fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// What tells this `ayu` from another: its version, and the size and time of
/// its executable (a development build keeps its version).
fn this_ayu() -> String {
    let exe = std::env::current_exe()
        .and_then(std::fs::metadata)
        .map(|m| {
            let at = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{} {at}", m.len())
        })
        .unwrap_or_default();
    format!("{} {exe}", env!("AYU_VERSION"))
}

/// The directory of `home` that holds the Ayu compiler's files, written if
/// it is not there: whether the compiler is built in it yet, too.
pub fn directory(home: &Path) -> Result<(PathBuf, bool), String> {
    let files = files();
    let mut h = fnv(this_ayu().as_bytes(), 0xcbf2_9ce4_8422_2325);
    for (path, bytes) in &files {
        h = fnv(bytes, fnv(path.as_bytes(), h));
    }
    let parent = home.join("selfhost");
    let dir = parent.join(format!("{h:016x}"));
    if dir.is_dir() {
        return Ok((dir.clone(), dir.join(BUILT).is_file()));
    }
    // Written beside it, then moved, so that a directory is whole or not
    // there.
    let tmp = parent.join(format!("{h:016x}.{}", std::process::id()));
    let write = || -> std::io::Result<()> {
        for (path, bytes) in &files {
            let at = tmp.join(path);
            if let Some(d) = at.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(at, bytes)?;
        }
        Ok(())
    };
    let wrote = write().map_err(|e| format!("writing {}: {e}", tmp.display()));
    if let Err(e) = wrote {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if std::fs::rename(&tmp, &dir).is_err() {
        // Another `ayu` wrote it first.
        let _ = std::fs::remove_dir_all(&tmp);
        if !dir.is_dir() {
            return Err(format!("could not write {}", dir.display()));
        }
    }
    Ok((dir.clone(), dir.join(BUILT).is_file()))
}

/// What the Ayu compiler printed after `--ends`: how the program's `main`
/// ends (`entry::Ends`), from the line `ends int`, `ends result` or `ends
/// none` that comes first, and the rest. Without that line (an error), the
/// whole.
pub fn ends_of(printed: &str) -> Result<(Option<crate::entry::Ends>, &str), String> {
    let Some((first, rest)) = printed.split_once('\n') else {
        return Ok((None, printed));
    };
    let ends = match first.strip_prefix("ends ") {
        None => return Ok((None, printed)),
        Some("int") => Some(crate::entry::Ends::Int),
        Some("result") => Some(crate::entry::Ends::Result),
        Some("none") => None,
        Some(other) => {
            return Err(format!(
                "the Ayu compiler printed {other:?} where how `main` ends was"
            ));
        }
    };
    Ok((ends, rest))
}

/// The module that the Ayu compiler printed, as the hex digits of its
/// bytes; or why there is none.
pub fn module_of(printed: &str) -> Result<Vec<u8>, String> {
    let text = printed.trim();
    if let Some(e) = text.strip_prefix("error: ") {
        return Err(e.to_string());
    }
    bytes_of(text)
}

/// The bytes that `digits` are the hex digits of, two for each, as
/// `selfhost/codegen` prints them.
pub fn bytes_of(digits: &str) -> Result<Vec<u8>, String> {
    let wrong = || format!("the Ayu compiler printed {digits:.40?} where hex digits were");
    let digits = digits.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return Err(wrong());
    }
    let value = |c: u8| (c as char).to_digit(16);
    let (pairs, _) = digits.as_chunks::<2>();
    pairs
        .iter()
        .map(|&[hi, lo]| match (value(hi), value(lo)) {
            (Some(hi), Some(lo)) => Ok((hi * 16 + lo) as u8),
            _ => Err(wrong()),
        })
        .collect()
}

/// What the Ayu compiler printed for a page (`--page`): the module, whether
/// the app is lean (see `updates::last_lean`), and what the build says of
/// the page (`updates.json`), if `main` makes an app; or why there is none.
pub fn page_of(printed: &str) -> Result<(Vec<u8>, bool, Option<String>), String> {
    let mut lines = printed.splitn(3, '\n');
    let module = module_of(lines.next().unwrap_or(""))?;
    let lean = match lines.next() {
        Some("lean") => true,
        Some("parts") => false,
        other => {
            return Err(format!(
                "the Ayu compiler printed {other:?} where `lean` or `parts` was"
            ));
        }
    };
    let report = lines.next().unwrap_or("").trim_end();
    let report = (report != "no page").then(|| format!("{report}\n"));
    Ok((module, lean, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_how_main_ends() {
        use crate::entry::Ends;
        assert_eq!(ends_of("ends int\n0061\n"), Ok((Some(Ends::Int), "0061\n")));
        assert_eq!(ends_of("ends result\n1\n"), Ok((Some(Ends::Result), "1\n")));
        assert_eq!(ends_of("ends none\n1\n"), Ok((None, "1\n")));
        assert_eq!(ends_of("error: no\n"), Ok((None, "error: no\n")));
        assert!(ends_of("ends maybe\n1\n").is_err());
    }

    #[test]
    fn reads_a_page() {
        assert_eq!(
            page_of("0061\nlean\n{\n  \"own_code\": true\n}\n\n"),
            Ok((
                vec![0, 97],
                true,
                Some("{\n  \"own_code\": true\n}\n".into())
            ))
        );
        assert_eq!(
            page_of("0061\nparts\nno page\n\n"),
            Ok((vec![0, 97], false, None))
        );
        assert!(page_of("error: 1:2: no").is_err());
        assert!(page_of("0061\n").is_err());
    }

    #[test]
    fn reads_a_module_or_an_error() {
        assert_eq!(module_of("0061736d\n"), Ok(vec![0, 97, 115, 109]));
        assert_eq!(module_of("00FF"), Ok(vec![0, 255]));
        assert_eq!(module_of("error: 3:4: no"), Err("3:4: no".into()));
        assert!(module_of("006").is_err());
        assert!(module_of("0 97").is_err());
        assert!(module_of("0g").is_err());
    }

    #[test]
    fn has_what_the_compiler_reads() {
        let all = files();
        for want in [
            "selfhost/ayu.toml",
            "selfhost/codegen/main.ayu",
            "src/prelude/prelude.ayu",
            "src/std/json/json.ayu",
            "src/std/json/ayu.proofs",
            "src/tzdata/zones.bin",
        ] {
            assert!(all.iter().any(|(p, _)| p == want), "{want}");
        }
    }
}
