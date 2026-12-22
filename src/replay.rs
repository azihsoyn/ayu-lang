//! Recording a run and replaying it exactly: `ayu run --record` and
//! `ayu replay` (SPEC §12.8).
//!
//! An Ayu program meets the outside world only through its capability
//! imports, and its threads share nothing mutable except through channels,
//! whose state changes only under each channel's lock (§8.3). So a run is
//! determined by:
//!
//! - what each capability import returned, per thread: the results of `Net`
//!   calls (in order, for each thread);
//! - for each channel, the order in which threads took its lock;
//! - the order of output lines, which threads may print concurrently;
//! - each check of a cancellation that found the task cancelled: a
//!   `cancel` from another thread, a school's deadline or the shutdown
//!   reach a thread through shared memory or the clock, under no channel's
//!   lock (see [`Replay::cancelled`]).
//!
//! A recording holds exactly that, plus the module itself. Replaying runs the
//! module on real threads, in parallel, but makes every thread take each
//! channel's lock and print in its recorded turn, and answers capability
//! calls from the recording without touching the network. Every observation
//! a thread makes is then the one it made when recorded, and so is
//! everything it does. Threads are named by their place in the spawn tree
//! (`0`, `0.1`, `0.1.2`, ...), and channels by their creator and number
//! (`0.1#3`), which are the same in both runs; addresses and OS thread ids
//! need not be.
//!
//! Compared with recording a whole process (rr), nothing inside the program
//! is recorded, the threads stay parallel, and a recording made on one
//! machine replays on any other.
//!
//! Each call is recorded with what it was asked (its arguments, see
//! [`Asked`]), so a replay also notices a call that asks something else. A
//! counterfactual replay ([`Replay::counterfactual`], `ayu replay
//! --override`, see [`crate::counterfactual`]) answers some calls
//! differently and stops at the first call the recording has no answer for.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The message that ends a replay whose recording was cut short (a server
/// stopped with ^C): the program wanted more than was recorded.
pub const END: &str = "the replay reached the end of the recording";

/// The first line of a recording. Version 2 added the decisions of
/// cancellation checks (`C`); a version 1 recording still replays, its
/// cancellations decided by timing as they were then.
const MAGIC: &str = "ayu-recording 2";
const MAGIC_V1: &str = "ayu-recording 1";

/// The kinds of cancellation check (see [`Replay::cancelled`]): one whose
/// count is the program's own (its `cancelled()`, and a channel operation's
/// check, each after taking the channel's lock), and the checks inside a
/// wait whose turns no event records (`join`, `try_join`, an unbuffered
/// `send` waiting for its value to be taken), decided once per wait.
pub use crate::codegen::CANCEL_CHECK as CHECK;
pub use crate::codegen::CANCEL_WAIT as WAIT;

/// The error a recorded answer is replaced with when the variable it read
/// is named in `AYU_RECORD_REDACT` (see [`redacted_names`]).
pub const REDACTED: &str = "ayu:redacted";

/// The error a recorded answer is replaced with when the program made what
/// it read a `Secret` or a `PII` (see [`crate::sealed`]); the bytes are its
/// fingerprint, `<sha256 of the answer's bytes>:<their length>`.
pub const SEALED: &str = "ayu:sealed";

/// What a recording keeps of a sealed answer of a call named `call`: its
/// fingerprint, `<sha256>:<length>`, and with a key (see
/// [`crate::record_key`]) the answer encrypted,
/// `<sha256>:<length>:<key id>:<nonce and ciphertext in hex>`.
fn sealed(o: &Outcome, call: &str, key: Option<&crate::record_key::RecordKey>) -> Outcome {
    let mut bytes = format!("{}:{}", sha256(&o.bytes), o.bytes.len());
    if let Some(key) = key {
        bytes = format!("{bytes}:{}:{}", key.id, hex(&key.seal(call, o)));
    }
    Outcome {
        ret: -1,
        bytes: bytes.into_bytes(),
        error: Some(SEALED.to_string()),
    }
}

/// The fingerprint of a sealed answer, `<sha256>:<length>`, without what
/// follows it.
pub fn fingerprint(sealed: &[u8]) -> &[u8] {
    let mut colons = sealed.iter().enumerate().filter(|(_, b)| **b == b':');
    match colons.nth(1) {
        Some((i, _)) => &sealed[..i],
        None => sealed,
    }
}

/// A sealed answer given back by `key`, checked against its fingerprint;
/// or why it cannot be.
fn unseal(
    sealed: &[u8],
    call: &str,
    key: Option<&crate::record_key::RecordKey>,
) -> Result<Outcome, &'static str> {
    let text = std::str::from_utf8(sealed).map_err(|_| "it is not a sealed answer")?;
    let mut parts = text.splitn(4, ':');
    let (Some(_), Some(_), Some(id), Some(data)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("only its fingerprint was recorded");
    };
    let Some(key) = key else {
        return Err(
            "it was recorded encrypted; set AYU_RECORD_KEY_FILE to the key it was recorded with",
        );
    };
    if key.id != id {
        return Err(
            "it was recorded encrypted with another key than the one AYU_RECORD_KEY_FILE names",
        );
    }
    let o = unhex(data)
        .and_then(|d| key.open(call, &d))
        .ok_or("its encrypted answer does not open with the key")?;
    let again = format!("{}:{}", sha256(&o.bytes), o.bytes.len());
    if again.as_bytes() != fingerprint(sealed) {
        return Err("its encrypted answer is not the one its fingerprint names");
    }
    Ok(o)
}

/// The variables whose values a recording leaves out: `AYU_RECORD_REDACT`,
/// names separated by commas.
pub fn redacted_names() -> Vec<String> {
    std::env::var("AYU_RECORD_REDACT")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect()
}

/// How long a replay waits without any progress before it calls the run
/// diverged from the recording.
const STALL: Duration = Duration::from_secs(5);

/// What a recording starts with: the module and the call to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub wasm: Vec<u8>,
    pub entry: String,
    pub args: Vec<i64>,
    /// The run was a debug run (SPEC §12.12), so its log lines may hold a
    /// value's detailed text: a replay runs in the same mode, or a line
    /// would be asked with other text and the replay would diverge. A
    /// recording of a release run has no `mode` line.
    pub debug: bool,
    /// The run's hash seed (SPEC §4, "The hash seed"), which a replay sets
    /// again: a map would place its keys elsewhere with another, and a
    /// replay must be the run it repeats. A recording from before the seed
    /// was recorded has none, and replays with the module's own.
    pub hash_seed: Option<u64>,
}

/// One capability call's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    pub ret: i64,
    /// Bytes the call wrote into the program's memory (`read`).
    pub bytes: Vec<u8>,
    pub error: Option<String>,
}

/// What a capability call was asked, as a recording keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// Its arguments, shown as `"a.txt", 3`; a long text is cut and
    /// fingerprinted, and the password of a database URL left out.
    pub args: String,
    /// What a write wrote, shown the same way. Its answer does not depend on
    /// it, so a counterfactual replay that writes something else keeps the
    /// recorded answer and reports the difference.
    pub payload: Option<String>,
    /// The body a read of a connection is a piece of (a request's body the
    /// server reads in pieces, SPEC §12.8), which `[record] max_blob`
    /// counts it against: the read is kept beside the recording. Not
    /// written in the recording: a replay finds the piece by its line.
    pub body: Option<String>,
}

