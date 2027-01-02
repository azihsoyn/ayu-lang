//! The `Fs` imports. Every result is recorded, and a replay answers from the
//! recording: it reads no file, and writes none.
//!
//! With `[fs]` in `ayu.toml` (SPEC §12.5), every call that names a path is
//! checked against its directories right before the file is touched
//! ([`allowed`]), inside the call's `real` closure: a refusal is the call's
//! error, recorded like any other, and a replay gives it back without
//! checking again.

use super::Data;
use super::cancel::Interrupt;
use super::memory::{bytes_place, link_take, memory_ptr, read_object, string_arg, write_bytes};
use super::record::{blocking_call, blocking_leaving_call, host_call, leaving_call, left, value};
use crate::dirs::{Access, Resolved};
use crate::replay::{Arg, Asked, Outcome};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Seek, Write};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use wasmtime::{Caller, Linker};

/// The file a call goes to: the path the program gave, or under `[fs]`
/// its canonical path ([`Resolved::check`]).
struct Target {
    path: PathBuf,
    /// Under `[fs]`: the path was checked, and is opened without following
    /// a link at its end.
    limited: bool,
}

/// Where a call that does `access` to `path` goes: the path itself without
/// `[fs]`; with it, the canonical path if it is inside a directory listed
/// for that, else the error the call gives (SPEC §12.5).
fn allowed(fs: Option<&Resolved>, path: &str, access: Access) -> Result<Target, String> {
    match fs {
        None => Ok(Target {
            path: PathBuf::from(path),
            limited: false,
        }),
        Some(dirs) => dirs.check(path, access).map(|path| Target {
            path,
            limited: true,
        }),
    }
}

impl Target {
    /// Opens the file. Under `[fs]`, on Unix, a link at the end of the path
    /// is not followed (`O_NOFOLLOW`): one put there after the check fails
    /// the open instead of leading outside. A directory on the way swapped
    /// for a link between the check and the open is not caught (SPEC
    /// §12.5).
    fn open(&self, options: &mut OpenOptions) -> std::io::Result<std::fs::File> {
        #[cfg(unix)]
        if self.limited {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW);
        }
        options.open(&self.path)
    }

    /// Its metadata; under `[fs]`, of a link at the end rather than of
    /// what it points to.
    fn metadata(&self) -> std::io::Result<std::fs::Metadata> {
        if self.limited {
            std::fs::symlink_metadata(&self.path)
        } else {
            std::fs::metadata(&self.path)
        }
    }
}

/// `read_file`: the text of the file at `path`.
fn read_text(path: &str, fs: Option<&Resolved>) -> Result<Vec<u8>, String> {
    let target = allowed(fs, path, Access::Read)?;
    let mut bytes = Vec::new();
    target
        .open(OpenOptions::new().read(true))
        .and_then(|mut f| f.read_to_end(&mut bytes))
        .map_err(|e| format!("{path}: {e}"))?;
    match String::from_utf8(bytes) {
        Ok(s) => Ok(s.into_bytes()),
        Err(_) => Err(format!("{path}: not UTF-8 text")),
    }
}

/// `write_file`: the file at `path` holds `text`.
fn write_text(path: &str, text: &str, fs: Option<&Resolved>) -> Result<(), String> {
    let target = allowed(fs, path, Access::Write)?;
    target
        .open(OpenOptions::new().write(true).create(true).truncate(true))
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| format!("{path}: {e}"))
}

