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
pub(super) fn load_module(engine: &Engine, wasm: &[u8]) -> Result<Module> {
    use sha2::{Digest, Sha256};
    use std::hash::{Hash, Hasher};
    let compile = || Module::new(engine, wasm).map_err(|e| anyhow!("invalid module: {e}"));
    let Some(dir) = COMPILE_CACHE.get() else {
        return compile();
    };
    let mut settings = std::hash::DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut settings);
    let mut key = Sha256::new();
    key.update(wasm);
    key.update(settings.finish().to_le_bytes());
    key.update(env!("CARGO_PKG_VERSION"));
    let name: String = key.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("{name}.cwasm"));
    if let Ok(bytes) = std::fs::read(&path)
        && bytes.len() > 32
        && Sha256::digest(&bytes[32..])[..] == bytes[..32]
        // Safety: the bytes are what `Module::serialize` wrote for this
        // Wasmtime build and settings (the name covers both), checked whole.
        && let Ok(module) = unsafe { Module::deserialize(engine, &bytes[32..]) }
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
        let mut bytes = Sha256::digest(&code).to_vec();
        bytes.extend_from_slice(&code);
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