/// One argument of a call, for [`Asked::new`].
#[derive(Clone, Copy)]
pub enum Arg<'a> {
    Int(i64),
    Text(&'a str),
    /// A database URL: recorded without its password.
    Url(&'a str),
}

/// How much of a text argument a recording keeps before it cuts it.
const SHOWN: usize = 160;

impl Asked {
    pub fn new(args: &[Arg]) -> Asked {
        let args: Vec<String> = args
            .iter()
            .map(|a| match a {
                Arg::Int(n) => n.to_string(),
                Arg::Text(s) => shown(s.as_bytes()),
                Arg::Url(u) => crate::json::quote(&without_password(u)),
            })
            .collect();
        Asked {
            args: args.join(", "),
            payload: None,
            body: None,
        }
    }

    /// The same, for a write of `bytes`.
    pub fn wrote(self, bytes: &[u8]) -> Asked {
        Asked {
            payload: Some(shown(bytes)),
            ..self
        }
    }

    /// The same, for a write of a piece of a file (`write_chunks`), kept by
    /// its hash and length: `sha256 3f2a... (65536 bytes)`.
    pub fn wrote_hash(self, bytes: &[u8]) -> Asked {
        Asked {
            payload: Some(format!("sha256 {} ({} bytes)", sha256(bytes), bytes.len())),
            ..self
        }
    }
}

/// The SHA-256 of `bytes`, in hex.
pub fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether the answers of the calls named `call` are pieces of a file
/// (`fold_chunks`, `read_range`) or of an HTTP body (`send_fold`,
/// `get_range`), which a recording keeps beside it, one file per content
/// hash, rather than in its lines.
fn is_piece(call: &str) -> bool {
    matches!(call, "fs.chunk" | "fs.range" | "http.chunk" | "http.range")
}

/// What `[record] max_blob` counts the pieces of a call (asked `asked`)
/// against: a file, as its first argument names it; a body, as all of
/// them do (the request and its handle, or the range asked).
fn piece_of(call: &str, asked: &Asked) -> String {
    if call.starts_with("http.") {
        asked.args.clone()
    } else {
        asked
            .args
            .split(", ")
            .next()
            .unwrap_or_default()
            .to_string()
    }
}

/// Where the pieces of the recording at `path` are kept: `run.ayurec`'s in
/// `run.blobs/`, one file per SHA-256, named by it.
pub fn blob_dir(path: &Path) -> std::path::PathBuf {
    path.with_extension("blobs")
}

/// How many bytes of each file a recording keeps by default
/// (`[record] max_blob` in `ayu.toml`, SPEC §12.5): 16 MiB.
pub const MAX_BLOB: u64 = 16 << 20;

/// A piece of a file, as a recording's line names it: kept beside the
/// recording, or only by its hash and length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceRef {
    pub sha256: String,
    pub len: usize,
    /// Kept beside the recording; else past `[record] max_blob`.
    pub kept: bool,
}

/// The pieces a recording keeps: where, and how much of each file.
struct Blobs {
    dir: std::path::PathBuf,
    /// The bytes of one file kept at most; `None` for no limit.
    max: Option<u64>,
    /// The bytes kept of each file so far, by the file as the call names it.
    kept: HashMap<String, u64>,
}

impl Blobs {
    fn new(recording: &Path) -> Blobs {
        Blobs {
            dir: blob_dir(recording),
            max: Some(MAX_BLOB),
            kept: HashMap::new(),
        }
    }

    /// Keeps `bytes`, a piece of the file or body `file` names (see
    /// [`piece_of`]), if the pieces of it kept so far leave room: its
    /// reference.
    fn keep(&mut self, file: String, bytes: &[u8]) -> PieceRef {
        let sha = sha256(bytes);
        let so_far = self.kept.get(&file).copied().unwrap_or(0);
        let room = self
            .max
            .is_none_or(|max| so_far + bytes.len() as u64 <= max);
        let kept = room && self.write(&sha, bytes);
        if kept {
            self.kept.insert(file, so_far + bytes.len() as u64);
        }
        PieceRef {
            sha256: sha,
            len: bytes.len(),
            kept,
        }
    }

    /// Writes the blob `sha` (once: data read twice is kept once).
    fn write(&self, sha: &str, bytes: &[u8]) -> bool {
        let path = self.dir.join(sha);
        if path.exists() {
            return true;
        }
        let part = self.dir.join(format!(".{sha}.{}", std::process::id()));
        std::fs::create_dir_all(&self.dir).is_ok()
            && std::fs::write(&part, bytes).is_ok()
            && std::fs::rename(&part, &path).is_ok()
    }
}

/// The piece `p` that `call` read, from the blobs beside the recording, or
/// why the replay cannot go on: it never reads anything else in its place.
fn piece_bytes(dir: &Path, p: &PieceRef, call: &Call) -> Result<Vec<u8>, String> {
    let path = dir.join(&p.sha256);
    let what = format!(
        "{} in task {} ({}#{}) read {} bytes, sha256 {}",
        call.shown(),
        call.thread,
        call.name,
        call.nth,
        p.len,
        p.sha256
    );
    match std::fs::read(&path) {
        Ok(bytes) if sha256(&bytes) == p.sha256 => Ok(bytes),
        Ok(bytes) => Err(format!(
            "the replay stopped: {what}, but {} holds other bytes (sha256 {}): put those bytes there and replay again",
            path.display(),
            sha256(&bytes)
        )),
        Err(_) if p.kept => Err(format!(
            "the replay stopped: {what}, which the recording kept beside it, but {} is missing: put those bytes there and replay again",
            path.display()
        )),
        Err(_) => Err(format!(
            "the replay stopped: {what}, which the recording keeps only by its hash ([record] max_blob in ayu.toml): put those bytes in {} and replay again",
            path.display()
        )),
    }
}

/// The `[record] max_blob` of an `ayu.toml` (SPEC §12.5): how many bytes of
/// each file a recording keeps, `None` for no limit; [`MAX_BLOB`] without
/// one.
pub fn read_max_blob(toml: &str) -> Result<Option<u64>, String> {
    let mut section = String::new();
    let mut max = Some(MAX_BLOB);
    for (n, line) in toml.lines().enumerate() {
        let line = crate::module::strip_comment(line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            continue;
        }
        if section != "record" {
            continue;
        }
        let (key, value) = line.split_once('=').unwrap_or((line, ""));
        if key.trim() != "max_blob" {
            return Err(format!(
                "line {}: [record] has max_blob, not {:?}",
                n + 1,
                key.trim()
            ));
        }
        max = size(value.trim()).ok_or_else(|| {
            format!(
                "line {}: max_blob is a size in bytes (16777216, \"64MiB\", \"512KiB\"), 0 to keep only hashes, or \"none\" for no limit; not {}",
                n + 1,
                value.trim()
            )
        })?;
    }
    Ok(max)
}

/// A size as `max_blob` gives it: a number of bytes, or a string of one
/// with `B`, `KiB`, `MiB` or `GiB` (`"64MiB"`, `"64 MiB"`), or `"none"`.
fn size(value: &str) -> Option<Option<u64>> {
    if let Ok(n) = value.parse::<u64>() {
        return Some(Some(n));
    }
    let text = value.strip_prefix('"')?.strip_suffix('"')?.trim();
    if text == "none" {
        return Some(None);
    }
    let digits = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (n, unit) = text.split_at(digits);
    let n: u64 = n.parse().ok()?;
    let unit = match unit.trim() {
        "" | "B" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        _ => return None,
    };
    n.checked_mul(unit).map(Some)
}

/// The `[record] max_blob` of the project `program` (a file or a
/// directory) belongs to.
pub fn max_blob_of(program: &Path) -> Result<Option<u64>, String> {
    let dir = if program.is_dir() {
        program
    } else {
        program.parent().unwrap_or(Path::new(""))
    };
    let root = crate::package::project_root(dir);
    match std::fs::read_to_string(root.join("ayu.toml")) {
        Ok(toml) => read_max_blob(&toml).map_err(|e| format!("ayu.toml: [record]: {e}")),
        Err(_) => Ok(Some(MAX_BLOB)),
    }
}

/// `bytes` as a quoted string: cut after [`SHOWN`] bytes, with the length
/// and a fingerprint of the whole, so that two long texts that differ after
/// the cut still differ.
pub fn shown(bytes: &[u8]) -> String {
    if bytes.len() <= SHOWN {
        return crate::json::quote(&String::from_utf8_lossy(bytes));
    }
    let mut cut = SHOWN;
    while cut > 0 && (bytes[cut] & 0xc0) == 0x80 {
        cut -= 1;
    }
    // FNV-1a: the same on every machine.
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!(
        "{}… ({} bytes, {hash:016x})",
        crate::json::quote(&String::from_utf8_lossy(&bytes[..cut])),
        bytes.len()
    )
}

