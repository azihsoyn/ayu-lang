//! The test modules `ayu test` compiled, kept between runs (SPEC §12.2): a
//! package whose sources did not change is not type-checked and compiled
//! again. Wasmtime's machine code for the module is kept apart, by the
//! module's bytes (`runtime/cache.rs`), so a kept module starts at once.
//!
//! An entry is kept under a key made of the compiler (its version, and the
//! size and time of its executable) and the package's path. With the module
//! it holds what the module was made from: each source file the compiler
//! read, by its SHA-256; the `.ayu` files of each directory those were in, so
//! a file added to a package counts; and the project's `ayu.toml` and
//! `ayu.lock`, or that there were none. The entry is used only if all of
//! these are as they were; anything else, an error included, compiles again.
//! The oldest entries go once they pass [`BYTES`].

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Where the tests seen passing are kept (`runtime/kept.rs`), for a run
/// with these options; `None` with `AYU_NO_CACHE`.
pub fn passes(options: &crate::runtime::TestOptions) -> Option<crate::runtime::kept::Kept> {
    let dir = dir()?.with_file_name("passes");
    // What else a run depends on: how `ayu test` runs it, and the range
    // checks the code was made with.
    let how = format!(
        "seed {} explore {} preemptions {:?} schedule {:?} max_work {} debug {} ranges {:?}",
        options.seed,
        options.explore,
        options.preemptions,
        options.schedule,
        options.max_work,
        options.debug,
        std::env::var_os("AYU_NO_RANGE"),
    );
    let kept = crate::runtime::kept::Kept::new(dir, &compiler(), &how);
    kept.prune();
    Some(kept)
}

/// Where kept modules are, or `None` when they are not kept (`AYU_NO_CACHE`).
pub fn dir() -> Option<PathBuf> {
    if std::env::var_os("AYU_NO_CACHE").is_some() {
        return None;
    }
    Some(
        crate::module::Fetcher::from_env()
            .home
            .join("cache")
            .join("tests"),
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The compiler that makes the modules: a module another one made is not
/// used, as std, the prelude and code generation may differ.
pub fn compiler() -> String {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::metadata(p).ok());
    let (len, time) = exe.map_or((0, 0), |m| {
        let time = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        (m.len(), time)
    });
    format!("{} {len} {time}", env!("CARGO_PKG_VERSION"))
}

fn key(unit: &Path) -> String {
    let path = unit.canonicalize().unwrap_or_else(|_| unit.to_path_buf());
    // `AYU_NO_RANGE` changes the code generated.
    let ranges = std::env::var_os("AYU_NO_RANGE").unwrap_or_default();
    sha(format!(
        "{}\n{}\n{}",
        compiler(),
        path.display(),
        ranges.to_string_lossy()
    )
    .as_bytes())
}

/// The `.ayu` files of `dir`, by name, in order.
fn listing(dir: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ayu"))
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names.join("/")
}

/// What a module was made from, one line each: `file <sha> <path>`,
/// `dir <listing> <path>`, `none <path>` for a file that was not there.
fn made_from(unit: &Path, files: &[PathBuf]) -> Option<String> {
    let mut lines = Vec::new();
    let mut dirs = Vec::new();
    for f in files {
        // A file of std or the prelude is the compiler's own.
        let Ok(bytes) = std::fs::read(f) else {
            continue;
        };
        let f = f.canonicalize().ok()?;
        lines.push(format!("file {} {}", sha(&bytes), f.display()));
        if let Some(d) = f.parent()
            && !dirs.contains(&d.to_path_buf())
        {
            dirs.push(d.to_path_buf());
        }
    }
    for d in &dirs {
        lines.push(format!(
            "dir {} {}",
            sha(listing(d).as_bytes()),
            d.display()
        ));
    }
    let start = if unit.is_dir() {
        unit
    } else {
        unit.parent().unwrap_or(Path::new("."))
    };
    let root = crate::package::project_root(start);
    for name in ["ayu.toml", "ayu.lock"] {
        let p = root.join(name);
        match std::fs::read(&p) {
            Ok(bytes) => lines.push(format!("file {} {}", sha(&bytes), p.display())),
            Err(_) => lines.push(format!("none - {}", p.display())),
        }
    }
    Some(lines.join("\n"))
}

/// Whether each line of `made_from` still holds.
fn holds(made_from: &str) -> bool {
    made_from.lines().all(|line| {
        let mut f = line.splitn(3, ' ');
        let (Some(kind), Some(what), Some(path)) = (f.next(), f.next(), f.next()) else {
            return false;
        };
        let path = Path::new(path);
        match kind {
            "file" => std::fs::read(path).is_ok_and(|b| sha(&b) == what),
            "dir" => sha(listing(path).as_bytes()) == what,
            "none" => !path.exists(),
            _ => false,
        }
    })
}

/// How much the kept modules take at most.
const BYTES: u64 = 256 << 20;

/// Between what a module was made from and the module, in an entry.
const SPLIT: &[u8] = b"\n\0\n";

/// The module kept for `unit`, if what it was made from is unchanged.
pub fn get(dir: &Path, unit: &Path) -> Option<Vec<u8>> {
    let entry = std::fs::read(dir.join(key(unit))).ok()?;
    let at = entry.windows(SPLIT.len()).position(|w| w == SPLIT)?;
    let made_from = std::str::from_utf8(&entry[..at]).ok()?;
    if !holds(made_from) {
        return None;
    }
    Some(entry[at + SPLIT.len()..].to_vec())
}

/// Keeps `wasm`, made for `unit` from `files`. A failure to keep it only
/// means the next run compiles again.
pub fn put(dir: &Path, unit: &Path, files: &[PathBuf], wasm: &[u8]) {
    let Some(made_from) = made_from(unit, files) else {
        return;
    };
    let k = key(unit);
    let _ = std::fs::create_dir_all(dir);
    let mut entry = made_from.into_bytes();
    entry.extend_from_slice(SPLIT);
    entry.extend_from_slice(wasm);
    // One file, written under a name of its own and then renamed, so that a
    // run beside this one reads a whole entry or none.
    let tmp = dir.join(format!("{k}.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, &entry).is_ok() && std::fs::rename(&tmp, dir.join(&k)).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    prune(dir);
}

/// Removes the oldest entries until they take at most [`BYTES`], and what
/// a write cut short left over an hour ago.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let mut kept = Vec::new();
    for e in entries.filter_map(Result::ok) {
        let Ok(m) = e.metadata() else { continue };
        let Ok(time) = m.modified() else { continue };
        if e.path().extension().is_some_and(|x| x == "tmp") {
            if time < hour_ago {
                let _ = std::fs::remove_file(e.path());
            }
            continue;
        }
        kept.push((time, m.len(), e.path()));
    }
    let mut total: u64 = kept.iter().map(|k| k.1).sum();
    kept.sort();
    for (_, len, path) in kept {
        if total <= BYTES {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}