/// Links the `ayu:fs` imports.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            "ayu:fs",
            "read",
            |mut caller: Caller<'_, T>, path: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                let fs = super::fs_for(&mut caller);
                leaving_call(
                    &mut caller,
                    "fs.read",
                    || Asked::new(&[Arg::Text(&path)]),
                    || left(read_text(&path, fs.as_deref())),
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "write",
            |mut caller: Caller<'_, T>, path: i32, text: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                let text = string_arg(&mut caller, text);
                let fs = super::fs_for(&mut caller);
                leaving_call(
                    &mut caller,
                    "fs.write",
                    || Asked::new(&[Arg::Text(&path)]).wrote(text.as_bytes()),
                    || match write_text(&path, &text, fs.as_deref()) {
                        Ok(()) => value(0),
                        Err(e) => left(Err(e)),
                    },
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "exists",
            |mut caller: Caller<'_, T>, path: i32| -> wasmtime::Result<i32> {
                let path = string_arg(&mut caller, path);
                let fs = super::fs_for(&mut caller);
                // A path outside `[fs]` is not there, as far as the program
                // can tell: `file_exists` has no error to give.
                let o = host_call(
                    &mut caller,
                    "fs.exists",
                    || Asked::new(&[Arg::Text(&path)]),
                    || {
                        value(
                            allowed(fs.as_deref(), &path, Access::Read)
                                .is_ok_and(|t| t.path.exists()) as i64,
                        )
                    },
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "local_zone",
            |mut caller: Caller<'_, T>| -> wasmtime::Result<i64> {
                // Not checked against `[fs]`: it reads where one link
                // points, and nothing of any file.
                leaving_call(
                    &mut caller,
                    "fs.local_zone",
                    || Asked::new(&[]),
                    || match local_zone() {
                        Some(name) => left(Ok(name.into_bytes())),
                        None => value(-1),
                    },
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "list",
            |mut caller: Caller<'_, T>, path: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                let fs = super::fs_for(&mut caller);
                leaving_call(
                    &mut caller,
                    "fs.list",
                    || Asked::new(&[Arg::Text(&path)]),
                    || {
                        left(
                            allowed(fs.as_deref(), &path, Access::Read)
                                .and_then(|t| list_dir(&path, &t.path)),
                        )
                    },
                )
            },
        )
        .map_err(e)?;
    link_pieces(linker)?;
    link_take(linker, "ayu:fs")
}

/// The names in the directory at `dir` (`path` as the program gave it),
/// sorted, one a line.
fn list_dir(path: &str, dir: &std::path::Path) -> Result<Vec<u8>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{path}: {e}"))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{path}: {e}"))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| format!("{path}: the name {n:?} is not UTF-8 text"))?;
        if name.contains('\n') {
            return Err(format!("{path}: the name {name:?} has a line break"));
        }
        names.push(name);
    }
    names.sort();
    Ok(names.join("\n").into_bytes())
}

// ------------------------------------------------------------ files in pieces
//
// Beneath the prelude's `file_size`, `fold_chunks`, `read_range` and
// `write_chunks` (SPEC §6.1). A `read_range` opens the file, checks that it
// is the version the program has, reads and closes it, all in one call. A
// fold's file stays open from its first chunk to its last ([`Reading`]:
// opening it for each chunk cost as much as reading it), and the host
// closes it: at the last chunk, a `Stop`, an error, and the end of its
// task, so a trap or a cancellation leaves none open, and the program never
// holds a file. A write goes to a new file beside the target, which only
// the last call renames into place; the host removes it on an error, a
// cancellation, or the end of the task that made it (a trap too).

/// How many bytes a chunk of a fold is at most: 256 KiB. Each chunk opens
/// the file and closes it, which at 64 KiB was about a fifth of what
/// `x-cli/wc` takes over a file of 47 MB.
pub const CHUNK: u64 = 256 * 1024;

/// The chunk size: [`CHUNK`], or a test's (`AYU_TEST_FS_CHUNK`, which only
/// the tests set: a small file read in many chunks).
#[doc(hidden)]
pub fn chunk_size() -> u64 {
    static SIZE: LazyLock<u64> = LazyLock::new(|| {
        std::env::var("AYU_TEST_FS_CHUNK")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(CHUNK)
    });
    *SIZE
}

/// How long a fold's chunk waits before it reads, for a test
/// (`AYU_TEST_FS_SLOW_MS`, which only the tests set): a read that is still
/// going when its run has ended.
static SLOW: LazyLock<Option<std::time::Duration>> = LazyLock::new(|| {
    std::env::var("AYU_TEST_FS_SLOW_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map(std::time::Duration::from_millis)
});

/// A file's version, as the program holds it: its size, then what tells
/// one content of it from another without reading it: the modification
/// time, and the device and inode, so that a file replaced by another (a
/// rename onto it) is another version even with the same time.
fn stamp(meta: &std::fs::Metadata) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    #[cfg(unix)]
    let id = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", meta.dev(), meta.ino())
    };
    #[cfg(not(unix))]
    let id = "-".to_string();
    format!("{} {modified} {id}", meta.len())
}