/// A database URL with its password replaced by `***`: `postgres://u:***@h/db`,
/// or `password=***` in the key-value form.
pub fn without_password(url: &str) -> String {
    if let Some((scheme, rest)) = url.split_once("://") {
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        if let Some(at) = rest[..end].rfind('@')
            && let Some(colon) = rest[..at].find(':')
        {
            return format!("{scheme}://{}:***{}", &rest[..colon], &rest[at..]);
        }
        return url.to_string();
    }
    url.split(' ')
        .map(|kv| match kv.split_once('=') {
            Some((k, _)) if k.eq_ignore_ascii_case("password") => format!("{k}=***"),
            _ => kv.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A recorded capability call.
#[derive(Debug, Clone)]
pub struct Call {
    /// Its place among the recording's calls, from 0.
    pub seq: usize,
    pub thread: String,
    pub name: String,
    pub outcome: Outcome,
    /// What it was asked; `None` in a recording made before that was kept.
    pub asked: Option<Asked>,
    /// Its place among the recording's calls of its name, from 1, and
    /// among those of its thread.
    pub nth: usize,
    pub nth_in_thread: usize,
    /// The piece of a file it read, kept beside the recording: its outcome's
    /// bytes are read from there when the replay reaches it.
    pub piece: Option<PieceRef>,
}

impl Call {
    /// `fs.read("a.txt")`.
    pub fn shown(&self) -> String {
        shown_call(&self.name, self.asked.as_ref())
    }
}

fn shown_call(name: &str, asked: Option<&Asked>) -> String {
    match asked {
        Some(a) => format!("{name}({})", a.args),
        None => format!("{name}(…)"),
    }
}

/// What a counterfactual replay saw besides the program's own outcome.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// The first call the recording has no answer for: why the run stopped.
    pub unmodeled: Option<String>,
    /// Writes that wrote something other than what was recorded.
    pub writes: Vec<Wrote>,
    /// In a replay matched by content ([`Replay::match_by_content`]): the
    /// recorded reads, clocks and random numbers passed over, as the run
    /// made a call that keeps its order after them without making them;
    /// and the calls answered by a recorded one other than the next.
    pub passed_over: usize,
    pub reordered: usize,
}

/// How a replay matched by content takes a recorded call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// A read that changes nothing outside: answered by a recorded call of
    /// its name and arguments, in any order, but not past a call that
    /// keeps its order (a write may change what it reads).
    Free,
    /// A clock or a random number: the next recorded one of its name, so
    /// the values come in their recorded order, whatever else is made.
    ByKind,
    /// Everything else (writes, connections, transactions, log lines): in
    /// its recorded order, as what it does outside depends on it.
    Kept,
}

/// How a call of `name` is matched (see [`Order`]).
pub fn order_of(name: &str) -> Order {
    match name {
        "fs.read" | "fs.exists" | "fs.stat" | "fs.list" | "fs.local_zone" | "env.lookup"
        | "env.list" | "env.arg" | "env.arg_count" | "db.query" => Order::Free,
        "clock.now" | "clock.monotonic" | "clock.unique" | "random.bits" | "random.secure" => {
            Order::ByKind
        }
        _ => Order::Kept,
    }
}

/// Which recorded call of a thread's `q` answers a call of `call`, asked
/// `asked`, in a replay matched by content: its index, and how many calls
/// before it are passed over (a call that keeps its order passes over the
/// reads, clocks and random numbers recorded before it). Where none fits,
/// the first, which the caller finds is another call.
fn matched(q: &VecDeque<Call>, call: &str, asked: &Asked) -> (usize, usize) {
    let kept = q
        .iter()
        .position(|c| order_of(&c.name) == Order::Kept)
        .unwrap_or(q.len());
    let same_args = |c: &Call| c.asked.as_ref().is_none_or(|a| a.args == asked.args);
    match order_of(call) {
        Order::Free => q
            .iter()
            .take(kept)
            .position(|c| c.name == call && same_args(c))
            .map_or((0, 0), |i| (i, 0)),
        Order::ByKind => q
            .iter()
            .position(|c| c.name == call)
            .map_or((0, 0), |i| (i, 0)),
        Order::Kept if kept < q.len() => (kept, kept),
        Order::Kept => (0, 0),
    }
}

/// A write that wrote something else: the recorded answer was kept.
#[derive(Debug, Clone)]
pub struct Wrote {
    /// `write#2`.
    pub call: String,
    pub thread: String,
    pub recorded: String,
    pub now: String,
}

/// The message a counterfactual replay stops every thread with once one
/// has left the recording.
pub const LEFT: &str = "stopped: the run left the recording";

/// A recorder, or a recording being replayed.
pub struct Replay {
    mode: Mode,
    /// Channel addresses -> channel names, in this run.
    chans: Mutex<HashMap<u32, String>>,
    /// Events written or consumed, to report and to notice a stalled replay.
    events: AtomicU64,
    /// Where each thread is: its events so far, and the checks of a
    /// cancellation it made since the last one (see [`Replay::cancelled`]).
    positions: Mutex<HashMap<String, Position>>,
    /// Thread -> how many sealed calls it is inside (see [`Replay::seal`]).
    sealing: Mutex<HashMap<String, u32>>,
    /// The key that encrypts sealed answers, or gives them back in a
    /// replay (`AYU_RECORD_KEY_FILE`, see [`crate::record_key`]).
    key: Option<crate::record_key::RecordKey>,
}

/// A thread's place in a recording, which names a check of a cancellation:
/// the thread's events (calls, lock turns, lines) before it, and the
/// checks of its kind since the last of those events.
#[derive(Default)]
struct Position {
    events: usize,
    /// `events` when `checks` and `waits` were last reset.
    at: usize,
    checks: usize,
    waits: usize,
}

/// A recorded decision that a check found its task cancelled: the thread,
/// its events before the check, the check's place among those of its kind
/// since then, and the kind.
type Decision = (String, usize, usize, i32);

fn kind_name(kind: i32) -> &'static str {
    if kind == WAIT { "wait" } else { "check" }
}

impl std::fmt::Debug for Replay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mode = if self.is_replay() { "replay" } else { "record" };
        f.debug_struct("Replay")
            .field("mode", &mode)
            .finish_non_exhaustive()
    }
}

enum Mode {
    Record(Mutex<Out>),
    Replay(Playback),
}

/// A recording being written. Events go to a buffer, written out by
/// [`Replay::flush`]: every [`FLUSH`] while recording (see
/// [`Replay::keep_flushed`]), on ^C, and at the end.
struct Out {
    file: std::io::BufWriter<std::fs::File>,
    /// Channel addresses -> names, in this run.
    chans: HashMap<u32, String>,
    /// The variables whose values are left out (`AYU_RECORD_REDACT`).
    redact: Vec<String>,
    /// The pieces of files read, kept beside the recording.
    blobs: Blobs,
}

