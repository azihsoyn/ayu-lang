//! The compile cache: machine code Wasmtime compiled, kept on disk between
//! runs.

use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::sync::Mutex;
use std::thread::JoinHandle;
use wasmtime::{Engine, Module};

/// Where compiled modules are kept between runs, once enabled: set once, by
/// the CLI before any run, and read by every [`load_module`].
static COMPILE_CACHE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Keeps the machine code Wasmtime compiles in `dir`, so running the same
/// module again skips compiling it (most of `ayu run`'s start-up time for a
/// large program). The CLI enables it; library users and tests do not.
pub fn enable_compile_cache(dir: std::path::PathBuf) {
    let _ = COMPILE_CACHE.set(dir);
}

/// The most bytes of compiled modules the cache keeps; the oldest go first.
const CACHE_BYTES: u64 = 512 << 20;

/// Cache writes still in progress: a [`load_module`] that compiled pushes
/// its writing thread, and [`finish_compile_cache`] takes them all to join.
static CACHE_WRITES: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Waits for compiled modules still being written to the cache. Call it
/// before the process exits.
pub fn finish_compile_cache() {
    let writes = std::mem::take(&mut *CACHE_WRITES.lock().unwrap());
    for w in writes {
        let _ = w.join();
    }
}

/// Compiles `wasm`, or loads it from the compile cache.
///
/// An entry is named by a hash of the module, the Wasmtime build and the
/// engine's settings, and holds a SHA-256 of its contents ahead of them, so a
/// damaged entry is compiled again rather than loaded.
///
/// Both hashes are aws-lc-rs's SHA-256, which uses the processor's SHA
/// instructions (the `sha2` crate has none on arm64 without its `asm`
/// feature): for the Ayu compiler's module, about 13 MB of machine code, they
/// took 30 ms of a 45 ms start in software.
pub(super) fn load_module(engine: &Engine, wasm: &[u8]) -> Result<Module> {
    use std::hash::{Hash, Hasher};
    let compile = || Module::new(engine, wasm).map_err(|e| anyhow!("invalid module: {e}"));
    let Some(dir) = COMPILE_CACHE.get() else {
        return compile();
    };
    let mut settings = std::hash::DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut settings);
    let name = entry_name(wasm, settings.finish());
    let path = dir.join(format!("{name}.cwasm"));
    if let Ok(bytes) = std::fs::read(&path)
        && let Some(code) = checked(&bytes)
        // Safety: the bytes are what `Module::serialize` wrote for this
        // Wasmtime build and settings (the name covers both), checked whole.
        && let Ok(module) = unsafe { Module::deserialize(engine, code) }
    {
        return Ok(module);
    }
    let module = compile()?;
    // Stored while the program runs; `finish_compile_cache` waits for it.
    let stored = module.clone();
    let write = std::thread::spawn(move || {
        let Ok(code) = stored.serialize() else {
            return;
        };
        let bytes = entry(&code);
        let tmp = dir.join(format!(".{name}.{}", std::process::id()));
        let ok = std::fs::create_dir_all(dir).is_ok()
            && std::fs::write(&tmp, &bytes).is_ok()
            && std::fs::rename(&tmp, &path).is_ok();
        if ok {
            prune_cache(dir);
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    });
    CACHE_WRITES.lock().unwrap().push(write);
    Ok(module)
}

/// The name of the entry for `wasm` with the engine's `settings`: the
/// SHA-256 of both and this build's version, in hex.
fn entry_name(wasm: &[u8], settings: u64) -> String {
    use aws_lc_rs::digest::{Context, SHA256};
    let mut key = Context::new(&SHA256);
    key.update(wasm);
    key.update(&settings.to_le_bytes());
    key.update(env!("AYU_VERSION").as_bytes());
    key.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// An entry's bytes for machine code `code`: its SHA-256, then the code.
fn entry(code: &[u8]) -> Vec<u8> {
    let mut bytes = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, code)
        .as_ref()
        .to_vec();
    bytes.extend_from_slice(code);
    bytes
}

/// The machine code an entry holds, if its SHA-256 says it is whole.
fn checked(bytes: &[u8]) -> Option<&[u8]> {
    let (sum, code) = bytes.split_at_checked(32)?;
    let whole = !code.is_empty()
        && aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, code).as_ref() == sum;
    whole.then_some(code)
}

/// Removes the oldest entries until the cache holds at most [`CACHE_BYTES`].
fn prune_cache(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let entries: Vec<_> = entries.filter_map(Result::ok).collect();
    // Writes cut short (a server stopped with ^C) leave a temporary file.
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    for e in &entries {
        let stale = e.file_name().to_string_lossy().starts_with('.')
            && e.metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t < hour_ago);
        if stale {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = entries
        .iter()
        .filter(|e| e.path().extension().is_some_and(|x| x == "cwasm"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= CACHE_BYTES {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    /// The hashes are the `sha2` crate's, which the cache used before: the
    /// entries it wrote keep their names and still load.
    #[test]
    fn entries_are_as_before() {
        let wasm = b"\0asm\x01\0\0\0 and more";
        let mut key = Sha256::new();
        key.update(wasm);
        key.update(7u64.to_le_bytes());
        key.update(env!("AYU_VERSION"));
        let old: String = key.finalize().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(entry_name(wasm, 7), old);
        let code = vec![5u8; 100_000];
        let mut written = Sha256::digest(&code).to_vec();
        written.extend_from_slice(&code);
        assert_eq!(entry(&code), written);
        assert_eq!(checked(&written), Some(&code[..]));
    }

    /// A damaged entry, or one cut short, is not loaded.
    #[test]
    fn damaged_entries_are_refused() {
        let mut bytes = entry(b"machine code");
        assert!(checked(&bytes).is_some());
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert_eq!(checked(&bytes), None);
        assert_eq!(checked(&entry(b"")), None);
        assert_eq!(checked(&bytes[..20]), None);
    }
}