/// `file_size`: the file's size and version, as [`stamp`] writes them.
fn stat(path: &str, fs: Option<&Resolved>) -> Result<Vec<u8>, String> {
    let target = allowed(fs, path, Access::Read)?;
    let meta = target.metadata().map_err(|e| format!("{path}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{path}: not a file"));
    }
    Ok(stamp(&meta).into_bytes())
}

/// What a piece is read for: a chunk of a fold, at most [`chunk_size`]
/// bytes, or a `read_range`, exactly the bytes asked.
#[derive(Clone, Copy)]
enum Piece {
    Chunk,
    Range,
}

/// Reads a piece of the file at `path`, if it is still the version
/// `version`, and closes it: the bytes from `from`, `len` of them (at most a
/// chunk of them for a fold). A task cancelled or past its deadline reads
/// nothing.
fn read_piece(
    path: &str,
    from: i64,
    len: i64,
    version: &str,
    piece: Piece,
    interrupt: &Interrupt,
    fs: Option<&Resolved>,
) -> Result<Vec<u8>, String> {
    if let Some(why) = interrupt.why() {
        return Err(why);
    }
    let target = allowed(fs, path, Access::Read)?;
    let (Ok(from), Ok(len)) = (u64::try_from(from), u64::try_from(len)) else {
        return Err(format!(
            "{path}: a range starts at 0 or after and has 0 bytes or more, not {from} and {len}"
        ));
    };
    let mut file = target
        .open(OpenOptions::new().read(true))
        .map_err(|e| format!("{path}: {e}"))?;
    let meta = file.metadata().map_err(|e| format!("{path}: {e}"))?;
    if stamp(&meta) != version {
        return Err(format!(
            "{path}: the file changed: it is no longer the version it was when its size was read"
        ));
    }
    let n = match piece {
        Piece::Chunk => len.min(chunk_size()),
        Piece::Range => len,
    };
    let end = from.saturating_add(n);
    if end > meta.len() {
        return Err(format!(
            "{path}: bytes {from} to {end} are past its end, at {}",
            meta.len()
        ));
    }
    file.seek(std::io::SeekFrom::Start(from))
        .map_err(|e| format!("{path}: {e}"))?;
    let mut bytes = vec![0; n as usize];
    file.read_exact(&mut bytes)
        .map_err(|e| format!("{path}: {e}"))?;
    Ok(bytes)
}

/// A place in a program's memory, given to the thread that reads into it.
struct Place(*mut u8);

// SAFETY: the bytes at it are used by that thread alone, while the task
// that gave it waits for the read.
unsafe impl Send for Place {}

/// The file a fold is reading, open from its first chunk to its last, so
/// that a chunk does not open it again (which cost as much as reading it).
/// It is its task's: closed at the fold's last chunk, at its `Stop` (the
/// prelude says so), at an error, and with the task, so a trap or a
/// cancellation leaves none open, as with a file being written.
#[derive(Debug)]
pub(super) struct Reading {
    /// The path as the program gave it.
    path: String,
    version: String,
    file: std::fs::File,
}

/// Reads a chunk of the file at `path` into `into`, if it is still the
/// version `version`: the bytes from `from`, as many as `into` holds, the
/// file has from there, and a chunk has at most. How many were read. As
/// [`read_piece`], without a buffer of the host's between, and the file
/// stays open in `reading` until the chunk that ends it. A `from` below 0
/// reads nothing and closes it: the fold stopped.
fn read_into(
    path: &str,
    from: i64,
    version: &str,
    into: &mut [u8],
    interrupt: &Interrupt,
    fs: Option<&Resolved>,
    reading: &Mutex<Option<Reading>>,
) -> Result<usize, String> {
    if let Some(why) = interrupt.why() {
        // The file is closed, as at any error.
        if let Ok(mut r) = reading.lock() {
            *r = None;
        }
        return Err(why);
    }
    read_kept(path, from, version, into, fs, reading)
}