impl Out {
    fn create(path: &Path, header: &Header) -> std::io::Result<Out> {
        let mut file = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(path)?);
        let args: Vec<String> = header.args.iter().map(i64::to_string).collect();
        write!(
            file,
            "{MAGIC}\nentry {} {}\nmodule {}\n",
            header.entry,
            args.join(" "),
            hex(&header.wasm)
        )?;
        if header.debug {
            writeln!(file, "mode debug")?;
        }
        if let Some(seed) = header.hash_seed {
            writeln!(file, "hash-seed {seed}")?;
        }
        file.flush()?;
        Ok(Out {
            file,
            chans: HashMap::new(),
            redact: redacted_names(),
            blobs: Blobs::new(path),
        })
    }

    /// `C thread events nth kind`: a check that found its task cancelled.
    fn decided(&mut self, (thread, events, nth, kind): &Decision) {
        let _ = writeln!(self.file, "C {thread} {events} {nth} {}", kind_name(*kind));
    }

    /// Whether the answer of `call`, asked `asked`, holds the value of a
    /// variable named in `AYU_RECORD_REDACT`.
    fn redacts(&self, call: &str, asked: &Asked, o: &Outcome) -> bool {
        // `secure_bytes`, always: key material.
        if call == "random.secure" {
            return true;
        }
        if self.redact.is_empty() {
            return false;
        }
        match call {
            "env.lookup" => self
                .redact
                .iter()
                .any(|n| asked.args == crate::json::quote(n)),
            // The list alternates names and values.
            "env.list" => o
                .bytes
                .split(|b| *b == 0)
                .step_by(2)
                .any(|name| self.redact.iter().any(|n| n.as_bytes() == name)),
            _ => false,
        }
    }

    fn lock(&mut self, chan: &str, thread: &str) {
        let _ = writeln!(self.file, "L {chan} {thread}");
    }

    /// `O thread text`, or `O2 thread text` for a line on standard error.
    fn print(&mut self, thread: &str, text: &str, stderr: bool) {
        let file = &mut self.file;
        let _ = write!(file, "{} {thread} ", if stderr { "O2" } else { "O" });
        let _ = write_hex(file, text.as_bytes());
        let _ = file.write_all(b"\n");
    }

    /// `N thread call ret bytes error args [payload]`; the last two were
    /// added later, so a recording without them still loads, and an older
    /// `ayu` reads a newer recording.
    fn call(&mut self, thread: &str, call: &str, o: &Outcome, asked: &Asked) {
        let redacted = Outcome {
            ret: -1,
            bytes: Vec::new(),
            error: Some(REDACTED.to_string()),
        };
        let o = if self.redacts(call, asked, o) {
            &redacted
        } else {
            o
        };
        // A piece of a file is kept beside the recording, by its hash:
        // `@<sha256>:<length>`, or `#<sha256>:<length>` when only the hash
        // is kept (past `[record] max_blob`). So is a read of a body that
        // a server reads in pieces.
        let body = asked
            .body
            .clone()
            .or_else(|| is_piece(call).then(|| piece_of(call, asked)));
        let piece = body
            .filter(|_| o.error.is_none() && o.ret >= 0 && !o.bytes.is_empty())
            .map(|body| self.blobs.keep(body, &o.bytes));
        let file = &mut self.file;
        let _ = write!(file, "N {thread} {call} {} ", o.ret);
        let _ = match &piece {
            Some(p) => write!(
                file,
                "{}{}:{}",
                if p.kept { '@' } else { '#' },
                p.sha256,
                p.len
            ),
            None => write_hex(file, &o.bytes),
        };
        let _ = file.write_all(b" ");
        let _ = match &o.error {
            Some(e) => write_hex(file, e.as_bytes()),
            None => file.write_all(b"-"),
        };
        let _ = file.write_all(b" ");
        let _ = write_hex(file, asked.args.as_bytes());
        if let Some(p) = &asked.payload {
            let _ = file.write_all(b" ");
            let _ = write_hex(file, p.as_bytes());
        }
        let _ = file.write_all(b"\n");
    }
}

/// How often a recording's buffer is written out, at most: what a run
/// killed without warning loses.
pub const FLUSH: Duration = Duration::from_millis(100);

struct Playback {
    state: Mutex<Script>,
    turn: Condvar,
    /// The recording ended normally (rather than being cut short).
    complete: bool,
    /// The recording has the decisions of cancellation checks (version 2):
    /// without them, a check is decided by timing, as it was recorded.
    decides: bool,
    /// Set for a counterfactual replay.
    cf: Option<Box<Counterfactual>>,
    /// Where the pieces of files the recording read are kept.
    blobs: std::path::PathBuf,
}

/// A counterfactual replay: the answers changed, what it saw, and the
/// recording it writes of itself, if asked to.
struct Counterfactual {
    /// Recorded call (its `seq`) -> the answer given instead.
    changes: HashMap<usize, Outcome>,
    seen: Mutex<Seen>,
    out: Option<Mutex<Out>>,
    /// Calls are matched by content, not only in order (see [`Order`]).
    by_content: bool,
}

/// What remains to be replayed.
#[derive(Default)]
struct Script {
    /// Channel name -> threads, in the order they took its lock.
    locks: HashMap<String, VecDeque<String>>,
    /// Lines printed: (thread, text, whether on standard error), in order.
    output: VecDeque<(String, String, bool)>,
    /// Thread -> its capability calls, in order.
    calls: HashMap<String, VecDeque<Call>>,
    /// Thread -> the checks that found its task cancelled: the thread's
    /// events before each, its place among the checks of its kind since
    /// then, and the kind.
    decided: HashMap<String, std::collections::HashSet<(usize, usize, i32)>>,
}

/// Whose turn it is at a point of the replay.
enum Turn {
    Mine,
    Other,
    /// Nothing more was recorded here.
    Over,
}

impl Replay {
    /// How many bytes of each file a recording keeps beside it (`[record]
    /// max_blob`): past them, a piece is kept by its hash and length only.
    /// `None` keeps everything.
    pub fn set_max_blob(&mut self, max: Option<u64>) {
        if let Mode::Record(out) = &mut self.mode {
            out.get_mut().unwrap().blobs.max = max;
        }
    }

    /// Starts recording to `path`.
    pub fn record(path: &Path, header: &Header) -> std::io::Result<Replay> {
        Ok(Replay {
            key: crate::record_key::RecordKey::from_env().map_err(std::io::Error::other)?,
            mode: Mode::Record(Mutex::new(Out::create(path, header)?)),
            chans: Mutex::default(),
            events: AtomicU64::new(0),
            positions: Mutex::default(),
            sealing: Mutex::default(),
        })
    }

    /// `thread` starts (`start`) or ends a call whose value the program
    /// makes a `Secret` or a `PII` (see [`crate::sealed`]): while it is
    /// inside one, what its capability calls answer is recorded sealed,
    /// as its fingerprint only. A replay gives it back as recorded.
    pub fn seal(&self, thread: &str, start: bool) {
        let mut sealing = self.sealing.lock().unwrap();
        let depth = sealing.entry(thread.to_string()).or_default();
        if start {
            *depth += 1;
        } else {
            *depth = depth.saturating_sub(1);
        }
    }

    fn sealing(&self, thread: &str) -> bool {
        self.sealing
            .lock()
            .unwrap()
            .get(thread)
            .is_some_and(|d| *d > 0)
    }

    /// Makes this replay counterfactual: the recorded calls in `changes`
    /// (by their `seq`) get the answers given there, and the run stops at
    /// the first call the recording has no answer for, rather than make
    /// it. With `out`, the run is recorded there, as `ayu run --record`
    /// would have recorded it.
    pub fn counterfactual(
        &mut self,
        changes: HashMap<usize, Outcome>,
        out: Option<(&Path, &Header)>,
    ) -> std::io::Result<()> {
        let out = match out {
            Some((path, header)) => Some(Mutex::new(Out::create(path, header)?)),
            None => None,
        };
        if let Mode::Replay(p) = &mut self.mode {
            p.cf = Some(Box::new(Counterfactual {
                changes,
                seen: Mutex::default(),
                out,
                by_content: false,
            }));
        }
        Ok(())
    }

    /// Makes this counterfactual replay match the calls of another build by
    /// content (SPEC §12.8, "Regression replay"): a read is answered by a
    /// recorded one of its name and arguments wherever it is before the
    /// next call that keeps its order, a clock or a random number by the
    /// next one of its kind, and the rest in order (see [`Order`]). A
    /// faithful replay, and one of the recorded build, stay in order.
    pub fn match_by_content(&mut self) {
        if let Mode::Replay(Playback { cf: Some(cf), .. }) = &mut self.mode {
            cf.by_content = true;
        }
    }

    /// What a counterfactual replay saw.
    pub fn seen(&self) -> Seen {
        match &self.mode {
            Mode::Replay(Playback { cf: Some(cf), .. }) => cf.seen.lock().unwrap().clone(),
            _ => Seen::default(),
        }
    }

    /// The recorded calls not replayed yet, in the order they were recorded.
    pub fn calls(&self) -> Vec<Call> {
        let Mode::Replay(p) = &self.mode else {
            return Vec::new();
        };
        let s = p.state.lock().unwrap();
        let mut all: Vec<Call> = s.calls.values().flatten().cloned().collect();
        all.sort_by_key(|c| c.seq);
        all
    }

    /// Opens a recording for replay.
    pub fn load(path: &Path) -> Result<(Replay, Header), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let bad = |n: usize, why: &str| format!("{}:{}: {why}", path.display(), n + 1);
        let mut lines = text.lines().enumerate();
        let decides = match lines.next().map(|(_, l)| l) {
            Some(MAGIC) => true,
            Some(MAGIC_V1) => false,
            _ => return Err(bad(0, "not an Ayu recording (made by `ayu run --record`)")),
        };
        let mut header = Header {
            wasm: Vec::new(),
            entry: String::new(),
            args: Vec::new(),
            debug: false,
            hash_seed: None,
        };
        let mut script = Script::default();
        let mut complete = false;
        let mut seq = 0;
        // Calls so far of each name, and of each thread and name.
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut thread_counts: HashMap<(String, String), usize> = HashMap::new();
        let text_field = |f: Option<&str>, n: usize| -> Result<Option<String>, String> {
            f.map(|f| {
                String::from_utf8(unhex(f).ok_or_else(|| bad(n, "bad arguments"))?)
                    .map_err(|_| bad(n, "bad arguments"))
            })
            .transpose()
        };
        for (n, line) in lines {
            let mut f = line.split(' ');
            let tag = f.next().unwrap_or_default();
            let mut field = || f.next().ok_or_else(|| bad(n, "a field is missing"));
            match tag {
                "entry" => {
                    header.entry = field()?.to_string();
                    for a in f.by_ref().filter(|a| !a.is_empty()) {
                        header
                            .args
                            .push(a.parse().map_err(|_| bad(n, "bad argument"))?);
                    }
                }
                "module" => header.wasm = unhex(field()?).ok_or_else(|| bad(n, "bad module"))?,
                "mode" => header.debug = field()? == "debug",
                "hash-seed" => {
                    let seed = field()?.parse().map_err(|_| bad(n, "bad hash seed"))?;
                    header.hash_seed = Some(seed);
                }
                "L" => {
                    let chan = field()?.to_string();
                    let thread = field()?.to_string();
                    script.locks.entry(chan).or_default().push_back(thread);
                }
                "O" | "O2" => {
                    let stderr = tag == "O2";
                    let thread = field()?.to_string();
                    let text = unhex(field()?).ok_or_else(|| bad(n, "bad output"))?;
                    let text = String::from_utf8(text).map_err(|_| bad(n, "bad output"))?;
                    script.output.push_back((thread, text, stderr));
                }
                "N" => {
                    let thread = field()?.to_string();
                    let call = field()?.to_string();
                    let ret = field()?.parse().map_err(|_| bad(n, "bad result"))?;
                    let (bytes, piece) = match field()? {
                        b if b.starts_with(['@', '#']) => {
                            let (sha, len) =
                                b[1..].split_once(':').ok_or_else(|| bad(n, "bad bytes"))?;
                            let len = len.parse().map_err(|_| bad(n, "bad bytes"))?;
                            if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
                                return Err(bad(n, "bad bytes"));
                            }
                            let piece = PieceRef {
                                sha256: sha.to_string(),
                                len,
                                kept: b.starts_with('@'),
                            };
                            (Vec::new(), Some(piece))
                        }
                        b => (unhex(b).ok_or_else(|| bad(n, "bad bytes"))?, None),
                    };
                    let error = match field()? {
                        "-" => None,
                        e => Some(
                            String::from_utf8(unhex(e).ok_or_else(|| bad(n, "bad error"))?)
                                .map_err(|_| bad(n, "bad error"))?,
                        ),
                    };
                    let outcome = Outcome { ret, bytes, error };
                    let asked = text_field(f.next(), n)?.map(|args| Asked {
                        args,
                        ..Asked::default()
                    });
                    let payload = text_field(f.next(), n)?;
                    let asked = asked.map(|a| Asked { payload, ..a });
                    let nth = counts.entry(call.clone()).or_default();
                    *nth += 1;
                    let nth_in_thread = thread_counts
                        .entry((thread.clone(), call.clone()))
                        .or_default();
                    *nth_in_thread += 1;
                    let c = Call {
                        seq,
                        thread: thread.clone(),
                        name: call,
                        outcome,
                        asked,
                        nth: *nth,
                        nth_in_thread: *nth_in_thread,
                        piece,
                    };
                    seq += 1;
                    script.calls.entry(thread).or_default().push_back(c);
                }
                "C" => {
                    let thread = field()?.to_string();
                    let events = field()?.parse().map_err(|_| bad(n, "bad check"))?;
                    let nth = field()?.parse().map_err(|_| bad(n, "bad check"))?;
                    let kind = match field()? {
                        "check" => CHECK,
                        "wait" => WAIT,
                        _ => return Err(bad(n, "bad check")),
                    };
                    script
                        .decided
                        .entry(thread)
                        .or_default()
                        .insert((events, nth, kind));
                }
                "E" => complete = true,
                "" => {}
                _ => return Err(bad(n, "unknown event")),
            }
        }
        if header.wasm.is_empty() || header.entry.is_empty() {
            return Err(bad(0, "the recording has no module"));
        }
        let replay = Replay {
            mode: Mode::Replay(Playback {
                state: Mutex::new(script),
                turn: Condvar::new(),
                complete,
                decides,
                cf: None,
                blobs: blob_dir(path),
            }),
            chans: Mutex::default(),
            events: AtomicU64::new(0),
            positions: Mutex::default(),
            sealing: Mutex::default(),
            key: crate::record_key::RecordKey::from_env()?,
        };
        Ok((replay, header))
    }

    /// What to warn about before replaying: a recording made before the
    /// decisions of cancellation checks were recorded, of a module with
    /// tasks, whose replay cancels them as timing has it.
    pub fn warning(&self, header: &Header) -> Option<String> {
        let Mode::Replay(p) = &self.mode else {
            return None;
        };
        let tasks = header.wasm.windows(8).any(|w| w == b"ayu_task");
        (!p.decides && tasks).then(|| {
            "warning: this recording was made before cancellations were recorded (ayu-recording 1): in the replay a cancellation, a school's deadline or the shutdown takes effect as timing has it, which may differ from the recorded run".to_string()
        })
    }

    /// One more event of `thread`: a call, a lock turn or a line.
    fn moved(&self, thread: &str) {
        let mut ps = self.positions.lock().unwrap();
        match ps.get_mut(thread) {
            Some(p) => p.events += 1,
            None => {
                ps.insert(
                    thread.to_string(),
                    Position {
                        events: 1,
                        ..Position::default()
                    },
                );
            }
        }
    }

    /// A check by `thread` of whether its task is cancelled (SPEC §8.2):
    /// `live` is what the run's memory and clock say (1 or 0), or -1 for
    /// the question a wait of kind [`WAIT`] asks as it starts.
    ///
    /// A cancellation reaches a thread through shared memory (a `cancel`'s
    /// mark, the shutdown's word) or the clock (a deadline), which no
    /// channel lock orders, so when a check sees it depends on timing.
    /// Recording, a check that finds the task cancelled is written as a
    /// decision, named by the thread's place: its events so far, and the
    /// check's place among those of its kind since the last one. Replaying,
    /// a check is answered from the recording alone: cancelled where a
    /// decision was recorded, and not otherwise, whatever the timing.
    ///
    /// A [`CHECK`]'s place is the program's own: each `cancelled()` and
    /// each channel operation (which takes the channel's lock, an event,
    /// before it checks) counts. A wait that takes no lock between its
    /// checks (`join`, `try_join`, an unbuffered `send` waiting for its
    /// value to be taken) checks as often as its timeouts come, so it is
    /// decided once, as it starts ([`WAIT`] with -1): in the replay its own
    /// checks answer no, and the decision recorded for the wait yes.
    pub fn cancelled(&self, thread: &str, live: i32, kind: i32) -> bool {
        // (Looked up by `&str` first: a loop that only checks `cancelled()`
        // comes here on every turn.)
        let place = {
            let mut ps = self.positions.lock().unwrap();
            if !ps.contains_key(thread) {
                ps.insert(thread.to_string(), Position::default());
            }
            let p = ps.get_mut(thread).expect("inserted");
            if p.at != p.events {
                (p.at, p.checks, p.waits) = (p.events, 0, 0);
            }
            let nth = if kind == WAIT {
                if live < 0 {
                    p.waits += 1;
                }
                p.waits.saturating_sub(1)
            } else {
                p.checks += 1;
                p.checks - 1
            };
            (p.events, nth, kind)
        };
        let decision = || (thread.to_string(), place.0, place.1, place.2);
        let p = match &self.mode {
            Mode::Record(out) => {
                if live == 1 {
                    out.lock().unwrap().decided(&decision());
                    self.events.fetch_add(1, Ordering::Relaxed);
                }
                return live == 1;
            }
            Mode::Replay(p) => p,
        };
        if !p.decides {
            return live == 1;
        }
        // A wait's own checks: it was decided as it started.
        if kind == WAIT && live >= 0 {
            return false;
        }
        let yes = p
            .state
            .lock()
            .unwrap()
            .decided
            .get_mut(thread)
            .is_some_and(|d| d.remove(&place));
        if yes {
            if let Some(out) = self.out() {
                out.lock().unwrap().decided(&decision());
            }
            self.events.fetch_add(1, Ordering::SeqCst);
            p.turn.notify_all();
        }
        yes
    }

    pub fn is_replay(&self) -> bool {
        matches!(self.mode, Mode::Replay(_))
    }

    /// Events written (recording) or replayed so far.
    pub fn events(&self) -> u64 {
        self.events.load(Ordering::SeqCst)
    }

    /// Ends a recording: the program ran to its end. A counterfactual
    /// replay's recording ends so only if the run never left the recording.
    pub fn finish(&self) {
        match &self.mode {
            Mode::Record(out) => {
                let _ = out.lock().unwrap().file.write_all(b"E\n");
            }
            Mode::Replay(Playback { cf: Some(cf), .. }) => {
                if let Some(out) = &cf.out
                    && cf.seen.lock().unwrap().unmodeled.is_none()
                {
                    let _ = out.lock().unwrap().file.write_all(b"E\n");
                }
            }
            Mode::Replay(_) => {}
        }
        self.flush();
    }

    /// Writes out the events recorded so far.
    pub fn flush(&self) {
        if let Some(out) = self.out() {
            let _ = out.lock().unwrap().file.flush();
        }
    }

    /// The recording being written: by `ayu run --record`, or by a
    /// counterfactual replay asked to record itself.
    fn out(&self) -> Option<&Mutex<Out>> {
        match &self.mode {
            Mode::Record(out) => Some(out),
            Mode::Replay(p) => p.cf.as_ref().and_then(|cf| cf.out.as_ref()),
        }
    }

    /// Flushes a recording every [`FLUSH`] until the process exits.
    pub fn keep_flushed(this: &std::sync::Arc<Replay>) {
        if this.is_replay() {
            return;
        }
        let weak = std::sync::Arc::downgrade(this);
        std::thread::spawn(move || {
            while let Some(r) = weak.upgrade() {
                r.flush();
                drop(r);
                std::thread::sleep(FLUSH);
            }
        });
    }

    /// Events left unreplayed: output lines, lock turns and calls.
    pub fn left(&self) -> usize {
        match &self.mode {
            Mode::Record(_) => 0,
            Mode::Replay(p) => {
                let s = p.state.lock().unwrap();
                s.output.len()
                    + s.locks.values().map(VecDeque::len).sum::<usize>()
                    + s.calls.values().map(VecDeque::len).sum::<usize>()
                    + s.decided.values().map(|d| d.len()).sum::<usize>()
            }
        }
    }

    /// Whether the recording ended normally rather than being cut short.
    pub fn complete(&self) -> bool {
        match &self.mode {
            Mode::Record(_) => true,
            Mode::Replay(p) => p.complete,
        }
    }

    /// The channel made at `addr` by `thread`, its `n`-th.
    pub fn chan(&self, addr: u32, thread: &str, n: u32) {
        let name = format!("{thread}#{n}");
        match &self.mode {
            Mode::Record(out) => out.lock().unwrap().chans.insert(addr, name),
            Mode::Replay(_) => self.chans.lock().unwrap().insert(addr, name),
        };
    }

    fn chan_name(&self, addr: u32) -> String {
        self.chans
            .lock()
            .unwrap()
            .get(&addr)
            .cloned()
            .unwrap_or_else(|| format!("@{addr}"))
    }

    /// Before `thread` takes the lock of the channel at `addr`: in a replay,
    /// waits for its recorded turn.
    pub fn lock(&self, addr: u32, thread: &str, stopping: &dyn Fn() -> bool) -> Result<(), String> {
        let Mode::Replay(p) = &self.mode else {
            return Ok(());
        };
        let name = self.chan_name(addr);
        let what = || format!("its turn at the lock of channel {name}");
        self.wait(p, thread, stopping, &what, |s| {
            match s.locks.get(&name).and_then(|q| q.front()) {
                Some(t) if t == thread => Turn::Mine,
                Some(_) => Turn::Other,
                None => Turn::Over,
            }
        })
        .map(drop)
    }

    /// Once `thread` holds the lock of the channel at `addr`.
    pub fn locked(&self, addr: u32, thread: &str) {
        match &self.mode {
            Mode::Record(out) => {
                let out = &mut *out.lock().unwrap();
                let name = out.chans.get(&addr).cloned();
                out.lock(name.as_deref().unwrap_or(&format!("@{addr}")), thread);
                self.events.fetch_add(1, Ordering::Relaxed);
                self.moved(thread);
            }
            Mode::Replay(p) => {
                let name = self.chan_name(addr);
                if let Some(q) = p.state.lock().unwrap().locks.get_mut(&name) {
                    q.pop_front();
                }
                if let Some(out) = self.out() {
                    out.lock().unwrap().lock(&name, thread);
                }
                self.moved(thread);
                self.events.fetch_add(1, Ordering::SeqCst);
                p.turn.notify_all();
            }
        }
    }

    /// `thread` prints `text` with `emit`: recording, notes it in the same
    /// step, so the recorded order is the order of the output; replaying,
    /// waits for its turn and checks that it prints what it printed then.
    ///
    /// A counterfactual replay prints whatever the program prints: in the
    /// thread's recorded turn while the recording has lines of the thread
    /// left, at once after that.
    pub fn print(
        &self,
        thread: &str,
        text: &str,
        stderr: bool,
        stopping: &dyn Fn() -> bool,
        emit: impl FnOnce(),
    ) -> Result<(), String> {
        let p = match &self.mode {
            Mode::Record(out) => {
                // In the same step as the output, so the recorded order is
                // the order of the output: the lock is held while it prints.
                let mut out = out.lock().unwrap();
                out.print(thread, text, stderr);
                emit();
                drop(out);
                self.moved(thread);
                self.events.fetch_add(1, Ordering::Relaxed);
                return Ok(());
            }
            Mode::Replay(p) => p,
        };
        let what = || "its turn to print".to_string();
        let cf = p.cf.is_some();
        let mut s = self.wait(p, thread, stopping, &what, |s| match s.output.front() {
            Some((t, _, _)) if t == thread => Turn::Mine,
            _ if cf && !s.output.iter().any(|(t, _, _)| t == thread) => Turn::Mine,
            Some(_) => Turn::Other,
            None => Turn::Over,
        })?;
        if s.output.front().is_some_and(|(t, _, _)| t == thread) {
            let (_, recorded, was_stderr) = s.output.pop_front().expect("its turn");
            if (recorded != text || was_stderr != stderr) && !cf {
                let on = |e: bool| if e { " on standard error" } else { "" };
                return Err(format!(
                    "the replay diverged from the recording: thread {thread} printed {text:?}{}, but the recording has {recorded:?}{}",
                    on(stderr),
                    on(was_stderr),
                ));
            }
        }
        if let Some(out) = self.out() {
            out.lock().unwrap().print(thread, text, stderr);
        }
        emit();
        drop(s);
        self.moved(thread);
        self.events.fetch_add(1, Ordering::SeqCst);
        p.turn.notify_all();
        Ok(())
    }

    /// A capability call `call` by `thread`, which was asked `asked`:
    /// recording, makes it with `real` and writes the outcome; replaying,
    /// returns the recorded outcome (or, in a counterfactual replay, the
    /// answer that replaced it).
    ///
    /// A replay never makes a call: one that the recording does not have
    /// there (another call, or one asked something else) ends a replay as
    /// diverged, and a counterfactual one as unmodeled. Except: a write
    /// that wrote something else keeps the recorded answer, which does not
    /// depend on what was written, and is reported; and a log line that
    /// changed is made again (with `real`, which only formats it), at the
    /// recorded line's time.
    pub fn call(
        &self,
        thread: &str,
        call: &str,
        asked: &Asked,
        stopping: &dyn Fn() -> bool,
        real: impl FnOnce() -> Outcome,
    ) -> Result<Outcome, String> {
        let p = match &self.mode {
            Mode::Record(out) => {
                let o = real();
                let kept = if self.sealing(thread) {
                    sealed(&o, call, self.key.as_ref())
                } else {
                    o.clone()
                };
                out.lock().unwrap().call(thread, call, &kept, asked);
                self.moved(thread);
                self.events.fetch_add(1, Ordering::Relaxed);
                return Ok(o);
            }
            Mode::Replay(p) => p,
        };
        let what = || format!("the result of {}", shown_call(call, Some(asked)));
        let mut s = self.wait(p, thread, stopping, &what, |s| {
            match s.calls.get(thread).and_then(|q| q.front()) {
                Some(_) => Turn::Mine,
                None => Turn::Over,
            }
        })?;
        let by_content = p.cf.as_ref().is_some_and(|cf| cf.by_content);
        let q = s.calls.get_mut(thread).expect("its turn");
        let recorded = if by_content {
            let (i, passed) = matched(q, call, asked);
            if let Some(cf) = &p.cf {
                let mut seen = cf.seen.lock().unwrap();
                seen.passed_over += passed;
                if i > passed {
                    seen.reordered += 1;
                }
            }
            q.drain(..passed);
            q.remove(i - passed)
        } else {
            q.pop_front()
        }
        .expect("its turn");
        drop(s);
        let now = shown_call(call, Some(asked));
        let other_args = recorded
            .asked
            .as_ref()
            .is_some_and(|r| r.args != asked.args);
        let mut outcome = recorded.outcome.clone();
        let changed =
            p.cf.as_ref()
                .is_some_and(|cf| cf.changes.contains_key(&recorded.seq));
        if let Some(piece) = &recorded.piece
            && recorded.name == call
            && !other_args
            && !changed
        {
            outcome.bytes = piece_bytes(&p.blobs, piece, &recorded)?;
        }
        if recorded.name != call || other_args {
            let Some(cf) = &p.cf else {
                return Err(format!(
                    "the replay diverged from the recording: thread {thread} called {now}, but the recording has {}",
                    recorded.shown()
                ));
            };
            if recorded.name == call && call == "log.write" {
                outcome = at_time_of(real(), &recorded.outcome);
            } else {
                let why = format!(
                    "unmodeled call: the run left the recording at {now} in task {thread}, where the recording has {} ({}#{})",
                    recorded.shown(),
                    recorded.name,
                    recorded.nth
                );
                return Err(self.unmodeled(p, cf, why));
            }
        }
        if let (Some(was), Some(now)) = (
            recorded.asked.as_ref().and_then(|a| a.payload.as_ref()),
            &asked.payload,
        ) && was != now
        {
            let Some(cf) = &p.cf else {
                return Err(format!(
                    "the replay diverged from the recording: thread {thread} wrote {now} with {}, but the recording has {was}",
                    shown_call(call, Some(asked))
                ));
            };
            cf.seen.lock().unwrap().writes.push(Wrote {
                call: format!("{call}#{}", recorded.nth),
                thread: thread.to_string(),
                recorded: was.clone(),
                now: now.clone(),
            });
        }
        if let Some(cf) = &p.cf {
            if let Some(changed) = cf.changes.get(&recorded.seq) {
                outcome = changed.clone();
            }
            if let Some(out) = &cf.out {
                out.lock().unwrap().call(thread, call, &outcome, asked);
            }
        }
        self.moved(thread);
        self.events.fetch_add(1, Ordering::SeqCst);
        p.turn.notify_all();
        if outcome.error.as_deref() == Some(REDACTED) {
            let why = if recorded.name == "random.secure" {
                "secure_bytes"
            } else {
                "AYU_RECORD_REDACT"
            };
            return Err(format!(
                "{now} in task {thread} read a value that was redacted in the recording ({why}): give it with `ayu replay <recording> --override {}#{}=<value>`",
                recorded.name, recorded.nth
            ));
        }
        if outcome.error.as_deref() == Some(SEALED) {
            // Given back with the key, only to the program: what is shown
            // and recorded again stays sealed.
            return unseal(&outcome.bytes, &recorded.name, self.key.as_ref()).map_err(|why| format!(
                "{now} in task {thread} read a value that was sealed in the recording (the program made it a Secret or a PII), and {why}: give it with `ayu replay <recording> --override {}#{}=<value>`",
                recorded.name, recorded.nth
            ));
        }
        Ok(outcome)
    }

    /// Notes why a counterfactual replay left the recording (the first
    /// time), and wakes the threads waiting, which then stop.
    fn unmodeled(&self, p: &Playback, cf: &Counterfactual, why: String) -> String {
        cf.seen.lock().unwrap().unmodeled.get_or_insert(why.clone());
        p.turn.notify_all();
        why
    }

    /// Waits until `turn` says it is `thread`'s turn, and returns the script.
    ///
    /// Where nothing more was recorded, the main thread ends the replay
    /// ([`END`]); other threads wait for the run to stop, as they were
    /// stopped there when the recording ended. A replay that makes no
    /// progress for [`STALL`] has diverged. A counterfactual replay of a
    /// whole recording stops at once where nothing more was recorded, and
    /// stops every thread once one has.
    fn wait<'a>(
        &self,
        p: &'a Playback,
        thread: &str,
        stopping: &dyn Fn() -> bool,
        what: &dyn Fn() -> String,
        turn: impl Fn(&Script) -> Turn,
    ) -> Result<MutexGuard<'a, Script>, String> {
        let mut s = p.state.lock().unwrap();
        let mut seen = self.events();
        let mut since = Instant::now();
        let left = |why: String| match &p.cf {
            Some(cf) => self.unmodeled(p, cf, why),
            None => why,
        };
        loop {
            if let Some(cf) = &p.cf
                && cf.seen.lock().unwrap().unmodeled.is_some()
            {
                return Err(LEFT.to_string());
            }
            match turn(&s) {
                Turn::Mine => return Ok(s),
                Turn::Over if p.cf.is_some() && p.complete => {
                    return Err(left(format!(
                        "unmodeled call: the run left the recording in task {thread}, which waits for {}: the recording has nothing more there",
                        what()
                    )));
                }
                Turn::Over if thread == "0" => {
                    return Err(if p.complete {
                        format!(
                            "the replay diverged from the recording: the main thread waits for {}, which the recording does not have",
                            what()
                        )
                    } else {
                        END.to_string()
                    });
                }
                Turn::Other | Turn::Over => {}
            }
            if stopping() {
                return Err("stopped because the run ended".to_string());
            }
            s = p.turn.wait_timeout(s, Duration::from_millis(50)).unwrap().0;
            let now = self.events();
            if now != seen {
                (seen, since) = (now, Instant::now());
            } else if since.elapsed() > STALL && matches!(turn(&s), Turn::Other) {
                let why = if p.cf.is_some() {
                    format!(
                        "unmodeled call: the run left the recording in task {thread}, which waited {}s for {}: the recording gives it to another task, which does not take it",
                        STALL.as_secs(),
                        what()
                    )
                } else {
                    format!(
                        "the replay diverged from the recording: thread {thread} waited {}s for {}",
                        STALL.as_secs(),
                        what()
                    )
                };
                return Err(left(why));
            }
        }
    }
}