/// [`read_into`], for a task that goes on.
fn read_kept(
    path: &str,
    from: i64,
    version: &str,
    into: &mut [u8],
    fs: Option<&Resolved>,
    reading: &Mutex<Option<Reading>>,
) -> Result<usize, String> {
    // Taken out: whatever goes wrong below, the file is closed.
    let kept = reading.lock().ok().and_then(|mut r| r.take());
    if from < 0 {
        return Ok(0);
    }
    let from = from as u64;
    let target = allowed(fs, path, Access::Read)?;
    let (mut file, meta) = match kept {
        // The open file is the version's (it was when it was opened, and a
        // version names its device and inode). What is asked again for each
        // chunk is the path: another file renamed onto it is another
        // version, which the open file itself would never show.
        Some(r) if r.path == path && r.version == version => {
            let meta = target.metadata().map_err(|e| format!("{path}: {e}"))?;
            (r.file, meta)
        }
        _ => {
            let file = target
                .open(OpenOptions::new().read(true))
                .map_err(|e| format!("{path}: {e}"))?;
            let meta = file.metadata().map_err(|e| format!("{path}: {e}"))?;
            (file, meta)
        }
    };
    if stamp(&meta) != version {
        return Err(format!(
            "{path}: the file changed: it is no longer the version it was when its size was read"
        ));
    }
    let n = (into.len() as u64)
        .min(chunk_size())
        .min(meta.len().saturating_sub(from)) as usize;
    file.seek(std::io::SeekFrom::Start(from))
        .map_err(|e| format!("{path}: {e}"))?;
    if let Some(wait) = *SLOW {
        std::thread::sleep(wait);
    }
    file.read_exact(&mut into[..n])
        .map_err(|e| format!("{path}: {e}"))?;
    if from + (n as u64) < meta.len()
        && let Ok(mut r) = reading.lock()
    {
        *r = Some(Reading {
            path: path.to_string(),
            version: version.to_string(),
            file,
        });
    }
    Ok(n)
}

/// A file being written by `write_chunks`: the new file beside the target,
/// open, and the task it belongs to.
struct Writer {
    task: u64,
    /// The path as the program gave it, for errors.
    name: String,
    target: PathBuf,
    new: PathBuf,
    /// Out while a write of it runs (on a thread of its own on greent).
    file: Option<std::fs::File>,
}

/// The files being written, by handle.
static WRITERS: LazyLock<Mutex<HashMap<i64, Writer>>> = LazyLock::new(Mutex::default);

/// How many files [`WRITERS`] holds, so that a task that ends with none
/// open (nearly every one) does not take its lock: it is the whole
/// process's, and a task ends on every worker at once (`spawn`). A task's
/// own file was counted before it ends, by the task itself.
static WRITING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `fs_create`: a new file beside `path`, named after it, which [`commit`]
/// renames onto it; its handle. Under `[fs]`, `path` is checked for
/// writing, and the new file goes beside its canonical path: in the same
/// directory, so inside the same listed one.
fn create(path: &str, task: u64, fs: Option<&Resolved>) -> Result<i64, String> {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NEXT: AtomicI64 = AtomicI64::new(1);
    let target = allowed(fs, path, Access::Write)?.path;
    let Some(name) = target.file_name().and_then(|n| n.to_str()) else {
        return Err(format!("{path}: not a file's path"));
    };
    let dir = match target.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    if target.is_dir() {
        return Err(format!("{path}: a directory"));
    }
    let handle = NEXT.fetch_add(1, Ordering::Relaxed);
    let new = dir.join(format!(".{name}.{}-{handle}.ayu-new", std::process::id()));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&new)
        .map_err(|e| format!("{path}: {e}"))?;
    // The file keeps the permissions of the one it replaces.
    if let Ok(meta) = std::fs::metadata(&target) {
        let _ = file.set_permissions(meta.permissions());
    }
    WRITING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    WRITERS.lock().unwrap().insert(
        handle,
        Writer {
            task,
            name: path.to_string(),
            target,
            new,
            file: Some(file),
        },
    );
    Ok(handle)
}

/// Removes the new file of `handle`, which is written no more.
fn abandon(handle: i64) {
    let w = WRITERS.lock().unwrap().remove(&handle);
    if let Some(w) = w {
        WRITING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        drop(w.file);
        let _ = std::fs::remove_file(&w.new);
    }
}

/// Takes the open file of `handle`, which `task` made, to write to it.
fn take_file(handle: i64, task: u64) -> Result<(std::fs::File, String), String> {
    let mut writers = WRITERS.lock().unwrap();
    match writers.get_mut(&handle) {
        Some(w) if w.task == task => match w.file.take() {
            Some(f) => Ok((f, w.name.clone())),
            None => Err("the file is being written already".to_string()),
        },
        _ => Err("the file is not being written".to_string()),
    }
}

/// `fs_append`: writes `bytes` to the new file. An error, or the task being
/// cancelled, removes the new file.
fn append(handle: i64, task: u64, bytes: &[u8], interrupt: &Interrupt) -> Result<i64, String> {
    let (mut file, path) = take_file(handle, task)?;
    let wrote = match interrupt.why() {
        Some(why) => Err(why),
        None => file.write_all(bytes).map_err(|e| format!("{path}: {e}")),
    };
    if let Err(e) = wrote {
        drop(file);
        abandon(handle);
        return Err(e);
    }
    // If the task ended meanwhile, its new file is gone, and this is dropped.
    if let Some(w) = WRITERS.lock().unwrap().get_mut(&handle) {
        w.file = Some(file);
    }
    Ok(0)
}

/// `fs_commit`: the new file, written out, takes the target's place.
fn commit(handle: i64, task: u64, interrupt: &Interrupt) -> Result<i64, String> {
    let (file, path) = take_file(handle, task)?;
    let done = match interrupt.why() {
        Some(why) => Err(why),
        None => file.sync_all().map_err(|e| format!("{path}: {e}")),
    };
    drop(file);
    let Some(w) = WRITERS.lock().unwrap().remove(&handle) else {
        return Err("the file is not being written".to_string());
    };
    WRITING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    let done =
        done.and_then(|()| std::fs::rename(&w.new, &w.target).map_err(|e| format!("{path}: {e}")));
    if done.is_err() {
        let _ = std::fs::remove_file(&w.new);
    }
    done.map(|()| 0)
}

/// The task `task` has ended: the new files it was writing and did not
/// finish are removed (SPEC §6.1, `write_chunks`).
pub(crate) fn end_task(task: u64) {
    if WRITING.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        return;
    }
    let handles: Vec<i64> = WRITERS
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, w)| w.task == task)
        .map(|(h, _)| *h)
        .collect();
    handles.into_iter().for_each(abandon);
}

/// The run ends at once (a second signal): every new file is removed.
pub(crate) fn remove_new_files() {
    let handles: Vec<i64> = WRITERS.lock().unwrap().keys().copied().collect();
    handles.into_iter().for_each(abandon);
}

/// The outcome of a call that gives a number, or fails with a message left
/// as [`left`] leaves it.
fn number(r: Result<i64, String>) -> crate::replay::Outcome {
    match r {
        Ok(n) => value(n),
        Err(e) => left(Err(e)),
    }
}