/// A log line `made` again, at the time of the `recorded` one (the time is
/// the first thing in either format: `2026-...Z INFO ...` or
/// `{"time":"2026-...Z",...}`).
fn at_time_of(made: Outcome, recorded: &Outcome) -> Outcome {
    fn time(line: &[u8]) -> Option<std::ops::Range<usize>> {
        let at = if line.starts_with(b"{\"time\":\"") {
            9
        } else {
            0
        };
        let t = line.get(at..at + 24)?;
        (t[4] == b'-' && t[10] == b'T' && t[23] == b'Z').then_some(at..at + 24)
    }
    let (Some(new), Some(old)) = (time(&made.bytes), time(&recorded.bytes)) else {
        return made;
    };
    let mut bytes = made.bytes.clone();
    bytes.splice(new, recorded.bytes[old].iter().copied());
    Outcome { bytes, ..made }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2 + 1);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    if s.is_empty() {
        s.push('-');
    }
    s
}

/// Writes `bytes` like [`hex`], without making a string.
fn write_hex(w: &mut impl std::io::Write, bytes: &[u8]) -> std::io::Result<()> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if bytes.is_empty() {
        return w.write_all(b"-");
    }
    let mut buf = [0u8; 512];
    for chunk in bytes.chunks(buf.len() / 2) {
        for (i, b) in chunk.iter().enumerate() {
            buf[2 * i] = DIGITS[(b >> 4) as usize];
            buf[2 * i + 1] = DIGITS[(b & 15) as usize];
        }
        w.write_all(&buf[..chunk.len() * 2])?;
    }
    Ok(())
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s == "-" {
        return Some(Vec::new());
    }
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_round_trip() {
        let dir = std::env::temp_dir().join(format!("ayu-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.ayurec");
        let header = Header {
            wasm: b"\0asm".to_vec(),
            entry: "main".into(),
            args: vec![3, -4],
            debug: true,
            hash_seed: Some(u64::MAX - 6),
        };
        let r = Replay::record(&path, &header).unwrap();
        let never = || false;
        let asked = Asked::new(&[Arg::Int(3), Arg::Text("a \"b\"")]);
        r.chan(64, "0", 1);
        r.locked(64, "0.1");
        r.print("0", "hi there", false, &never, || ()).unwrap();
        let got = r
            .call("0.1", "read", &asked, &never, || Outcome {
                ret: 3,
                bytes: b"abc".to_vec(),
                error: None,
            })
            .unwrap();
        assert_eq!(got.ret, 3);
        r.call("0", "listen", &asked, &never, || Outcome {
            error: Some("in use".into()),
            ..Outcome::default()
        })
        .unwrap();
        r.finish();
        let (p, h) = Replay::load(&path).unwrap();
        assert_eq!(h, header);
        assert!(p.complete());
        assert_eq!(p.left(), 4);
        let calls = p.calls();
        assert_eq!(calls[0].asked.as_ref(), Some(&asked));
        assert_eq!(calls[0].shown(), r#"read(3, "a \"b\"")"#);
        // A replayed thread gets the recorded outcome, without the real call.
        let o = p
            .call("0.1", "read", &asked, &never, || unreachable!())
            .unwrap();
        assert_eq!(o.bytes, b"abc");
        // A call asked something else is not the recorded one.
        let other = Asked::new(&[Arg::Int(4)]);
        let e = p.call("0", "listen", &other, &never, || unreachable!());
        assert!(
            e.unwrap_err()
                .contains("called listen(4), but the recording has listen(3")
        );
        let (p, _) = Replay::load(&path).unwrap();
        let _ = p.call("0.1", "read", &asked, &never, || unreachable!());
        let o = p
            .call("0", "listen", &asked, &never, || unreachable!())
            .unwrap();
        assert_eq!(o.error.as_deref(), Some("in use"));
        p.chan(128, "0", 1);
        p.lock(128, "0.1", &never).unwrap();
        p.locked(128, "0.1");
        assert!(
            p.print("0", "something else", false, &never, || ())
                .unwrap_err()
                .contains("diverged")
        );
        assert_eq!(p.left(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn checks_of_a_cancellation_replay_as_recorded() {
        let dir = std::env::temp_dir().join(format!("ayu-rec-c-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.ayurec");
        let header = Header {
            wasm: b"\0asm".to_vec(),
            entry: "main".into(),
            args: vec![],
            debug: false,
            hash_seed: None,
        };
        let never = || false;
        let r = Replay::record(&path, &header).unwrap();
        // Three checks found nothing, the fourth the cancellation.
        for live in [0, 0, 0, 1] {
            assert_eq!(r.cancelled("0.1", live, CHECK), live == 1);
        }
        r.chan(64, "0", 1);
        r.locked(64, "0.1");
        // A wait: asked as it starts, then checked as its timeouts come.
        assert!(!r.cancelled("0.1", -1, WAIT));
        assert!(!r.cancelled("0.1", 0, WAIT));
        assert!(!r.cancelled("0.1", 0, WAIT));
        // A second wait, cancelled; the first was not.
        assert!(!r.cancelled("0.1", -1, WAIT));
        assert!(r.cancelled("0.1", 1, WAIT));
        r.finish();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("C 0.1 0 3 check\n"), "{text}");
        assert!(text.contains("C 0.1 1 1 wait\n"), "{text}");
        let (p, _) = Replay::load(&path).unwrap();
        // Whatever the run's memory says now.
        for (live, was) in [(1, false), (1, false), (0, false), (0, true), (0, false)] {
            assert_eq!(p.cancelled("0.1", live, CHECK), was);
        }
        p.chan(64, "0", 1);
        p.lock(64, "0.1", &never).unwrap();
        p.locked(64, "0.1");
        assert!(!p.cancelled("0.1", -1, WAIT));
        assert!(!p.cancelled("0.1", 1, WAIT));
        assert!(p.cancelled("0.1", -1, WAIT));
        assert_eq!(p.left(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn max_blob_reads_sizes() {
        let max = |v: &str| {
            read_max_blob(&format!(
                "[package]\nname = \"p\"\n[record]\nmax_blob = {v}\n"
            ))
        };
        assert_eq!(
            read_max_blob("[package]\nname = \"p\"\n"),
            Ok(Some(MAX_BLOB))
        );
        assert_eq!(max("0"), Ok(Some(0)));
        assert_eq!(max("1048576"), Ok(Some(1 << 20)));
        assert_eq!(max("\"64MiB\""), Ok(Some(64 << 20)));
        assert_eq!(max("\"512 KiB\""), Ok(Some(512 << 10)));
        assert_eq!(max("\"2GiB\"  # a comment"), Ok(Some(2 << 30)));
        assert_eq!(max("\"100B\""), Ok(Some(100)));
        assert_eq!(max("\"none\""), Ok(None));
        for bad in ["\"64MB\"", "none", "-1", "\"\"", "\"lots\""] {
            assert!(
                max(bad).unwrap_err().contains("max_blob is a size"),
                "{bad}"
            );
        }
        assert!(
            read_max_blob("[record]\nmax_size = 1\n")
                .unwrap_err()
                .contains("has max_blob, not \"max_size\"")
        );
    }

    #[test]
    fn what_a_call_was_asked_leaves_out_passwords_and_long_texts() {
        let url = |u| Asked::new(&[Arg::Url(u)]).args;
        assert_eq!(
            url("postgres://ayu:s3cret@db:5432/shop?x=1"),
            r#""postgres://ayu:***@db:5432/shop?x=1""#
        );
        assert_eq!(url("postgres://ayu@db/shop"), r#""postgres://ayu@db/shop""#);
        assert_eq!(
            url("host=db password=s3cret user=ayu"),
            r#""host=db password=*** user=ayu""#
        );
        let long = "é".repeat(200);
        let shown = shown(long.as_bytes());
        assert!(shown.contains("… (400 bytes, "), "{shown}");
        assert_ne!(shown, super::shown(&long.as_bytes()[..398]));
    }
}