/// Links `stat`, `chunk`, `range`, `take_bytes`, `create`, `append` and
/// `commit` of `ayu:fs`. Each runs on greent's blocking pool.
fn link_pieces<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            "ayu:fs",
            "stat",
            |mut caller: Caller<'_, T>, path: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                let fs = super::fs_for(&mut caller);
                blocking_leaving_call(
                    &mut caller,
                    "fs.stat",
                    (path, fs),
                    |(path, _)| Asked::new(&[Arg::Text(path)]),
                    |(path, fs)| left(stat(path, fs.as_deref())),
                )
            },
        )
        .map_err(e)?;
    for (name, call, piece) in [
        ("chunk", "fs.chunk", Piece::Chunk),
        ("range", "fs.range", Piece::Range),
    ] {
        linker
            .func_wrap(
                "ayu:fs",
                name,
                move |mut caller: Caller<'_, T>,
                      path: i32,
                      from: i64,
                      len: i64,
                      version: i32|
                      -> wasmtime::Result<i64> {
                    let path = string_arg(&mut caller, path);
                    let version = string_arg(&mut caller, version);
                    let interrupt = Interrupt::of(&mut caller);
                    let fs = super::fs_for(&mut caller);
                    blocking_leaving_call(
                        &mut caller,
                        call,
                        (path, version, interrupt, fs),
                        // The version is the one the recorded `fs.stat`
                        // gave, so a replay asks with the same: it is left
                        // out of what the call was asked.
                        |(path, ..)| Asked::new(&[Arg::Text(path), Arg::Int(from), Arg::Int(len)]),
                        move |(path, version, interrupt, fs)| {
                            left(read_piece(
                                path,
                                from,
                                len,
                                version,
                                piece,
                                interrupt,
                                fs.as_deref(),
                            ))
                        },
                    )
                },
            )
            .map_err(e)?;
    }
    linker
        .func_wrap(
            "ayu:fs",
            "chunk_into",
            |mut caller: Caller<'_, T>,
             path: i32,
             from: i64,
             version: i32,
             into: i32|
             -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                let version = string_arg(&mut caller, version);
                let interrupt = Interrupt::of(&mut caller);
                let fs = super::fs_for(&mut caller);
                let memory = caller.get_export("memory");
                let Some((at, room)) = bytes_place(&mut caller, memory.clone(), into) else {
                    return Err(wasmtime::Error::msg(
                        "fs.chunk_into: a buffer out of bounds",
                    ));
                };
                let len = room as i64;
                let reading = caller.data_mut().host().reading.clone();
                if from < 0 {
                    // The fold stopped: its file is closed.
                    if let Ok(mut r) = reading.lock() {
                        *r = None;
                    }
                    return Ok(0);
                }
                // A shared memory is kept by the read itself, below. Another
                // is the run's alone, and is read into only where the read is
                // over before the call returns.
                let shared = match &memory {
                    Some(wasmtime::Extern::SharedMemory(m)) => Some(m.clone()),
                    _ => None,
                };
                let in_place = shared.is_some() || T::blocking_waits();
                // A run that records or replays keeps the bytes with the
                // call, so it reads them as `chunk` does and copies them.
                if caller.data_mut().host().replay.is_some() || !in_place {
                    let o = blocking_call(
                        &mut caller,
                        "fs.chunk",
                        (path, version, interrupt, fs),
                        |(path, ..)| Asked::new(&[Arg::Text(path), Arg::Int(from), Arg::Int(len)]),
                        move |(path, version, interrupt, fs)| {
                            left(read_piece(
                                path,
                                from,
                                len,
                                version,
                                Piece::Chunk,
                                interrupt,
                                fs.as_deref(),
                            ))
                        },
                    )?;
                    if o.ret < 0 {
                        caller.data_mut().host().pending = o.bytes;
                    } else {
                        let n = (o.ret as usize).min(room);
                        write_bytes(&mut caller, memory, at, &o.bytes[..n])?;
                    }
                    return Ok(o.ret);
                }
                // Otherwise the file is read into the program's memory where
                // the buffer is. The task waits in this call and holds the
                // buffer alone, and a memory other tasks may grow (a shared
                // one) never moves, so the place stays the buffer's.
                let place = Place(memory_ptr(&mut caller, memory, at, room)?);
                let o = T::blocking_briefly(&mut caller, move || {
                    let place = place;
                    // On greent a stopped run does not wait for this read
                    // (`Data::blocking_waits`), and its instances may be
                    // gone before it ends: the read holds the memory, which
                    // is there as long as anything holds it.
                    let _memory = shared;
                    // SAFETY: `room` bytes at `place` are inside the memory
                    // (checked by `memory_ptr`), which is there until this
                    // returns: held just above, or the caller's, which waits.
                    // While the task waits here, nothing else reads or
                    // writes them. The call returns before the read only
                    // when the whole run is stopped (greent's `blocking`),
                    // not when one task is cancelled or a deadline passes: a
                    // cancelled task ends between chunks. Once the run is
                    // stopped no task runs on, so nothing is given these
                    // bytes while the read still writes them.
                    let into = unsafe { std::slice::from_raw_parts_mut(place.0, room) };
                    match read_into(
                        &path,
                        from,
                        &version,
                        into,
                        &interrupt,
                        fs.as_deref(),
                        &reading,
                    ) {
                        Ok(n) => Outcome {
                            ret: n as i64,
                            ..Outcome::default()
                        },
                        Err(e) => left(Err(e)),
                    }
                })?;
                if o.ret < 0 {
                    caller.data_mut().host().pending = o.bytes;
                }
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "take_bytes",
            |mut caller: Caller<'_, T>, buf: i32, n: i32| -> wasmtime::Result<()> {
                let bytes = std::mem::take(&mut caller.data_mut().host().pending);
                let n = (n.max(0) as usize).min(bytes.len());
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, &bytes[..n])
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "create",
            |mut caller: Caller<'_, T>, path: i32| -> wasmtime::Result<i64> {
                let path = string_arg(&mut caller, path);
                let task = caller.data_mut().host().task.0;
                let fs = super::fs_for(&mut caller);
                blocking_leaving_call(
                    &mut caller,
                    "fs.create",
                    (path, fs),
                    |(path, _)| Asked::new(&[Arg::Text(path)]),
                    move |(path, fs)| number(create(path, task, fs.as_deref())),
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "append",
            |mut caller: Caller<'_, T>, handle: i64, bytes: i32| -> wasmtime::Result<i64> {
                let memory = caller.get_export("memory");
                let bytes =
                    read_object(&mut caller, memory, bytes as u32 as i64, 8).unwrap_or_default();
                let task = caller.data_mut().host().task.0;
                let interrupt = Interrupt::of(&mut caller);
                blocking_leaving_call(
                    &mut caller,
                    "fs.append",
                    (bytes, interrupt),
                    // What it wrote is kept by its hash and length (SPEC
                    // §12.8): a replay compares what the program writes.
                    |(bytes, _)| Asked::new(&[Arg::Int(handle)]).wrote_hash(bytes),
                    move |(bytes, interrupt)| number(append(handle, task, bytes, interrupt)),
                )
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:fs",
            "commit",
            |mut caller: Caller<'_, T>, handle: i64| -> wasmtime::Result<i64> {
                let task = caller.data_mut().host().task.0;
                let interrupt = Interrupt::of(&mut caller);
                blocking_leaving_call(
                    &mut caller,
                    "fs.commit",
                    interrupt,
                    |_| Asked::new(&[Arg::Int(handle)]),
                    move |interrupt| number(commit(handle, task, interrupt)),
                )
            },
        )
        .map_err(e)?;
    Ok(())
}

/// Where `/etc/localtime` links to (`/usr/share/zoneinfo/Asia/Tokyo`, or
/// macOS's `/var/db/timezone/zoneinfo/Asia/Tokyo`); the prelude takes the
/// zone's name from it.
fn local_zone() -> Option<String> {
    let target = std::fs::read_link("/etc/localtime").ok()?;
    target.to_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of `text` in a directory of this test's, its path and its
    /// version.
    fn file(name: &str, text: &str) -> (PathBuf, String, String) {
        let dir = std::env::temp_dir().join(format!("ayu-fs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.txt");
        std::fs::write(&path, text).unwrap();
        let version = stamp(&std::fs::metadata(&path).unwrap());
        (dir, path.to_str().unwrap().to_string(), version)
    }

    fn open(reading: &Mutex<Option<Reading>>) -> bool {
        reading.lock().unwrap().is_some()
    }

    #[test]
    fn the_file_is_open_between_chunks_and_closed_by_the_last() {
        let (dir, path, version) = file("last", "0123456789");
        let reading = Mutex::new(None);
        let mut chunk = [0u8; 4];
        assert_eq!(
            read_kept(&path, 0, &version, &mut chunk, None, &reading),
            Ok(4)
        );
        assert_eq!(&chunk, b"0123");
        assert!(open(&reading));
        assert_eq!(
            read_kept(&path, 4, &version, &mut chunk, None, &reading),
            Ok(4)
        );
        assert_eq!(&chunk, b"4567");
        assert!(open(&reading));
        // The last one: fewer bytes than there is room for, and the file is
        // closed with nobody saying so.
        assert_eq!(
            read_kept(&path, 8, &version, &mut chunk, None, &reading),
            Ok(2)
        );
        assert_eq!(&chunk[..2], b"89");
        assert!(!open(&reading));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_fold_that_stops_closes_its_file() {
        let (dir, path, version) = file("stop", "0123456789");
        let reading = Mutex::new(None);
        let mut chunk = [0u8; 4];
        assert_eq!(
            read_kept(&path, 0, &version, &mut chunk, None, &reading),
            Ok(4)
        );
        assert!(open(&reading));
        assert_eq!(
            read_kept(&path, -1, &version, &mut [], None, &reading),
            Ok(0)
        );
        assert!(!open(&reading));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The failure of a reader that keeps a file open: another file is
    /// renamed onto the path (how an editor or a deploy saves), and the
    /// reader goes on with the old one, giving a mix that was never a file.
    #[test]
    fn a_file_replaced_under_the_fold_is_an_error_not_the_old_file() {
        let (dir, path, version) = file("replaced", "0123456789");
        let reading = Mutex::new(None);
        let mut chunk = [0u8; 4];
        assert_eq!(
            read_kept(&path, 0, &version, &mut chunk, None, &reading),
            Ok(4)
        );
        let new = dir.join("new.txt");
        std::fs::write(&new, "abcdefghij").unwrap();
        std::fs::rename(&new, &path).unwrap();
        // The open file is still the old one, whose own time and size did
        // not change: it is the path that is asked.
        let err = read_kept(&path, 4, &version, &mut chunk, None, &reading).unwrap_err();
        assert!(err.contains("the file changed"), "{err}");
        assert!(!open(&reading));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_written_in_place_under_the_fold_is_an_error() {
        let (dir, path, version) = file("written", "0123456789");
        let reading = Mutex::new(None);
        let mut chunk = [0u8; 4];
        assert_eq!(
            read_kept(&path, 0, &version, &mut chunk, None, &reading),
            Ok(4)
        );
        {
            use std::io::Write;
            let mut f = OpenOptions::new().append(true).open(&path).unwrap();
            f.write_all(b"more").unwrap();
        }
        let err = read_kept(&path, 4, &version, &mut chunk, None, &reading).unwrap_err();
        assert!(err.contains("the file changed"), "{err}");
        assert!(!open(&reading));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two folds of one task, one inside the other (the inner in the
    /// outer's function): each chunk is its own file's, at its own place.
    #[test]
    fn a_fold_inside_another_reads_its_own_file() {
        let (dir, path, version) = file("inner", "0123456789");
        let other = dir.join("other.txt");
        std::fs::write(&other, "abcdefghij").unwrap();
        let other_version = stamp(&std::fs::metadata(&other).unwrap());
        let other = other.to_str().unwrap().to_string();
        let reading = Mutex::new(None);
        let mut chunk = [0u8; 4];
        assert_eq!(
            read_kept(&path, 0, &version, &mut chunk, None, &reading),
            Ok(4)
        );
        assert_eq!(
            read_kept(&other, 0, &other_version, &mut chunk, None, &reading),
            Ok(4)
        );
        assert_eq!(&chunk, b"abcd");
        assert_eq!(
            read_kept(&path, 4, &version, &mut chunk, None, &reading),
            Ok(4)
        );
        assert_eq!(&chunk, b"4567");
        // The same file from two places.
        assert_eq!(
            read_kept(&path, 0, &version, &mut chunk, None, &reading),
            Ok(4)
        );
        assert_eq!(&chunk, b"0123");
        let _ = std::fs::remove_dir_all(dir);
    }
}
