//! Type checking, type inference and monomorphization.
//!
//! The result is a typed IR in which every expression carries a concrete type,
//! every variable is a Wasm local index, every field access is a byte offset,
//! and every generic function has been instantiated for the type arguments it
//! is used with.
//!
//! Inference is local to a function body: each use of a generic function or
//! constructor gets fresh inference variables, which are solved by
//! unification. Signatures of top-level items are always written out.

use crate::ast::*;
use crate::effects::{Effect, Effects};
use crate::error::{CompileError, Span};
use crate::lang_version::Versions;
use crate::types::{Ty, TyKind, Types};
pub use bodies::{bodies, built, counted, instances, linked, ranges, regioned};
use std::collections::{HashMap, HashSet};

mod bodies;
mod methods;
pub use methods::{MethodInfo, Receiver, builtin_functions};
mod personal;
mod provenance;
pub use provenance::is_helper as provenance_helper;

/// Guards against unbounded instantiation (e.g. polymorphic recursion): the
/// most instances of generic and prelude functions a program may have.
const MAX_INSTANCES: usize = 10_000;
/// Guards against types that grow with every instantiation, like `f[T]` calling `f[Box[T]]`.
const MAX_TYPE_DEPTH: usize = 32;

/// The error for a program whose generic instances never end: more than
/// [`MAX_INSTANCES`] of them (`made`), or type arguments (`args`) more than
/// [`MAX_TYPE_DEPTH`] deep. `at` is the function that calls the instance.
pub const TOO_MANY: &str = "too many generic instantiations (is a generic function calling itself with ever larger types?)";

/// The functions whose last check passed and can be this one's
/// (`crate::checked`), for [`check_but`].
#[derive(Default)]
pub struct Passed {
    /// Each one's place, and its name.
    pub fns: HashMap<(u32, usize, usize), String>,
    /// How many generic instances the program had when all of it was last
    /// checked, or at most: those of the bodies left out count towards the
    /// limit as if they were made again.
    pub made: usize,
    /// How many this check made.
    pub now: std::cell::Cell<usize>,
}

fn grows_too_much(types: &Types, made: usize, args: &[Ty], at: Span) -> Result<(), CompileError> {
    if made > MAX_INSTANCES || args.iter().any(|t| types.depth(*t) > MAX_TYPE_DEPTH) {
        return Err(CompileError::new(at, TOO_MANY));
    }
    Ok(())
}

/// A function together with the type arguments it is instantiated with.
/// A hole found while checking a body: (name, span, type, bindings in
/// scope: name, type, mutable).
type PendingHole = (String, Span, Ty, Vec<(String, Ty, bool)>);

type Instance = (usize, Vec<Ty>);

// ------------------------------------------------------------ definitions

#[derive(Debug, Clone)]
pub struct AdtDef {
    pub name: String,
    pub params: Vec<String>,
    pub kind: AdtKind,
}

/// Field types may mention `Param(i)`, the ADT's own type parameters.
#[derive(Debug, Clone)]
pub enum AdtKind {
    Struct {
        fields: Vec<(String, Ty)>,
    },
    Enum {
        variants: Vec<VariantDef>,
    },
    /// The builtin `Task[T]`: a running `spawn`, whose result `join` waits for.
    Task,
    /// The builtin `Chan[T]`, made by `chan(capacity)`.
    Chan,
    /// A host resource: `Listener` or `Conn`. Values are handles (i32),
    /// closed explicitly, not reference counted.
    Handle,
    /// The builtin `Array[T]`: `[0] len | [4] capacity | [8..] slots`, and
    /// `Bytes`, whose slots are one byte each.
    Array,
}

/// The index of `Task` in the ADT table. It is always the first ADT.
pub const TASK: usize = 0;
/// The index of `Chan` in the ADT table.
pub const CHAN: usize = 1;
/// The index of the built-in `enum Option[T] { None, Some(T) }`.
pub const OPTION: usize = 2;
/// The index of the built-in `Listener` (a listening TCP socket).
pub const LISTENER: usize = 3;
/// The index of the built-in `Conn` (a TCP connection).
pub const CONN: usize = 4;
/// The index of the built-in `enum Result[T, E] { Ok(T), Err(E) }`.
pub const RESULT: usize = 5;
/// The index of the built-in `Array[T]`.
pub const ARRAY: usize = 6;
/// The index of the built-in `Bytes`: an array of bytes, one byte each.
pub const BYTES: usize = 7;
/// The largest channel capacity.
pub const MAX_CHAN_CAPACITY: i64 = 1 << 24;

#[derive(Debug, Clone)]
pub struct VariantDef {
    pub name: String,
    pub fields: Vec<Ty>,
    /// The fields' names, for those the declaration names (`Work(how: String)`).
    pub names: Vec<Option<String>>,
}

/// Heap layout. Every field occupies an 8-byte slot. Enum objects start
/// with an 8-byte header holding the variant tag.
pub const ENUM_HEADER: u32 = 8;
pub const SLOT: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Builtin {
    Print,
    /// `print` of a `String`.
    PrintStr,
    /// `eprint(text)`: a line on standard error.
    Eprint,
    /// `listen(port)`: a TCP listener on localhost.
    Listen,
    /// `listener.accept()`
    Accept,
    /// `listener.port()`: the port it listens on (useful after `listen(0)`).
    Port,
    /// `listener.is_open()`: false once it is closed, by `close` or a shutdown.
    IsOpen,
    /// `listener.close()`
    CloseListener,
    /// `conn.read()`: up to `READ_CAP` bytes; `""` at the end of input.
    Read,
    /// `conn.write(text)`
    Write,
    /// `conn.read_bytes()`: up to `READ_CAP` bytes as they came; empty at the end.
    ReadBytes,
    /// `conn.write_bytes(bytes)`
    WriteBytes,
    /// `listen_on(host, port)`: a TCP listener on the given address.
    ListenOn,
    /// `conn.close()`
    Close,
    /// `conn.set_deadline(ms)`: reads and writes after `ms` milliseconds from
    /// now fail; 0 clears it.
    SetDeadline,
    /// `conn_mark(conn)`: counts the bytes read on the connection from now
    /// (as `std/http` counts a body's).
    ConnMark,
    /// `conn_peer(conn)`: the address of the other end, left for
    /// `http_take` as `<ip> <port>`; `-1` for a closed connection. The
    /// prelude's: `peer_address(conn)`.
    ConnPeer,
    /// `tls_accept(listener, chain, key)`: the next connection, inside TLS
    /// with the certificate chain and private key given as PEM text. The
    /// handshake is done on the connection's first read or write, in the
    /// task that uses it. The prelude's: `listener.accept_tls(chain, key)`.
    TlsAccept,
    /// `conn_unmark(conn)`: the bytes read since the mark, or -1 without
    /// one; the count ends.
    ConnUnmark,
    /// Whether this thread's last `Net` call failed (for building `Err`).
    NetFailed,
    /// That call's error message, of any length.
    NetError,
    // The `Dom` builtins, which `std/browser` draws a page with (SPEC §10.4).
    // The host builds a description of the page from these calls and, at
    // `dom_commit()`, updates the document to match it.
    /// `dom_open(tag)`: starts an element, a child of the one open.
    DomOpen,
    /// `dom_attr(name, value)`: an attribute of the element open.
    DomAttr,
    /// `dom_on(event, id)`: the element open reports `event` as handler `id`.
    DomOn,
    /// `dom_text(text)`: a text node.
    DomText,
    /// `dom_close()`: ends the element open.
    DomClose,
    /// `dom_commit()`: the page is complete; show it.
    DomCommit,
    /// `dom_value()`: the value of the input of the event being handled
    /// (of any length), or `""`.
    DomValue,
    /// `dom_take(n)`: the `n` bytes the host holds for the event being
    /// handled (a call's answer that is not text), as a `Bytes`.
    DomTake,
    /// `dom_emit(kind, text)`: hands the page's host what the app asks of it
    /// (`"out"`, as JSON), or why what it sent was refused (`"refused"`).
    DomEmit,
    /// `dom_give(text, bytes)`: hands the page's host bytes as they are,
    /// with what to do with them (`"download\n<type>\n<name>"`: a file to
    /// save).
    DomGive,
    /// `dom_park(x)`: hands the page's host a value to hold (its reference
    /// with it) until `dom_unpark()` takes it back: what an event has asked
    /// of the server, while the event runs (std/browser's `fetch`). The
    /// value's type is the caller's to keep: std/html and std/browser only.
    DomPark,
    /// `dom_unpark()`: the value `dom_park` handed over, and its reference.
    DomUnpark,
    // `Clock`, `Random`, `Env` and `Fs` (SPEC §6.1). A builtin that makes a
    // string of any length leaves it with the host and returns its length;
    // `<cap>_take(n)` then makes the string. The prelude wraps them (as
    // `read_file`, `args`, ...), which is what programs call.
    /// `now_ns()`: wall-clock time, in nanoseconds since 1970.
    ClockNow,
    /// `monotonic_ns()`: a clock that never goes back, in nanoseconds.
    ClockMonotonic,
    /// `sleep(d)`
    ClockSleep,
    /// The deadline of `school(deadline: d)`: `d` (nanoseconds) from now, on the
    /// clock `ClockPassed` reads (virtual under the deterministic scheduler).
    ClockDeadline,
    /// Whether a deadline has passed. Called by `ayu.cancelled`, not by
    /// programs.
    ClockPassed,
    /// `process_run(request)`: runs another program as `request` asks
    /// (`std/process` encodes it), and leaves what came of it for
    /// `process_take`; `-1 - n` for an error of `n` bytes. Only
    /// `std/process` calls it.
    ProcessRun,
    /// `signal_listen(mask)`: takes the signals of `mask` (bit `i` for the
    /// `i`th of `std/signal.Signal`) and gives their `Signals`' number.
    /// Only `std/signal` calls these four.
    SignalListen,
    /// `signal_next(id)`: waits for the next signal `id` took: its index,
    /// `-1` when the task is cancelled, `-2` when `id` is closed.
    SignalNext,
    /// `signal_close(id)`: gives `id`'s signals back to the default.
    SignalClose,
    /// `signal_cancel_on_stop(0)`: the first stop signal cancels every task.
    SignalCancelOnStop,
    /// `process_take(n)`: the `Bytes` `process_run` left.
    ProcessTake,
    /// `stdin_read(whole)`: a line of standard input (`whole` 0) or the
    /// rest of it (1), left for `stdin_take`; `-1` at its end. The
    /// prelude's: `read_line()`, `read_input()`.
    StdinRead,
    /// `stdin_take(n)`: the text `stdin_read` left.
    StdinTake,
    /// `stdio_is_terminal(fd)`: whether standard input (0), output (1) or error
    /// (2) is a terminal. The prelude's: `stdout_is_terminal()`, ...
    IsTerminal,
    /// `term_raw(on)`: standard input in raw mode (1: no echo, no line
    /// buffering) or as it was (0); 0, or `-1` without a terminal. The host
    /// puts it back as it was when the program ends, however it ends.
    /// std/term's.
    TermRaw,
    /// `term_read(timeout_ms)`: waits up to `timeout_ms` for standard
    /// input, and reads what there is of it (up to 4 KB), left for
    /// `term_take`: how many bytes, 0 if none came in time, `-1` at its end
    /// or without a terminal, `-2` when its task is cancelled (a wait that
    /// cancelling ends, SPEC §8.2). std/term's.
    TermRead,
    /// `term_take(n)`: the `Bytes` `term_read` left. std/term's.
    TermTake,
    /// `term_size()`: the terminal's columns * 65536 + rows, or `-1`
    /// without one. std/term's.
    TermSize,
    /// `term_write(text)`: writes `text` to standard output as it is, with
    /// no line break, and flushes; 0, or `-1` on an error or without a
    /// terminal. std/term's.
    TermWrite,
    /// `unique_now_ns()`: the time, after every reading it gave before in
    /// the process (SPEC §6.1). The prelude's: `Time.now_unique()`.
    ClockUnique,
    /// `random_bits()`: 64 random bits.
    RandomBits,
    /// `secure_bits()`: 64 random bits for key material, left out of a
    /// recording (SPEC §6.1). The prelude's: `secure_bytes(n)`.
    RandomSecure,
    /// `arg_count()`: how many arguments the program was given.
    EnvArgCount,
    /// `env_arg(i)`: argument `i`; its length.
    EnvArg,
    /// `env_lookup(name)`: an environment variable's length, or -1 if unset.
    EnvLookup,
    /// `env_list()`: every variable as `name\0value\0...`, sorted by name (prelude only).
    EnvList,
    /// `env_take(n)`: the string the last `Env` call left, of length `n`.
    EnvTake,
    /// `test_set_env(name, value)`: the variable as this run sees it.
    TestSetEnv,
    /// `test_start_at(ns)`: where this run's clock starts.
    TestStartAt,
    /// `test_id()`: the length of a name no other run has.
    TestId,
    /// `test_take(n)`: the string the last `Test` call left.
    TestTake,
    /// `test_case_failed()`: whether the case `run case` ran failed.
    TestCaseFailed,
    /// `test_once_begin(key)`: whether this run does what `key` names; the
    /// others wait until it has, and then skip it.
    TestOnceBegin,
    /// `test_once_end(key)`: what `key` names is done.
    TestOnceEnd,
    /// `fs_read(path)`: the file's length, or `-1 - length` of an error message.
    FsRead,
    /// `fs_write(path, text)`: 0, or `-1 - length` of an error message.
    FsWrite,
    /// `file_exists(path)`
    FsExists,
    /// `fs_list(path)`: the names in the directory, sorted, one a line; their
    /// length, or `-1 - length` of an error message.
    FsList,
    /// `fs_local_zone()`: where `/etc/localtime` links to
    /// (`/usr/share/zoneinfo/Asia/Tokyo`), left for `fs_take`: its length,
    /// or -1 if it is not a link. It reads that link alone, never a file's
    /// contents, so `[fs]` need not list `/etc` (`Zone.local()`).
    FsLocalZone,
    /// `fs_take(n)`: the string the last `Fs` call left, of length `n`.
    FsTake,
    // A file in pieces (SPEC §6.1), beneath the prelude's `fold_chunks`,
    // `write_chunks`, `file_size` and `read_range`; prelude only, so a
    // program never holds a file open.
    /// `fs_stat(path)`: leaves `<size> <version>`; its length, or `-1 -
    /// length` of an error message.
    FsStat,
    /// `fs_chunk(path, from, len, version)`: leaves the bytes from `from`, at
    /// most `len` and at most the host's chunk; their length, or `-1 -
    /// length` of an error message.
    FsChunk,
    /// `fs_chunk_into(path, from, version, into)`: reads the bytes from
    /// `from` into `into`, at most its length and at most the host's chunk,
    /// with no copy of them between; their number, or `-1 - length` of an
    /// error message left. `into` is new and held by the caller alone.
    FsChunkInto,
    /// `fs_range(path, from, len, version)`: leaves exactly `len` bytes from
    /// `from`, as `fs_chunk` does.
    FsRange,
    /// `fs_take_bytes(n)`: the bytes the last `Fs` call left, `n` of them.
    FsTakeBytes,
    /// `fs_create(path)`: a handle to a new file beside `path`, which
    /// `fs_commit` puts in its place; or `-1 - length` of an error message.
    /// A failed `fs_append` or `fs_commit` removes the new file, and so does
    /// the end of the task that made it.
    FsCreate,
    /// `fs_append(handle, bytes)`: 0, or `-1 - length` of an error message.
    FsAppend,
    /// `fs_commit(handle)`: renames the new file onto its path; 0, or `-1 -
    /// length` of an error message.
    FsCommit,
    // `Db`: a driver in the host, which `std/db` is built on. Each returns a
    // handle or a count, or `-1 - length` of an error (JSON) left for
    // `db_take`; a query leaves its rows as JSON.
    /// `db_open(url, options)`: a pool's handle.
    DbOpen,
    /// `db_query(handle, sql, params)`: the rows' length.
    DbQuery,
    /// `db_exec(handle, sql, params)`: how many rows it changed.
    DbExec,
    /// `db_begin(pool)`: a transaction's handle.
    DbBegin,
    /// `db_commit(tx)`: 0.
    DbCommit,
    /// `db_rollback(tx)`: 0.
    DbRollback,
    /// `db_close(pool)`: 0.
    DbClose,
    /// `db_take(n)`: the string the last `Db` call left, of length `n`.
    DbTake,
    /// `log_write(level, template, message, attributes)`: one structured
    /// log line, which the host writes out with the time and the trace's
    /// ids (prelude only: programs call `log_info(t"...")` and the others).
    LogWrite,
    // The program's control of its trace (SPEC §12.7, "Turning tracing on
    // and off"), under `Log`; prelude only, beneath `set_tracing`,
    // `set_trace_sampling` and `tracing`.
    /// `trace_enable(on)`: turns tracing on or off for every thread of the run.
    TraceEnable,
    /// `trace_sample(ratio)`: the share of traces kept, 0 to 1.
    TraceSample,
    /// `trace_flags()`: 1 if tracing is on, plus 2 if the run exports spans.
    TraceFlags,
    /// `trace_ratio()`: the share of traces kept.
    TraceRatio,
    // The HTTP client (SPEC §13.6, "The client"), under `Net`: `std/http`
    // encodes a request as `Bytes`, the host sends it and leaves the
    // response, or the error, for `http_take`.
    /// `http_send(request)`: the response's length, or `-1 - length` of an
    /// error (`kind`, a line break, and what happened).
    HttpSend,
    /// `http_take(n)`: the bytes the last `http_send` left, `n` of them.
    HttpTake,
    /// `http_range(request, from, len)`: as `http_send`, asking for the
    /// `len` bytes from `from` of the body (`Range`), whether the server
    /// answers 206 or 200 (beneath `Client.get_range`).
    HttpRange,
    // A body in pieces (SPEC §13.6, "Bodies in pieces"), beneath the
    // prelude's `http_fold_body` and `http_send_unfold`; prelude only. The
    // host holds the connection between calls, by a handle of the task that
    // opened it, and closes it at the body's end, on an error, on
    // `http_close`, and when the task ends.
    /// `http_open(request, limit)`: sends the request and reads the
    /// response's head; leaves `<handle>:<head>`, and gives its length, or
    /// `-1 - length` of an error.
    HttpOpen,
    /// `http_chunk(handle)`: leaves the next piece of the body; its length,
    /// 0 at the end, or `-1 - length` of an error.
    HttpChunk,
    /// `http_close(handle)`: closes the connection before the body's end; 0.
    HttpClose,
    /// `http_begin(request)`: sends the request's head, its body to follow
    /// in chunks; a handle, or `-1 - length` of an error.
    HttpBegin,
    /// `http_write(handle, bytes)`: sends one chunk of the body; 0, or `-1 -
    /// length` of an error.
    HttpWrite,
    /// `http_finish(handle)`: ends the body and reads the response, as
    /// `http_send` leaves it; its length, or `-1 - length` of an error.
    HttpFinish,
    /// `rsa_verify_sha256(public_key, message, signature)`: whether the
    /// signature is an RSASSA-PKCS1-v1_5 SHA-256 one of the message under the
    /// PKCS#1 RSAPublicKey (DER, 2048 to 8192 bits). A pure function the host
    /// computes (`ayu:crypto`): no capability.
    RsaVerify,
    /// `ecdsa_p256_verify_sha256(public_key, message, signature)`: whether
    /// the signature (`r || s`, 64 bytes, as JWS writes it) is an ECDSA
    /// P-256 SHA-256 one (ES256) of the message under the public key (an
    /// uncompressed SEC1 point, 65 bytes). False for a key or a signature
    /// that is not well formed. Pure (`ayu:crypto`): no capability.
    EcdsaVerify,
    /// `rsa_sign(private_key, message)`: the signature's length, left for
    /// `crypto_take`, or `-1 - length` of an error (prelude only:
    /// `rsa_sign_sha256` takes the key as a `Secret`).
    RsaSign,
    /// `crypto_take(n)`: the bytes `rsa_sign` left (prelude only).
    CryptoTake,
    /// `crc32_update(c, data, from, to)`: `c`, a CRC-32 as it is before its
    /// last step (inverted), after the bytes of `data` from `from` up to `to`
    /// (each clamped to the bytes there are). The host computes it with the
    /// processor's CRC instructions where it has them. Pure (`ayu:crypto`);
    /// the prelude's and the standard packages' (std/gzip, std/zip).
    Crc32Update,
    /// `json_value_end(text, at, depth)`: where the object or array at `at`
    /// of a JSON text ends, `depth` deep, checked as std/json's `parse`
    /// checks it, with the processor's vectors (`runtime/jsonskip.rs`); -1
    /// if `parse` refuses it, -2 if not decided. Pure (`ayu:crypto`); std/json's.
    JsonValueEnd,
}

/// The room first made for an error message from the host; a longer one
/// is asked for again.
pub const ERROR_CAP: u32 = 512;

/// The most bytes one `conn.read()` returns.
pub const READ_CAP: u32 = 4096;

impl Builtin {
    pub const ALL: [Builtin; 109] = [
        Builtin::Print,
        Builtin::PrintStr,
        Builtin::Eprint,
        Builtin::StdinRead,
        Builtin::StdinTake,
        Builtin::ProcessRun,
        Builtin::ProcessTake,
        Builtin::SignalListen,
        Builtin::SignalNext,
        Builtin::SignalClose,
        Builtin::SignalCancelOnStop,
        Builtin::IsTerminal,
        Builtin::TermRaw,
        Builtin::TermRead,
        Builtin::TermTake,
        Builtin::TermSize,
        Builtin::TermWrite,
        Builtin::Listen,
        Builtin::ListenOn,
        Builtin::ReadBytes,
        Builtin::WriteBytes,
        Builtin::Accept,
        Builtin::TlsAccept,
        Builtin::Port,
        Builtin::IsOpen,
        Builtin::CloseListener,
        Builtin::Read,
        Builtin::Write,
        Builtin::Close,
        Builtin::SetDeadline,
        Builtin::ConnMark,
        Builtin::ConnUnmark,
        Builtin::ConnPeer,
        Builtin::NetFailed,
        Builtin::NetError,
        Builtin::DomOpen,
        Builtin::DomAttr,
        Builtin::DomOn,
        Builtin::DomText,
        Builtin::DomClose,
        Builtin::DomCommit,
        Builtin::DomValue,
        Builtin::DomTake,
        Builtin::DomEmit,
        Builtin::DomGive,
        Builtin::DomPark,
        Builtin::DomUnpark,
        Builtin::ClockNow,
        Builtin::ClockMonotonic,
        Builtin::ClockSleep,
        Builtin::ClockDeadline,
        Builtin::ClockPassed,
        Builtin::ClockUnique,
        Builtin::RandomBits,
        Builtin::RandomSecure,
        Builtin::EnvArgCount,
        Builtin::EnvArg,
        Builtin::EnvLookup,
        Builtin::EnvList,
        Builtin::EnvTake,
        Builtin::TestSetEnv,
        Builtin::TestStartAt,
        Builtin::TestId,
        Builtin::TestTake,
        Builtin::TestCaseFailed,
        Builtin::TestOnceBegin,
        Builtin::TestOnceEnd,
        Builtin::FsRead,
        Builtin::FsWrite,
        Builtin::FsExists,
        Builtin::FsList,
        Builtin::FsLocalZone,
        Builtin::FsTake,
        Builtin::FsStat,
        Builtin::FsChunk,
        Builtin::FsChunkInto,
        Builtin::FsRange,
        Builtin::FsTakeBytes,
        Builtin::FsCreate,
        Builtin::FsAppend,
        Builtin::FsCommit,
        Builtin::DbOpen,
        Builtin::DbQuery,
        Builtin::DbExec,
        Builtin::DbBegin,
        Builtin::DbCommit,
        Builtin::DbRollback,
        Builtin::DbClose,
        Builtin::DbTake,
        Builtin::LogWrite,
        Builtin::TraceEnable,
        Builtin::TraceSample,
        Builtin::TraceFlags,
        Builtin::TraceRatio,
        Builtin::HttpSend,
        Builtin::HttpTake,
        Builtin::HttpRange,
        Builtin::HttpOpen,
        Builtin::HttpChunk,
        Builtin::HttpClose,
        Builtin::HttpBegin,
        Builtin::HttpWrite,
        Builtin::HttpFinish,
        Builtin::RsaVerify,
        Builtin::EcdsaVerify,
        Builtin::RsaSign,
        Builtin::CryptoTake,
        Builtin::Crc32Update,
        Builtin::JsonValueEnd,
    ];

    /// The name of the Wasm import.
    pub fn name(self) -> &'static str {
        match self {
            Builtin::Print => "print",
            Builtin::PrintStr => "print_str",
            Builtin::Eprint => "eprint",
            Builtin::StdinRead => "stdin_read",
            Builtin::ProcessRun => "run",
            Builtin::SignalListen => "listen",
            Builtin::SignalNext => "next",
            Builtin::SignalClose => "close",
            Builtin::SignalCancelOnStop => "cancel_on_stop",
            Builtin::ProcessTake => "take",
            Builtin::StdinTake => "take",
            Builtin::IsTerminal => "is_terminal",
            Builtin::TermRaw => "term_raw",
            Builtin::TermRead => "term_read",
            Builtin::TermTake => "term_take",
            Builtin::TermSize => "term_size",
            Builtin::TermWrite => "term_write",
            Builtin::Listen => "listen",
            Builtin::Accept => "accept",
            Builtin::TlsAccept => "tls_accept",
            Builtin::Port => "port",
            Builtin::IsOpen => "is_open",
            Builtin::CloseListener => "close_listener",
            Builtin::Read => "read",
            Builtin::Write => "write",
            Builtin::ReadBytes => "read_bytes",
            Builtin::WriteBytes => "write_bytes",
            Builtin::ListenOn => "listen_on",
            Builtin::Close => "close",
            Builtin::SetDeadline => "set_deadline",
            Builtin::ConnMark => "conn_mark",
            Builtin::ConnUnmark => "conn_unmark",
            Builtin::ConnPeer => "conn_peer",
            Builtin::NetFailed => "failed",
            Builtin::NetError => "error",
            Builtin::DomOpen => "open",
            Builtin::DomAttr => "attr",
            Builtin::DomOn => "on",
            Builtin::DomText => "text",
            Builtin::DomClose => "close",
            Builtin::DomCommit => "commit",
            Builtin::DomValue => "value",
            Builtin::DomTake => "take",
            Builtin::DomEmit => "emit",
            Builtin::DomGive => "give",
            Builtin::DomPark => "park",
            Builtin::DomUnpark => "unpark",
            Builtin::ClockNow => "now",
            Builtin::ClockMonotonic => "monotonic",
            Builtin::ClockSleep => "sleep",
            Builtin::ClockDeadline => "deadline",
            Builtin::ClockPassed => "passed",
            Builtin::ClockUnique => "unique",
            Builtin::RandomBits => "bits",
            Builtin::RandomSecure => "secure_bits",
            Builtin::EnvArgCount => "arg_count",
            Builtin::EnvArg => "arg",
            Builtin::EnvLookup => "lookup",
            Builtin::EnvList => "list",
            Builtin::EnvTake | Builtin::FsTake | Builtin::DbTake | Builtin::TestTake => "take",
            Builtin::TestSetEnv => "set_env",
            Builtin::TestStartAt => "start_at",
            Builtin::TestId => "id",
            Builtin::TestCaseFailed => "case_failed",
            Builtin::TestOnceBegin => "once_begin",
            Builtin::TestOnceEnd => "once_end",
            Builtin::DbOpen => "open",
            Builtin::DbQuery => "query",
            Builtin::DbExec => "exec",
            Builtin::DbBegin => "begin",
            Builtin::DbCommit => "commit",
            Builtin::DbRollback => "rollback",
            Builtin::DbClose => "close",
            Builtin::FsRead => "read",
            Builtin::FsWrite => "write",
            Builtin::FsExists => "exists",
            Builtin::FsList => "list",
            Builtin::FsLocalZone => "local_zone",
            Builtin::FsStat => "stat",
            Builtin::FsChunk => "chunk",
            Builtin::FsChunkInto => "chunk_into",
            Builtin::FsRange => "range",
            Builtin::FsTakeBytes => "take_bytes",
            Builtin::FsCreate => "create",
            Builtin::FsAppend => "append",
            Builtin::FsCommit => "commit",
            Builtin::LogWrite => "write",
            Builtin::TraceEnable => "trace_enable",
            Builtin::TraceSample => "trace_sample",
            Builtin::TraceFlags => "trace_flags",
            Builtin::TraceRatio => "trace_ratio",
            Builtin::HttpSend => "http_send",
            Builtin::HttpTake => "take",
            Builtin::HttpRange => "http_range",
            Builtin::HttpOpen => "http_open",
            Builtin::HttpChunk => "http_chunk",
            Builtin::HttpClose => "http_close",
            Builtin::HttpBegin => "http_begin",
            Builtin::HttpWrite => "http_write",
            Builtin::HttpFinish => "http_finish",
            Builtin::RsaVerify => "rsa_verify_sha256",
            Builtin::EcdsaVerify => "ecdsa_p256_verify_sha256",
            Builtin::RsaSign => "rsa_sign",
            Builtin::CryptoTake => "crypto_take",
            Builtin::Crc32Update => "crc32_update",
            Builtin::JsonValueEnd => "json_value_end",
        }
    }

    /// Whether the builtin is one of those beneath reading and writing a
    /// file in pieces, which only the prelude calls.
    pub fn in_pieces(self) -> bool {
        matches!(
            self,
            Builtin::FsStat
                | Builtin::FsChunk
                | Builtin::FsChunkInto
                | Builtin::FsRange
                | Builtin::FsTakeBytes
                | Builtin::FsCreate
                | Builtin::FsAppend
                | Builtin::FsCommit
        )
    }

    /// Whether the builtin is one of those beneath an HTTP body in pieces,
    /// which only the prelude calls: the host holds the connection between
    /// them.
    pub fn in_http_pieces(self) -> bool {
        matches!(
            self,
            Builtin::HttpOpen
                | Builtin::HttpChunk
                | Builtin::HttpClose
                | Builtin::HttpBegin
                | Builtin::HttpWrite
                | Builtin::HttpFinish
        )
    }

    /// Whether the builtin makes a string the host left: `env_take(n)`.
    pub fn takes(self) -> bool {
        matches!(
            self,
            Builtin::EnvTake
                | Builtin::FsTake
                | Builtin::DbTake
                | Builtin::StdinTake
                | Builtin::TestTake
        )
    }

    /// Whether the task that calls the builtin may wait in it for long (for a
    /// connection, or a clock), so that its cache gives back first what it
    /// kept for being busy. `read` and `read_bytes` do too.
    pub fn parks(self) -> bool {
        matches!(
            self,
            Builtin::Accept | Builtin::TlsAccept | Builtin::ClockSleep | Builtin::TermRead
        )
    }

    /// Whether the builtin makes a `Bytes` the host left: `http_take(n)`.
    pub fn takes_bytes(self) -> bool {
        matches!(
            self,
            Builtin::HttpTake
                | Builtin::FsTakeBytes
                | Builtin::ProcessTake
                | Builtin::TermTake
                | Builtin::CryptoTake
                | Builtin::DomTake
        )
    }

    /// Whether the host only reads the builtin's arguments: the caller keeps
    /// its references and drops them after the call.
    pub fn borrows(self) -> bool {
        // (The page's host keeps what it is given, and gives it back.)
        if self == Builtin::DomPark {
            return false;
        }
        matches!(
            self.effect(),
            Some(
                Effect::Dom
                    | Effect::Env
                    | Effect::Fs
                    | Effect::Db
                    | Effect::Log
                    | Effect::Process
                    | Effect::Signal
                    | Effect::Test
            )
        ) || matches!(
            self,
            Builtin::RsaVerify
                | Builtin::EcdsaVerify
                | Builtin::RsaSign
                | Builtin::Crc32Update
                | Builtin::JsonValueEnd
                | Builtin::TermWrite
                | Builtin::WriteBytes
                | Builtin::ListenOn
                | Builtin::HttpSend
                | Builtin::HttpRange
                | Builtin::HttpOpen
                | Builtin::HttpBegin
                | Builtin::HttpWrite
        )
    }

    /// Whether the call may fail: the type checker wraps its result in a
    /// `Result[T, String]`.
    pub fn fallible(self) -> bool {
        matches!(
            self,
            Builtin::Listen
                | Builtin::ListenOn
                | Builtin::Accept
                | Builtin::TlsAccept
                | Builtin::Read
                | Builtin::Write
                | Builtin::ReadBytes
                | Builtin::WriteBytes
        )
    }

    /// The type a method builtin is called on, if it is one.
    pub fn receiver(self) -> Option<Ty> {
        match self {
            Builtin::Accept | Builtin::Port | Builtin::IsOpen | Builtin::CloseListener => {
                Some(Types::LISTENER)
            }
            Builtin::Read
            | Builtin::Write
            | Builtin::ReadBytes
            | Builtin::WriteBytes
            | Builtin::SetDeadline
            | Builtin::Close => Some(Types::CONN),
            Builtin::Print
            | Builtin::PrintStr
            | Builtin::Eprint
            | Builtin::Listen
            | Builtin::ListenOn => None,
            // Not callable from source: a receiver no value has.
            Builtin::NetFailed
            | Builtin::NetError
            | Builtin::ClockDeadline
            | Builtin::ClockPassed => Some(Types::NEVER),
            _ => None,
        }
    }

    /// The Wasm import's signature, when it differs from the source one:
    /// `read(conn, buffer, capacity) -> length` fills a string the guest
    /// allocated. (i32 values are written as `Bool`.)
    pub fn import_sig(self) -> (Vec<Ty>, Ty) {
        match self {
            Builtin::Read | Builtin::ReadBytes => {
                (vec![Types::CONN, Types::BOOL, Types::BOOL], Types::BOOL)
            }
            Builtin::NetError | Builtin::DomValue => (vec![Types::BOOL, Types::BOOL], Types::BOOL),
            // `take(buffer, length)`
            Builtin::EnvTake
            | Builtin::FsTake
            | Builtin::DbTake
            | Builtin::StdinTake
            | Builtin::ProcessTake
            | Builtin::TermTake
            | Builtin::HttpTake
            | Builtin::FsTakeBytes
            | Builtin::CryptoTake
            | Builtin::DomTake
            | Builtin::TestTake => (vec![Types::BOOL, Types::BOOL], Types::UNIT),
            _ => (self.params(), self.ret()),
        }
    }

    /// The name programs call it by.
    pub fn source_name(self) -> &'static str {
        match self {
            Builtin::Print | Builtin::PrintStr => "print",
            Builtin::CloseListener => "close",
            Builtin::DomOpen => "dom_open",
            Builtin::DomAttr => "dom_attr",
            Builtin::DomOn => "dom_on",
            Builtin::DomText => "dom_text",
            Builtin::DomClose => "dom_close",
            Builtin::DomCommit => "dom_commit",
            Builtin::DomValue => "dom_value",
            Builtin::DomTake => "dom_take",
            Builtin::DomEmit => "dom_emit",
            Builtin::DomGive => "dom_give",
            Builtin::DomPark => "dom_park",
            Builtin::DomUnpark => "dom_unpark",
            Builtin::ClockNow => "now_ns",
            Builtin::ClockMonotonic => "monotonic_ns",
            Builtin::ClockSleep => "sleep",
            // Not names a program can call or take.
            Builtin::ClockDeadline => "school(deadline:)",
            Builtin::ClockPassed => "school(deadline:) passed",
            Builtin::ClockUnique => "unique_now_ns",
            Builtin::RandomBits => "random_bits",
            Builtin::RandomSecure => "secure_bits",
            Builtin::EnvArg => "env_arg",
            Builtin::EnvLookup => "env_lookup",
            Builtin::EnvList => "env_list",
            Builtin::EnvTake => "env_take",
            Builtin::TestSetEnv => "test_set_env",
            Builtin::TestStartAt => "test_start_at",
            Builtin::TestId => "test_id_len",
            Builtin::TestTake => "test_take",
            Builtin::TestCaseFailed => "test_case_failed",
            Builtin::TestOnceBegin => "test_once_begin",
            Builtin::TestOnceEnd => "test_once_end",
            Builtin::FsRead => "fs_read",
            Builtin::FsWrite => "fs_write",
            Builtin::FsExists => "file_exists",
            Builtin::FsList => "fs_list",
            Builtin::FsLocalZone => "fs_local_zone",
            Builtin::FsTake => "fs_take",
            Builtin::FsStat => "fs_stat",
            Builtin::FsChunk => "fs_chunk",
            Builtin::FsChunkInto => "fs_chunk_into",
            Builtin::FsRange => "fs_range",
            Builtin::FsTakeBytes => "fs_take_bytes",
            Builtin::FsCreate => "fs_create",
            Builtin::FsAppend => "fs_append",
            Builtin::FsCommit => "fs_commit",
            Builtin::DbOpen => "db_open",
            Builtin::DbQuery => "db_query",
            Builtin::DbExec => "db_exec",
            Builtin::DbBegin => "db_begin",
            Builtin::DbCommit => "db_commit",
            Builtin::DbRollback => "db_rollback",
            Builtin::DbClose => "db_close",
            Builtin::DbTake => "db_take",
            Builtin::LogWrite => "log_write",
            Builtin::HttpTake => "http_take",
            Builtin::StdinTake => "stdin_take",
            Builtin::ProcessRun => "process_run",
            Builtin::SignalListen => "signal_listen",
            Builtin::SignalNext => "signal_next",
            Builtin::SignalClose => "signal_close",
            Builtin::SignalCancelOnStop => "signal_cancel_on_stop",
            Builtin::ProcessTake => "process_take",
            Builtin::IsTerminal => "stdio_is_terminal",
            Builtin::TermRaw => "term_raw",
            Builtin::TermRead => "term_read",
            Builtin::TermTake => "term_take",
            Builtin::TermSize => "term_size",
            Builtin::TermWrite => "term_write",
            b => b.name(),
        }
    }

    pub fn params(self) -> Vec<Ty> {
        match self {
            Builtin::Print => vec![Types::INT],
            Builtin::PrintStr | Builtin::Eprint => vec![Types::STRING],
            Builtin::StdinRead | Builtin::StdinTake | Builtin::IsTerminal => vec![Types::INT],
            Builtin::TermRaw | Builtin::TermRead | Builtin::TermTake => vec![Types::INT],
            Builtin::TermSize => Vec::new(),
            Builtin::TermWrite => vec![Types::STRING],
            Builtin::ProcessRun => vec![Types::BYTES],
            Builtin::ProcessTake => vec![Types::INT],
            Builtin::SignalListen
            | Builtin::SignalNext
            | Builtin::SignalClose
            | Builtin::SignalCancelOnStop => vec![Types::INT],
            Builtin::Listen => vec![Types::INT],
            Builtin::ListenOn => vec![Types::STRING, Types::INT],
            Builtin::ReadBytes => vec![Types::CONN],
            Builtin::WriteBytes => vec![Types::CONN, Types::BYTES],
            Builtin::Accept | Builtin::Port | Builtin::IsOpen | Builtin::CloseListener => {
                vec![Types::LISTENER]
            }
            Builtin::TlsAccept => vec![Types::LISTENER, Types::STRING, Types::STRING],
            Builtin::Read
            | Builtin::Close
            | Builtin::ConnMark
            | Builtin::ConnUnmark
            | Builtin::ConnPeer => {
                vec![Types::CONN]
            }
            Builtin::Write => vec![Types::CONN, Types::STRING],
            Builtin::SetDeadline => vec![Types::CONN, Types::INT],
            Builtin::NetFailed | Builtin::NetError => Vec::new(),
            Builtin::DomOpen | Builtin::DomText => vec![Types::STRING],
            Builtin::DomAttr | Builtin::DomEmit => vec![Types::STRING, Types::STRING],
            Builtin::DomGive => vec![Types::STRING, Types::BYTES],
            Builtin::DomOn => vec![Types::STRING, Types::INT],
            Builtin::DomClose | Builtin::DomCommit | Builtin::DomValue | Builtin::DomUnpark => {
                Vec::new()
            }
            // A pointer, as an i32: its type is the caller's.
            Builtin::DomPark => vec![Types::BOOL],
            Builtin::ClockNow
            | Builtin::ClockMonotonic
            | Builtin::ClockUnique
            | Builtin::RandomBits
            | Builtin::RandomSecure
            | Builtin::EnvArgCount
            | Builtin::EnvList => Vec::new(),
            Builtin::ClockSleep
            | Builtin::ClockDeadline
            | Builtin::ClockPassed
            | Builtin::EnvArg
            | Builtin::EnvTake
            | Builtin::FsTake
            | Builtin::TestStartAt
            | Builtin::TestTake => {
                vec![Types::INT]
            }
            Builtin::TestId | Builtin::TestCaseFailed => Vec::new(),
            Builtin::TestSetEnv => vec![Types::STRING, Types::STRING],
            Builtin::TestOnceBegin | Builtin::TestOnceEnd => vec![Types::STRING],
            Builtin::EnvLookup | Builtin::FsRead | Builtin::FsExists | Builtin::FsList => {
                vec![Types::STRING]
            }
            Builtin::FsLocalZone => Vec::new(),
            Builtin::FsWrite | Builtin::DbOpen => vec![Types::STRING, Types::STRING],
            Builtin::DbQuery | Builtin::DbExec => vec![Types::INT, Types::STRING, Types::STRING],
            Builtin::DbBegin
            | Builtin::DbCommit
            | Builtin::DbRollback
            | Builtin::DbClose
            | Builtin::DbTake => vec![Types::INT],
            Builtin::LogWrite => vec![Types::INT, Types::STRING, Types::STRING, Types::STRING],
            Builtin::TraceEnable => vec![Types::BOOL],
            Builtin::TraceSample => vec![Types::FLOAT],
            Builtin::TraceFlags | Builtin::TraceRatio => Vec::new(),
            Builtin::HttpSend | Builtin::HttpBegin => vec![Types::BYTES],
            Builtin::RsaVerify | Builtin::EcdsaVerify => {
                vec![Types::BYTES, Types::BYTES, Types::BYTES]
            }
            Builtin::RsaSign => vec![Types::BYTES, Types::BYTES],
            Builtin::Crc32Update => vec![Types::INT, Types::BYTES, Types::INT, Types::INT],
            Builtin::JsonValueEnd => vec![Types::BYTES, Types::INT, Types::INT],
            Builtin::CryptoTake | Builtin::DomTake => vec![Types::INT],
            Builtin::HttpTake | Builtin::HttpChunk | Builtin::HttpClose | Builtin::HttpFinish => {
                vec![Types::INT]
            }
            Builtin::HttpRange => vec![Types::BYTES, Types::INT, Types::INT],
            Builtin::HttpOpen => vec![Types::BYTES, Types::INT],
            Builtin::HttpWrite => vec![Types::INT, Types::BYTES],
            Builtin::FsStat | Builtin::FsCreate => vec![Types::STRING],
            Builtin::FsChunk | Builtin::FsRange => {
                vec![Types::STRING, Types::INT, Types::INT, Types::STRING]
            }
            Builtin::FsChunkInto => vec![Types::STRING, Types::INT, Types::STRING, Types::BYTES],
            Builtin::FsTakeBytes | Builtin::FsCommit => vec![Types::INT],
            Builtin::FsAppend => vec![Types::INT, Types::BYTES],
        }
    }

    pub fn ret(self) -> Ty {
        match self {
            Builtin::Print
            | Builtin::PrintStr
            | Builtin::Eprint
            | Builtin::CloseListener
            | Builtin::Write
            | Builtin::WriteBytes
            | Builtin::SetDeadline
            | Builtin::ConnMark
            | Builtin::Close => Types::UNIT,
            Builtin::Listen | Builtin::ListenOn => Types::LISTENER,
            Builtin::ReadBytes => Types::BYTES,
            Builtin::Accept | Builtin::TlsAccept => Types::CONN,
            Builtin::Port | Builtin::ConnUnmark | Builtin::ConnPeer => Types::INT,
            Builtin::Read | Builtin::NetError | Builtin::DomValue => Types::STRING,
            Builtin::NetFailed | Builtin::IsOpen => Types::BOOL,
            Builtin::DomOpen
            | Builtin::DomAttr
            | Builtin::DomOn
            | Builtin::DomText
            | Builtin::DomClose
            | Builtin::DomCommit
            | Builtin::DomEmit
            | Builtin::DomGive
            | Builtin::DomPark
            | Builtin::ClockSleep => Types::UNIT,
            // A pointer, as an i32: its type is the caller's.
            Builtin::DomUnpark => Types::BOOL,
            Builtin::ClockPassed => Types::BOOL,
            Builtin::ClockNow
            | Builtin::ClockMonotonic
            | Builtin::ClockDeadline
            | Builtin::ClockUnique
            | Builtin::RandomBits
            | Builtin::RandomSecure
            | Builtin::EnvArgCount
            | Builtin::EnvArg
            | Builtin::EnvLookup
            | Builtin::EnvList
            | Builtin::FsRead
            | Builtin::FsWrite
            | Builtin::FsList
            | Builtin::FsLocalZone
            | Builtin::TestSetEnv
            | Builtin::TestStartAt
            | Builtin::TestId
            | Builtin::TestOnceEnd => Types::INT,
            Builtin::FsExists | Builtin::TestCaseFailed | Builtin::TestOnceBegin => Types::BOOL,
            Builtin::EnvTake
            | Builtin::FsTake
            | Builtin::DbTake
            | Builtin::StdinTake
            | Builtin::TestTake => Types::STRING,
            Builtin::StdinRead
            | Builtin::ProcessRun
            | Builtin::SignalListen
            | Builtin::SignalNext
            | Builtin::SignalClose
            | Builtin::SignalCancelOnStop => Types::INT,
            Builtin::ProcessTake | Builtin::TermTake => Types::BYTES,
            Builtin::TermRaw | Builtin::TermRead | Builtin::TermSize | Builtin::TermWrite => {
                Types::INT
            }
            Builtin::IsTerminal => Types::BOOL,
            Builtin::DbOpen
            | Builtin::DbQuery
            | Builtin::DbExec
            | Builtin::DbBegin
            | Builtin::DbCommit
            | Builtin::DbRollback
            | Builtin::DbClose => Types::INT,
            Builtin::LogWrite | Builtin::TraceEnable | Builtin::TraceSample => Types::UNIT,
            Builtin::TraceFlags => Types::INT,
            Builtin::TraceRatio => Types::FLOAT,
            Builtin::HttpSend
            | Builtin::HttpRange
            | Builtin::HttpOpen
            | Builtin::HttpChunk
            | Builtin::HttpClose
            | Builtin::HttpBegin
            | Builtin::HttpWrite
            | Builtin::HttpFinish
            | Builtin::RsaSign
            | Builtin::Crc32Update
            | Builtin::JsonValueEnd => Types::INT,
            Builtin::RsaVerify | Builtin::EcdsaVerify => Types::BOOL,
            Builtin::HttpTake | Builtin::FsTakeBytes | Builtin::CryptoTake | Builtin::DomTake => {
                Types::BYTES
            }
            Builtin::FsStat
            | Builtin::FsChunk
            | Builtin::FsChunkInto
            | Builtin::FsRange
            | Builtin::FsCreate
            | Builtin::FsAppend
            | Builtin::FsCommit => Types::INT,
        }
    }

    /// The capability a call to this builtin needs. It also decides the Wasm import module.
    /// The capability the builtin needs, or `None` for a pure function the
    /// host computes (`ayu:crypto`): its result depends on its arguments
    /// alone, so it needs no capability and a recording leaves it out.
    pub fn effect(self) -> Option<Effect> {
        match self {
            Builtin::RsaVerify
            | Builtin::EcdsaVerify
            | Builtin::RsaSign
            | Builtin::CryptoTake
            | Builtin::Crc32Update
            | Builtin::JsonValueEnd => None,
            _ => Some(self.capability()),
        }
    }

    /// The Wasm import module the host function lives in.
    pub fn import_module(self) -> &'static str {
        self.effect().map_or(CRYPTO_MODULE, Effect::import_module)
    }

    fn capability(self) -> Effect {
        match self {
            Builtin::Print
            | Builtin::PrintStr
            | Builtin::Eprint
            | Builtin::StdinRead
            | Builtin::StdinTake
            | Builtin::IsTerminal
            | Builtin::TermRaw
            | Builtin::TermRead
            | Builtin::TermTake
            | Builtin::TermSize
            | Builtin::TermWrite => Effect::Stdio,
            Builtin::ProcessRun | Builtin::ProcessTake => Effect::Process,
            Builtin::SignalListen
            | Builtin::SignalNext
            | Builtin::SignalClose
            | Builtin::SignalCancelOnStop => Effect::Signal,
            Builtin::DomOpen
            | Builtin::DomAttr
            | Builtin::DomOn
            | Builtin::DomText
            | Builtin::DomClose
            | Builtin::DomCommit
            | Builtin::DomValue
            | Builtin::DomTake
            | Builtin::DomEmit
            | Builtin::DomGive
            | Builtin::DomPark
            | Builtin::DomUnpark => Effect::Dom,
            Builtin::ClockNow
            | Builtin::ClockMonotonic
            | Builtin::ClockSleep
            | Builtin::ClockDeadline
            | Builtin::ClockPassed
            | Builtin::ClockUnique => Effect::Clock,
            Builtin::RandomBits | Builtin::RandomSecure => Effect::Random,
            Builtin::EnvArgCount
            | Builtin::EnvArg
            | Builtin::EnvLookup
            | Builtin::EnvList
            | Builtin::EnvTake => Effect::Env,
            Builtin::TestSetEnv
            | Builtin::TestStartAt
            | Builtin::TestId
            | Builtin::TestTake
            | Builtin::TestCaseFailed
            | Builtin::TestOnceBegin
            | Builtin::TestOnceEnd => Effect::Test,
            Builtin::FsRead
            | Builtin::FsWrite
            | Builtin::FsExists
            | Builtin::FsList
            | Builtin::FsLocalZone
            | Builtin::FsTake
            | Builtin::FsStat
            | Builtin::FsChunk
            | Builtin::FsChunkInto
            | Builtin::FsRange
            | Builtin::FsTakeBytes
            | Builtin::FsCreate
            | Builtin::FsAppend
            | Builtin::FsCommit => Effect::Fs,
            Builtin::DbOpen
            | Builtin::DbQuery
            | Builtin::DbExec
            | Builtin::DbBegin
            | Builtin::DbCommit
            | Builtin::DbRollback
            | Builtin::DbClose
            | Builtin::DbTake => Effect::Db,
            Builtin::LogWrite
            | Builtin::TraceEnable
            | Builtin::TraceSample
            | Builtin::TraceFlags
            | Builtin::TraceRatio => Effect::Log,
            _ => Effect::Net,
        }
    }
}

/// The import module of the pure functions the host computes.
pub const CRYPTO_MODULE: &str = "ayu:crypto";

// ---------------------------------------------------------------- typed IR

/// Operations on numbers that map to one Wasm instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumOp {
    /// `n.to_float()`
    IntToFloat,
    /// `n.to_float32()`: the nearest `Float32`, rounded once.
    IntToFloat32,
    /// `x.to_float32()` on a `Float`: the nearest `Float32`.
    FloatToFloat32,
    /// `x.to_float()` on a `Float32`: the same number.
    Float32ToFloat,
    /// `x.to_int()`: rounds toward zero; NaN gives 0 and out-of-range values the nearest Int.
    FloatToInt,
    Floor,
    Ceil,
    Trunc,
    Sqrt,
    Abs,
    Min,
    Max,
    /// `c.to_int()`: the code point.
    CharToInt,
    /// A code point known to be a Unicode scalar value (prelude only).
    IntToChar,
    /// `a.wrapping_add(b)`, `wrapping_sub` and `wrapping_mul`: the result
    /// modulo 2^64, where the operators fail.
    WrappingAdd,
    WrappingSub,
    WrappingMul,
    /// `a.wrapping_neg()`
    WrappingNeg,
    /// `a.bit_and(b)`, `bit_or`, `bit_xor` and `a.bit_not()`: on the 64 bits
    /// of the two's complement.
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    /// `a.shift_left(n)`, `shift_right` (arithmetic: copies of the sign bit
    /// come in) and `shift_right_unsigned` (logical: zeros come in). `n`
    /// outside 0 to 63 fails at a [`SiteKind::Shift`] site.
    ShiftLeft,
    ShiftRight,
    ShiftRightUnsigned,
    /// `a.rotate_right32(n)` and `rotate_left32(n)`: the low 32 bits of `a`,
    /// as an unsigned 32-bit word, rotated by `n` modulo 32: 0 to 2^32 - 1.
    /// Never fails.
    RotateRight32,
    RotateLeft32,
    /// `a.count_ones()`, `leading_zeros()` and `trailing_zeros()`: 0 to 64.
    CountOnes,
    LeadingZeros,
    TrailingZeros,
    /// `x.raw_bits()`: the 64 bits of an IEEE 754 double, as an `Int`
    /// (prelude only, for the math functions).
    FloatToBits,
    /// `n.raw_float()`: the double whose bits `n` is (prelude only).
    FloatFromBits,
}

impl NumOp {
    /// Whether it shifts: its second argument must be 0 to 63.
    pub fn is_shift(self) -> bool {
        matches!(
            self,
            NumOp::ShiftLeft | NumOp::ShiftRight | NumOp::ShiftRightUnsigned
        )
    }

    /// Whether it works on an `Int`'s bits (`bit_and`, the shifts, `count_ones`, ...).
    pub fn is_bits(self) -> bool {
        matches!(
            self,
            NumOp::BitAnd
                | NumOp::BitOr
                | NumOp::BitXor
                | NumOp::BitNot
                | NumOp::ShiftLeft
                | NumOp::ShiftRight
                | NumOp::ShiftRightUnsigned
                | NumOp::RotateRight32
                | NumOp::RotateLeft32
                | NumOp::CountOnes
                | NumOp::LeadingZeros
                | NumOp::TrailingZeros
        )
    }

    /// The method, for the shifts' failure text.
    pub fn method(self) -> &'static str {
        match self {
            NumOp::ShiftLeft => "shift_left",
            NumOp::ShiftRight => "shift_right",
            NumOp::ShiftRightUnsigned => "shift_right_unsigned",
            _ => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callee {
    /// Index into [`TProgram::funcs`].
    Func(usize),
    Builtin(Builtin),
    /// Placeholder used during checking: index into the checker's pending calls.
    Pending(usize),
}

#[derive(Clone)]
pub struct TProgram {
    pub types: Types,
    pub adts: Vec<AdtDef>,
    /// Function instances. Non-generic functions come first, in source order.
    pub funcs: Vec<TFunc>,
    /// Contract clauses and holes. Site `i` has id `i + 1`; id 0 means "none".
    pub sites: Vec<Site>,
    /// Every typed hole, with what is needed to fill it in.
    pub holes: Vec<HoleInfo>,
    /// Signatures of all user functions, for hole reports.
    pub signatures: Vec<SigInfo>,
    /// The type of an error's provenance, `List[ErrorStep]`, which every
    /// `Err` cell holds in a hidden second field (SPEC §5; see
    /// `typeck/provenance.rs`). `None` when the program replaces the
    /// prelude's types, and its `Err`s have no such field.
    pub provenance: Option<Ty>,
    /// Whether [`crate::perceus::optimize`] puts regions in
    /// (`src/region.rs`): only when compiling, not when its result is
    /// compared with `selfhost/perceus`'s.
    pub regions: bool,
    /// What it does with JavaScript's values, against the libraries' type
    /// definitions ([`crate::dts::check`]).
    pub js_uses: crate::dts::Uses,
    /// The language version of each package (SPEC §13.7), for code
    /// generation gated by version: `versions.of(&func.package)`.
    pub versions: Versions,
    /// Where the program names a struct's field: in a read (`p.x`), a
    /// literal (`P { x: 1 }`) or a pattern (`P { x }`), for `ayu lsp`.
    /// Sorted, without repeats (a generic function's instances name the
    /// same ones).
    pub fields: Vec<FieldUse>,
    /// The public methods of each built-in type that has some.
    pub builtin_methods: Vec<(Receiver, Vec<MethodInfo>)>,
    /// The prelude's `List`, when it has methods (`methods_of`).
    pub list_adt: Option<usize>,
    /// The methods of the program's types and the prelude's, by the index
    /// in `adts` of the type their `self` is: those of their own `impl`s
    /// and of trait impls.
    pub adt_methods: Vec<(usize, MethodInfo)>,
    /// The prelude's `pub` functions that are not a built-in type's methods
    /// (`read_file`, `log_info`), for its reference.
    pub prelude_functions: Vec<SigInfo>,
    /// The sites of `at` and `set` whose index the verifier proved in
    /// bounds: their reads and writes have no check (`verify::erase_sites`).
    pub proved_bounds: std::collections::HashSet<u32>,
    /// The program's own functions used in place of ones a `derives` writes,
    /// with another type than those (`derive::yielded`), for `ayu lint`.
    pub gave_way: Vec<crate::derive::GaveWay>,
    /// How many functions the tests mock: each has a slot (see [`MockOp`]).
    pub mocks: u32,
}

impl TProgram {
    /// The methods a value of type `ty` has, as `x.` would offer them: a
    /// built-in type's (the same the error for a missing method lists), or
    /// those of the `impl`s for a struct or an enum. None for a type
    /// parameter: what its bounds give is not tracked here.
    pub fn methods_of(&self, ty: Ty) -> Vec<&MethodInfo> {
        let builtin = |on: Receiver| {
            self.builtin_methods
                .iter()
                .filter(move |(r, _)| *r == on)
                .flat_map(|(_, ms)| ms)
                .collect()
        };
        let on = match ty {
            Types::INT => Receiver::Int,
            Types::FLOAT => Receiver::Float,
            Types::FLOAT32 => Receiver::Float32,
            Types::CHAR => Receiver::Char,
            Types::BOOL => Receiver::Bool,
            Types::STRING => Receiver::String,
            Types::LISTENER => Receiver::Listener,
            Types::CONN => Receiver::Conn,
            _ => match self.types.kind(ty) {
                TyKind::Adt(a, _) if *a == ARRAY => Receiver::Array,
                TyKind::Adt(a, _) if *a == BYTES => Receiver::Bytes,
                TyKind::Adt(a, _) if *a == TASK => Receiver::Task,
                TyKind::Adt(a, _) if *a == CHAN => Receiver::Chan,
                TyKind::Adt(a, _) if *a == OPTION => Receiver::Option,
                TyKind::Adt(a, _) if *a == RESULT => Receiver::Result,
                TyKind::Adt(a, _) if Some(*a) == self.list_adt => Receiver::List,
                TyKind::Adt(a, _) => {
                    return self
                        .adt_methods
                        .iter()
                        .filter(|(of, _)| of == a)
                        .map(|(_, m)| m)
                        .collect();
                }
                _ => return Vec::new(),
            },
        };
        builtin(on)
    }
}

/// A place that names field `field` of the struct `adts[adt]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldUse {
    /// Where the field's name starts.
    pub at: Span,
    pub adt: usize,
    pub field: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SiteKind {
    Requires,
    Ensures,
    Hole,
    /// `assert(cond)`
    Assert,
    /// `assert_eq(left, right)`; the text names the compared type (`Int` or `Bool`).
    AssertEq,
    /// A function's trace point (SPEC §12.7). Added by codegen, one per function instance.
    Function,
    /// A loop's `invariant` clause.
    Invariant,
    /// A loop's `decreases` clause.
    Decreases,
    /// An `Int` division or remainder, which fails when the divisor is 0.
    Divide,
    /// An `Int` `+`, `-`, `*`, unary `-`, `/` or `%`, which fails when the
    /// result does not fit in 64 bits (`MIN / -1` and `MIN % -1` included).
    /// The text is the operator.
    Overflow,
    /// A shift (`shift_left`, `shift_right`, `shift_right_unsigned`) by an
    /// amount outside 0 to 63, which fails rather than being masked as Wasm
    /// does. The text is the method.
    Shift,
    /// A function's `same as f`: the text is `f`.
    Same,
}

/// A place in the source that can stop the program at run time on purpose:
/// a contract clause, or a hole.
#[derive(Debug, Clone)]
pub struct Site {
    pub kind: SiteKind,
    pub func: String,
    pub text: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HoleInfo {
    pub name: String,
    pub func: String,
    pub span: Span,
    pub expected: String,
    /// Capabilities the filled-in code may use (those of the enclosing function).
    pub effects: Effects,
    /// Variables in scope, innermost first: (name, type).
    /// Variables in scope: name, type, and whether it is a `var`.
    pub bindings: Vec<(String, String, bool)>,
    pub requires: Vec<String>,
    pub ensures: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SigInfo {
    pub name: String,
    pub signature: String,
    pub effects: Effects,
    /// For a method or an associated function: the package that alone may
    /// call it, as [`MethodInfo::hidden`] says.
    pub hidden: Option<String>,
}

/// Compile the prelude's `ensures` as run-time checks instead of trusting
/// them: set `AYU_CHECK_PRELUDE=1` when building the compiler, and run the
/// tests, to test the contracts the verifier relies on.
const CHECK_PRELUDE: bool = option_env!("AYU_CHECK_PRELUDE").is_some();

#[derive(Default)]
struct Sites {
    list: Vec<Site>,
    by_pos: HashMap<(SiteKind, u32, usize, usize), u32>,
    /// The fields the bodies name ([`TProgram::fields`]).
    fields: Vec<FieldUse>,
}

impl Sites {
    /// Returns the id of the site at `span`, registering it on first use.
    fn id(&mut self, kind: SiteKind, func: &str, text: &str, span: Span) -> u32 {
        if let Some(&id) = self.by_pos.get(&(kind, span.file, span.line, span.col)) {
            return id;
        }
        self.list.push(Site {
            kind,
            func: func.to_string(),
            text: text.to_string(),
            span,
        });
        let id = self.list.len() as u32;
        self.by_pos
            .insert((kind, span.file, span.line, span.col), id);
        id
    }
}

#[derive(Debug, Clone)]
pub struct TFunc {
    /// Source name; instances of generic functions carry their type arguments, e.g. `id[Int]`.
    pub name: String,
    pub export: bool,
    pub params: Vec<Ty>,
    /// The parameters' names (empty for closures).
    pub param_names: Vec<String>,
    /// Each local's (parameters first) name, where it is declared, and
    /// whether it is a `var`. Compiler temporaries have no name.
    pub local_names: Vec<(Option<String>, Span, bool)>,
    /// The capabilities the body uses, of those declared (for `ayu lint`).
    /// `None` when the function is generic over capabilities.
    pub used_effects: Option<Effects>,
    /// A method of an `impl`.
    pub method: bool,
    /// The lint rules `@allow(...)` turns off.
    pub allow: Vec<String>,
    /// The program's readiness check, `@health(ready)` (SPEC §12.9): the
    /// module exports it as `ayu_ready` for the host's `/readyz`.
    pub ready: bool,
    /// Defined in the prelude.
    pub prelude: bool,
    /// The level from which logs are written in a call of it, if it says
    /// `Log` (`with Log[Warn]` is 2): a call narrows what its caller
    /// writes, and never widens it (SPEC §6.1). `None` leaves it as it is.
    pub log_level: Option<u8>,
    /// The package it is written in: `""` for the main package, an import
    /// path for another (a closure's is its function's). Which code it is
    /// decides the limits a `Net` or `Fs` call is held to (`owners`).
    pub package: String,
    pub ret: Ty,
    /// Capabilities declared with `with`.
    pub effects: Effects,
    /// Locals beyond the parameters, in index order.
    pub locals: Vec<Ty>,
    pub body: TExpr,
    /// Contract checks: (site id, condition). Checked at run time.
    pub requires: Vec<(u32, TExpr)>,
    pub ensures: Vec<(u32, TExpr)>,
    /// The prelude's `ensures`: trusted, not checked. The verifier assumes
    /// them of calls; they are not compiled, so they cost nothing at run time
    /// and keep no value alive. (The test suite runs them as checks.)
    pub trusted: Vec<TExpr>,
    /// `same as f`, as `result == f(params...)`: a goal of the verifier, and
    /// checked at run time by `ayu test` only, where it joins `ensures`
    /// (`crate::check_program_with`). A build does not compute `f` beside
    /// the function, which is what the function is for.
    pub same: Vec<(u32, TExpr)>,
    /// The local that holds the return value while `ensures` clauses run.
    pub result_local: Option<u32>,
    /// The name of a `test` block, or of a `bench` block.
    pub test: Option<String>,
    /// A test's case, or its `each case` around it (see `crate::lower_cases`).
    pub case_of: Option<Box<crate::ast::CaseOf>>,
    /// A `bench` block: exported for `ayu bench`, which times its `measure`.
    pub bench: bool,
    /// A `const` item: its value is worked out from literals and other
    /// constants, so codegen may lay it out as static data.
    pub constant: bool,
    /// Where the function is declared.
    pub span: Span,
    /// A closure body. Its first parameter is the closure object, and it is
    /// called through the function table.
    pub closure: bool,
    /// Which locals are borrowed: they hold a value without a reference of
    /// their own (see `perceus::borrow`). Indexed like locals; empty when
    /// none are. Set by the Perceus pass.
    pub borrowed: Vec<bool>,
    /// `extern "module" fn name`: the Wasm import (module, name) the host
    /// provides. The function calls it in place of a body, between its
    /// `requires` and `ensures` checks.
    pub import: Option<(String, String)>,
    /// The template literals in the body (and its closures'), as they were
    /// before becoming calls of `from_template`: what `ayu check --db` will
    /// need to prepare each one's text against a database.
    pub templates: Vec<TemplateInfo>,
}

/// A template literal, `t"select ... ${id}"` (SPEC §4), as the type checker
/// decided it. Codegen compiles the call it became; this keeps what the call
/// no longer shows.
#[derive(Debug, Clone)]
pub struct TemplateInfo {
    /// The text around the holes: one more than the holes.
    pub pieces: Vec<String>,
    /// Each hole's type.
    pub holes: Vec<Ty>,
    /// The type the literal makes, which implements `Template[P]`.
    pub ty: Ty,
    /// `P`: what each hole becomes.
    pub part: Ty,
    pub span: Span,
}

/// Whether `f` is a constant (`const name: T = value`), which the parser
/// keeps as a function of no parameters (see [`crate::parser::CONST_ATTR`]).
pub fn is_const(f: &FnDecl) -> bool {
    f.attrs.iter().any(|a| a.name == crate::parser::CONST_ATTR)
}

/// The mutation sites one module of `ayu test --mutate` can hold: one
/// exported `i64` global of reached bits per 64.
pub const MAX_MUTANTS: u32 = 1 << 16;

#[derive(Debug, Clone)]
pub struct TExpr {
    pub kind: TExprKind,
    pub ty: Ty,
    pub span: Span,
}

/// The primitives of `Array[T]`; the prelude builds the rest from them.
/// `Get` and `Set` check the index: one out of range fails their site, a
/// `requires` of `at` or `set`, or with site 0 (the prelude's `raw_get` and
/// `raw_set`, and the loops the type checker writes) traps.
/// `Set`, `Push` and `Pop` change the array in place when it is uniquely
/// owned and copy it otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayOp {
    /// `(capacity) -> Array[T]`, empty; or, for a literal, `(n, x0, ...,
    /// xn-1) -> Array[T]` of those `n` elements.
    New,
    /// `(a) -> Int`; reads a variable without a reference.
    Len,
    /// `(a, i) -> T`; reads a variable without a reference.
    Get(u32),
    /// `(a, i) -> T`, as `Get(0)` (the prelude's `raw_take`, for an element
    /// it reads for the last time): where the array is the function's own
    /// and its only reference, the element is taken out of it, and its
    /// place left empty, rather than given a reference more. So a function
    /// that `array_map` is given gets the elements of an array no one else
    /// holds unshared, and can take them apart or build in their memory.
    Take,
    /// `Take` in the place of the `at` of a nested write, with its site
    /// (`src/nested_writes.rs`).
    TakeAt(u32),
    /// `(a, i, x) -> Array[T]`.
    Set(u32),
    /// `(a, x) -> Array[T]`, one longer. For `Bytes`, `x` must be a byte,
    /// or the site fails.
    Push(u32),
    /// `(a) -> Array[T]` without its last element (unchanged when empty).
    Pop,
    /// `(s: String) -> Bytes`: its UTF-8 bytes.
    FromString,
    /// `(b: Bytes) -> String`, its bytes as they are: the prelude checks
    /// that they are UTF-8 first (`decode_utf8`).
    RawString,
    /// `raw_string_range(from, to)` on `Bytes`: those bytes, copied into a
    /// new string as they are; it traps unless `0 <= from <= to <= len()`.
    RawStringRange,
    /// `raw_json_unescape(from, to)` on `Bytes`: what the bytes of a JSON
    /// string from `from` to `to` (not its quotes) stand for, its escapes
    /// read, in a new string; it traps unless `0 <= from <= to <= len()`.
    /// Where an escape is not one JSON has, or is half a surrogate pair, the
    /// string is `to - from` bytes long, which a string with an escape never
    /// is (codegen's `bytes_json_unescape_function`).
    JsonUnescape,
    /// `(b: Bytes, from, x, y, lo, hi) -> Int`: the index of the first byte
    /// at or after `from` that is `x` or `y`, or below `lo`, or `hi` or
    /// above; the length where there is none (std/json looks for a quote, a
    /// backslash or a control character with it): the module looks at 16
    /// bytes at a time.
    Scan,
    /// `raw_mask(at, lo, hi) -> Int`: of the 64 bytes from `at`, which are
    /// `lo` to `hi`: bit `k` is set where the byte at `at + k` is. A place
    /// past the end is not, so the last bytes need no loop of their own, and
    /// an `at` outside the bytes gives 0. `lo` and `hi` are bytes, 0 to 255
    /// (of others only the low eight bits of `hi - lo` count: its callers
    /// see to it, as `count`'s `where` does). The module compares 16 bytes at a
    /// time (counting lines, words or characters goes 64 bytes a step so).
    Mask,
    /// `raw_skip_space(from)`: the first byte at or after `from` that is not
    /// a space, a tab, a line feed or a carriage return.
    SkipSpace,
    /// `raw_utf8(from, to)`: whether those bytes are UTF-8 by themselves;
    /// false unless `0 <= from <= to <= len()`.
    Utf8,
    /// `raw_json_places()`: the places of a JSON text, simdjson's first
    /// pass (codegen's `bytes_json_places_function` says which), in new
    /// bytes: four each, the lowest first (the offset, bit 31 set on a
    /// closing quote whose string has a backslash), then four bytes more;
    /// empty where a string has a byte below a space.
    JsonPlaces,
    /// `raw_json_tape()`: the tape of a JSON text in a new `Array[Int]`
    /// (codegen's `bytes_json_tape_function` says what it holds); empty
    /// where it is not JSON.
    JsonTape,
    /// `(b: Bytes, i) -> Int`: the 8 bytes from `i`, the first lowest, read
    /// at once. It traps unless `0 <= i` and `i + 8 <= b.len()` (std/json
    /// reads 8 digits at a time with it). Its check is the site's, a goal
    /// of the verifier like `at`'s.
    Word(u32),
    /// `(b: Bytes, other: Bytes, from, to) -> Bytes`: `b` with the bytes of
    /// `other` from `from` up to `to` after its own, copied at once. It
    /// traps unless `0 <= from <= to <= other.len()`: the prelude's
    /// `subbytes` and `concat`, which give it a range they have checked,
    /// are built on it. Its check is the site's.
    Append(u32),
    /// `(b: Bytes, s: String, from, to) -> Bytes`: as `Append`, with the
    /// bytes of a string (std/json writes a field's key with it).
    AppendStr(u32),
    /// `(b: Bytes, word, count) -> Bytes`: `b` with the lowest `count` bytes
    /// of `word` after its own, the lowest first, written at once. It traps
    /// unless `0 <= count <= 8` (std/json writes a number's digits with it).
    /// Its check is the site's.
    AppendWord(u32),
    /// `(a, n, x) -> array`: `a`, which must be held by nothing else and
    /// have room for `n`, with `n` copies of `x` as its elements (none for
    /// an `n` below 0). The prelude's `filled` gives it a new array; it
    /// traps where the array is shared or too small.
    Fill,
}

/// The string helpers behind `String` methods. `find` and `to_int`, which
/// return an `Option`, are built from them by the type checker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrOp {
    /// `(s, p) -> Int`: the byte offset of the first `p` in `s`, or -1.
    Find,
    /// `(s, p, from) -> Int`: the byte offset of the first `p` in `s` at or
    /// after byte `from`, or -1 (prelude only).
    FindFrom,
    /// `(s, from, to) -> String`: bytes `from..to`, clamped to the string.
    Slice,
    StartsWith,
    EndsWith,
    /// `(s) -> String` without ASCII whitespace at either end.
    Trim,
    /// `(s) -> Bool`: whether `s` is a decimal `Int` (optional sign).
    IsInt,
    /// `(s) -> Int`: the value of a string `IsInt` accepts.
    ParseInt,
    /// `(s, i) -> Int`: byte `i`, or 0 past the end (prelude only).
    Byte,
    /// `(c) -> String`: the character's UTF-8 text.
    FromChar,
    /// `(a, b) -> Int`: the difference of the first bytes that differ, or of
    /// the lengths when one is the start of the other (prelude only).
    Compare,
    /// `(s, low) -> String`: a new string in which each of the 26 bytes
    /// from `low` is the letter's other case (prelude only).
    Case,
    /// `(s, byte) -> Array[String]`: the parts of `s` between the bytes
    /// that are `byte`, one more than there are of them (prelude only).
    Split,
    /// `(s, i, n) -> Int`: the `n` bytes of `s` from `i` as one number, the
    /// first the lowest; `n` is written 4 or 8, and nothing checks that the
    /// bytes are in `s` (prelude only, which hashes a string with it).
    Word,
}

/// What a `bench` block's `measure { ... }` is made of, around a loop
/// (see `FnChecker::measure`), and the regions the compiler puts in
/// (`src/region.rs`): operations no program writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BenchOp {
    /// `() -> Int`: starts the measurement, and yields how many times to
    /// run what is measured.
    Start,
    /// `(x) -> ()`: uses a value, so that what computes it stays, and drops it.
    Keep,
    /// `() -> ()`: ends the measurement.
    Stop,
    /// `(site) -> Bool`: whether to open a region at `site`: not while
    /// the last one opened there made little (see `RegionEnd`).
    RegionWorth,
    /// `(site) -> Int`: opens a region (`src/region.rs`): the allocator's
    /// lists are kept aside, so what is made from here on is all above
    /// where the heap ended. Yields where they are kept.
    RegionBegin,
    /// `(r, site) -> ()`: closes the region `r`, giving back all that was
    /// made in it at once.
    RegionEnd,
    /// `(x) -> ()`: takes a value made in a region and lets it go without
    /// freeing it: the region's end gives its memory back.
    Forget,
    /// `(x) -> ()`: lets a value go, after a region it was lent to.
    Release,
}

/// What a test's `mock(target, replacement)` (SPEC §12.2) compiles to. Each
/// function a test names in a `mock` has a slot, a cell of the run's
/// memory (shared by its threads) that holds the replacement, or 0; the
/// function's own body is then only [`mock_guard`]'s: the replacement's
/// call if the slot holds one, else the real function's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockOp {
    /// `(f) -> ()`: puts the closure `f` in the slot. The closure it held
    /// stays alive for the rest of the run, as another thread may still
    /// be calling it.
    Set(u32),
    /// `() -> fn(..)`: the slot's closure, a reference of its own.
    Get(u32),
    /// `() -> Bool`: whether the slot holds a closure.
    IsSet(u32),
}

#[derive(Debug, Clone)]
pub enum TExprKind {
    Int(i64),
    Float(f64),
    /// A Unicode scalar value.
    Char(u32),
    /// A numeric conversion or Float operation that is one Wasm instruction.
    Num(NumOp, Vec<TExpr>),
    Bool(bool),
    Unit,
    Local(u32),
    /// The last read of a variable that owns a reference: takes the reference
    /// and leaves the variable empty (added by [`crate::perceus`]).
    Move(u32),
    SetLocal(u32, Box<TExpr>),
    Call(Callee, Vec<TExpr>),
    /// A test's mocking of a function (see [`MockOp`]).
    Mock(MockOp, Vec<TExpr>),
    /// Part of a `measure { ... }` (see [`BenchOp`]).
    Bench(BenchOp, Vec<TExpr>),
    Unary(UnOp, Box<TExpr>),
    Binary(BinOp, Box<TExpr>, Box<TExpr>),
    /// Allocates an object, writes `tag` (enums only) and the fields, and yields the pointer.
    Alloc {
        tmp: u32,
        tag: Option<i32>,
        fields: Vec<TExpr>,
    },
    /// A list, `Cons(a, Cons(b, ... Nil))`, built without nesting: from
    /// `Nil` (tag `nil`), each element is put in a new `Cons` (tag `cons`) in
    /// front of the list so far, the last first. `items` are in the order
    /// they are evaluated: without `stack`, the elements last first, each
    /// evaluated as its cell is made; with it, the elements first to last,
    /// all evaluated first, onto Wasm's stack, and taken off it into local
    /// `stack` cell by cell. Locals: the new cell (`tmp`) and the list so
    /// far (`list`).
    List {
        items: Vec<TExpr>,
        cons: i32,
        nil: i32,
        tmp: u32,
        list: u32,
        stack: Option<u32>,
    },
    /// Loads the field at byte `offset` of the object `obj` points to.
    Load {
        obj: Box<TExpr>,
        offset: u32,
        /// Set by [`crate::perceus`] when `obj` is a variable that owns its
        /// value, or a field of one (`s.a`), and neither it nor this field
        /// is read again: if every object on the way is uniquely owned, the
        /// field's reference moves out, and its slot is left empty.
        take: bool,
    },
    Block(Vec<TExpr>, Option<Box<TExpr>>),
    /// A string operation, done by a helper function that takes owned
    /// references to its string arguments.
    StrOp(StrOp, Vec<TExpr>),
    If(Box<TExpr>, Box<TExpr>, Option<Box<TExpr>>),
    While(Box<TExpr>, Box<TExpr>),
    /// `for v in ch { body }`. Locals: the channel and a counter; `var` is `v`.
    ForChan {
        chan: Box<TExpr>,
        var: u32,
        tmps: [u32; 2],
        body: Box<TExpr>,
    },
    /// `ch.close()`. `site` fails if the channel is already closed.
    Close {
        chan: Box<TExpr>,
        site: u32,
        tmp: u32,
    },
    Match {
        scrut: Box<TExpr>,
        local: u32,
        arms: Vec<TArm>,
        /// A local for in-place reuse (added by [`crate::perceus`]): in an arm
        /// that builds a value the size of the matched one, a uniquely owned
        /// scrutinee's memory is reused for it.
        reuse: Option<u32>,
    },
    Return(Option<Box<TExpr>>),
    /// Leaves the innermost loop.
    Break,
    /// Goes on with the next round of the innermost loop.
    Continue,
    /// An unfinished part of the program. Traps with the given site id if reached.
    Hole(u32),
    /// What never runs: the arm of a `match` on a variant that the program
    /// never builds (see [`crate::dead_arms`]). Traps if reached.
    Unreachable,
    /// `run case(v)` in a test's `each case` (see `crate::lower_cases`): the
    /// host runs case `case`'s body with `value`, which the test keeps, and
    /// goes on whether the body fails or not.
    CaseRun {
        test: u32,
        case: u32,
        value: Option<Box<TExpr>>,
    },
    /// In a case's body, the value its `run case` gave.
    CaseValue,
    /// `spawn f(args)`: stores the arguments in a new task object (held in
    /// local `tmp` while it is filled in) and starts a thread that calls `f`.
    /// Its value is the task.
    Spawn {
        callee: Callee,
        args: Vec<TExpr>,
        tmp: u32,
    },
    /// A string literal.
    Str(String),
    /// A closure: `func` is the closure's function (an index into
    /// [`TProgram::funcs`] once checking is done), `captures` the values it captures.
    MakeClosure {
        func: usize,
        captures: Vec<TExpr>,
        tmp: u32,
    },
    /// A call through a closure value.
    CallClosure {
        callee: Box<TExpr>,
        args: Vec<TExpr>,
        tmp: u32,
    },
    /// The text of an `Int`, `Bool` or `String`.
    ToStr(Box<TExpr>),
    /// `s.len()`: the length of a string in bytes.
    StrLen(Box<TExpr>),
    /// An `Array` primitive (see [`ArrayOp`]), with the compiler temporaries
    /// it keeps its operands in.
    ArrayOp(ArrayOp, Vec<TExpr>, Vec<u32>),
    /// `chan(capacity)`: a new channel. Fails with `site` unless the capacity
    /// is in range. `capacity` is kept in local `cap` and the channel in `tmp`.
    ChanNew {
        capacity: Box<TExpr>,
        site: u32,
        cap: u32,
        tmp: u32,
    },
    /// `chan.send(value)`: waits for room, then enqueues. On an unbuffered
    /// channel it also waits until a receiver has taken the value. Locals:
    /// the channel, the value, and a counter. Its value is a
    /// `Result[(), String]`: `Err` when the task is cancelled instead of
    /// waiting (SPEC §8.2).
    Send {
        chan: Box<TExpr>,
        value: Box<TExpr>,
        tmps: [u32; 3],
        /// Fails when the channel is closed.
        site: u32,
        cancel: Cancellable,
    },
    /// `select { ... }`: receives from the first channel that has a value.
    /// Locals (i32s typed `Bool`): the chosen arm, and the send count seen
    /// before trying the arms.
    Select {
        arms: Vec<TSelectArm>,
        default: Option<Box<TExpr>>,
        /// `cancelled() => ...`: run when no arm is ready and the task is
        /// cancelled.
        cancelled: Option<Box<TExpr>>,
        tmps: [u32; 2],
    },
    /// `chan.recv()`: waits for a value and dequeues it. Locals: the channel,
    /// the value, and a counter. Its value is a `Result[T, String]`: `Err`
    /// when the task is cancelled instead of waiting.
    Recv {
        chan: Box<TExpr>,
        tmps: [u32; 3],
        /// Fails when the channel is closed and empty.
        site: u32,
        cancel: Cancellable,
    },
    /// `school { body }`: tasks spawned directly in `body` are linked into the
    /// list in local `list`; the school waits for them at its end.
    School {
        body: Box<TExpr>,
        list: u32,
        deadline: Option<SchoolDeadline>,
    },
    /// Waits until a task has ended, without failing: an `Int`, 0 if it
    /// finished, 1 if it failed, 2 if the waiting task was cancelled first.
    /// A failure is then handled, and its school does not throw it again.
    /// Reads the task without a reference. Part of `task.try_join()`.
    TaskSettle(Box<TExpr>),
    /// What a failed task's failure says (see `codegen::failure_text`).
    /// Reads the task without a reference.
    TaskFailure(Box<TExpr>),
    /// `task.join()`: waits until the task has finished and yields its result.
    /// With `cancel`, the result is a `Result[T, String]`, `Err` when the
    /// joining task is cancelled instead of waiting; without, the plain value
    /// (for `try_join`, which has waited already).
    Join {
        task: Box<TExpr>,
        tmp: u32,
        cancel: Option<Cancellable>,
    },
    /// `task.cancel()`: marks the task, and the tasks it spawned, as
    /// cancelled. The task is kept in local `tmp`.
    Cancel {
        task: Box<TExpr>,
        tmp: u32,
    },
    /// `cancelled()`: whether the running task, or one that spawned it, was
    /// cancelled. `true` for the program's own `cancelled()`, where the
    /// deterministic scheduler lets time pass if no other thread can run
    /// (a loop that only checks it waits for a deadline); `false` for the
    /// check after `sleep`.
    Cancelled(bool),
    /// Whether the host runs the module in debug mode (SPEC §12.12): the
    /// exported global `ayu_debug`. Only the compiler writes it, to choose
    /// what the runtime writes for a person (`Detailed`, in a failed
    /// `assert_eq` and a log line); a program cannot read it.
    DebugOutput,
    /// `hash_seed()` (prelude only): the run's hash seed, the exported
    /// global `ayu_hash_seed`, which the host sets to the same value in
    /// every instance of a run (SPEC §4, "The hash seed"). A `Map` reads it
    /// to place its keys, so that a client choosing keys cannot make them
    /// collide; what the program computes never depends on it.
    HashSeed,
    /// `log_level()` (prelude only): the level from which the current call
    /// writes logs, 0 (debug) to 3 (error), or 4 outside every call of a
    /// function that says `Log` (SPEC §6.1). A task's own, which `spawn`
    /// passes on.
    LogLevel,
    /// `?mutant(k)`, which only `ayu test --mutate` writes into a program
    /// (`k` an `Int` literal, the mutation site): whether site `k` is the
    /// mutant the host runs, the exported global `ayu_mutant_active`. It
    /// also marks site `k` as reached, in the exported globals
    /// `ayu_mutant_reached_<n>` (bit `k % 64` of the `k / 64`th).
    Mutant(u32),
    /// `tz_data()` (prelude only): the time zones the program carries, in
    /// `src/tzdata/zones.bin`'s form, which the compiler writes into the
    /// module (`crate::tzdata`).
    TzData,
    /// Fails with `site` unless `cond` holds. `values` are reported with the
    /// failure (the two sides of `assert_eq`).
    Assert {
        site: u32,
        cond: Box<TExpr>,
        values: Vec<TExpr>,
    },
}

/// What a call that waits needs to give `Err("cancelled")` instead of its
/// value, wrapped in `Ok` (SPEC §8.2).
#[derive(Debug, Clone)]
pub struct Cancellable {
    /// `Err("cancelled")`, of the call's `Result` type.
    pub err: Box<TExpr>,
    /// A local of the call's plain type that holds the value (unused by
    /// `send` and `recv`, which have one), and one of the `Result` type for
    /// the `Ok` built around it.
    pub value: u32,
    pub result: u32,
}

/// The deadline of `school(deadline: d) { ... }` (SPEC §8.2).
#[derive(Debug, Clone)]
pub struct SchoolDeadline {
    /// The deadline: a call of [`Builtin::ClockDeadline`], an `Int`.
    pub at: Box<TExpr>,
    /// Locals (`Int`s): the deadline the thread's tasks had before the
    /// school, restored at its end, and this one.
    pub tmps: [u32; 2],
}

#[derive(Debug, Clone)]
pub struct TSelectArm {
    pub chan: TExpr,
    /// Locals: the channel, the received value (the arm's binding, if it has
    /// one), and a counter.
    pub tmps: [u32; 3],
    /// `ch.closed() => ...`: ready once the channel is closed and empty.
    pub closed: bool,
    pub body: TExpr,
}

#[derive(Debug, Clone)]
pub struct TArm {
    pub pat: TPat,
    pub guard: Option<TExpr>,
    pub body: TExpr,
    /// Set by [`crate::perceus`] when the scrutinee, a variable, was moved
    /// into the `match` because some arms never read it again: this arm
    /// still reads it, so once its pattern matches the variable gets a
    /// reference of its own to the scrutinee.
    pub restore: Option<u32>,
    /// Set by [`crate::perceus`] on an arm of `match e.f` (a field of a
    /// variable, kept in the match's local) that reads the variable whole
    /// again, when the other arms do not: the field moved out of the variable
    /// before the match, and once the pattern matches this arm puts the
    /// match's value back in the field, the variable and the field's offset,
    /// if the slot is empty (it moved out: the object was unique).
    pub put_back: Option<(u32, u32)>,
}

#[derive(Debug, Clone)]
pub enum TPat {
    Wild,
    Bind(u32),
    Int(i64),
    Char(u32),
    Bool(bool),
    Str(String),
    /// An enum variant (`tag` is its index), or a struct (no tag), as in
    /// [`TExprKind::Alloc`]. Each field pattern comes with the field's type;
    /// a struct's are all there, in the order the struct declares them.
    Ctor {
        tag: Option<i32>,
        fields: Vec<(TPat, Ty)>,
    },
}

impl TPat {
    /// Where the fields of a constructor pattern's object start: after an
    /// enum's tag, or at the start of a struct.
    pub fn field_base(tag: Option<i32>) -> u32 {
        if tag.is_some() { ENUM_HEADER } else { 0 }
    }

    pub fn is_irrefutable(&self) -> bool {
        matches!(self, TPat::Wild | TPat::Bind(_))
    }
}

// ----------------------------------------------------------------- globals

struct FnSig<'a> {
    decl: &'a FnDecl,
    /// May mention `Param(i)` for the function's type parameters.
    params: Vec<Ty>,
    ret: Ty,
    effects: Effects,
    /// The traits each type parameter must implement, with their type
    /// arguments.
    bounds: Vec<Vec<TraitApp>>,
    /// For a trait's own method: the trait.
    of_trait: Option<usize>,
}

/// A trait with its type arguments, as a bound or an impl names it:
/// `Hole[Part]`. The arguments may mention the type parameters of the
/// declaration it is in.
#[derive(Debug, Clone, PartialEq)]
struct TraitApp {
    trait_: usize,
    args: Vec<Ty>,
}

/// An `impl Trait for Type` block.
struct ImplDef {
    trait_: usize,
    head: Head,
    /// How many type parameters the block has: `impl[T] ...`.
    generics: usize,
    /// The type, and the trait's arguments, which may mention them.
    self_ty: Ty,
    args: Vec<Ty>,
    /// The bounds of each type parameter.
    bounds: Vec<Vec<TraitApp>>,
    /// The trait as written, with its arguments: `Hole[Part]`.
    shown: String,
    span: Span,
    /// The function of each of the trait's methods: the block's own, or the
    /// trait's default.
    methods: Vec<(String, usize)>,
}

/// How a type implements a generic trait with given arguments.
enum Fit {
    /// The type is not known yet.
    Unknown,
    No,
    One,
    /// More than one bound or impl fits: each as written, with an impl's line.
    Many(Vec<(String, Option<usize>)>),
}

impl MethodSet {
    /// The function a call goes through: the only one, or the trait's.
    fn pick(&self) -> usize {
        match self.fns[..] {
            [f] => f,
            _ => self.via.expect("a method of several impls is a trait's"),
        }
    }
}

/// The functions a method name has for a type: one, or, where a type
/// implements a generic trait more than once (`impl Hole[Part] for Int`
/// and `impl Hole[Html] for Int`), one for each impl.
struct MethodSet {
    fns: Vec<usize>,
    /// For a trait's method: the trait's own function, which a call goes
    /// through until it is known which impl it means.
    via: Option<usize>,
}

struct Globals<'a> {
    /// The functions the tests mock (`mock(f, ...)`, see [`MockOp`]), by
    /// index into `sigs`, each with its slot.
    mocks: HashMap<usize, u32>,
    /// Whether the build has tests, and so mocks: `mock` in a function a
    /// production build keeps (a test's helper, which nothing there calls)
    /// does nothing.
    mocking: bool,
    adts: Vec<AdtDef>,
    type_names: HashMap<String, usize>,
    /// Constructor name -> (enum index, variant index).
    ctors: HashMap<String, (usize, usize)>,
    fn_names: HashMap<String, usize>,
    /// A struct with `invariant` clauses -> the function that checks them
    /// (see [`crate::ast::invariant_fn`]), which each value built is passed to.
    invariants: HashMap<usize, String>,
    sigs: Vec<FnSig<'a>>,
    traits: Vec<TraitDef>,
    trait_names: HashMap<String, usize>,
    /// The methods and associated functions of each type: its own (`impl
    /// Point`), those of the traits it implements, and their defaults.
    methods: HashMap<(Head, String), MethodSet>,
    /// The `impl Trait for Type` blocks.
    impls: Vec<ImplDef>,
    /// The blocks of each trait and type: (trait, type) -> indices into `impls`.
    impls_of: HashMap<(usize, Head), Vec<usize>>,
    /// What other packages may not see of a type, by its index.
    insides: HashMap<usize, Insides>,
    /// The ADTs declared with `newtype` (see [`erase_newtypes`]).
    newtypes: HashSet<usize>,
    /// The ADTs of the prelude.
    prelude_types: HashSet<usize>,
    /// The source files' names, by [`Span::file`], for the places an
    /// error's provenance names (empty for a program given as text).
    files: Vec<String>,
    /// The language version of each package (SPEC §13.7): a check gated by
    /// version asks `g.versions.of_fn(sig.decl).has(&CHANGE)`.
    versions: Versions,
}

/// What packages other than a type's own may not do with it: build it, read
/// its fields, or name its constructors if it is `opaque`; build it or read
/// a field if it has `private` fields.
struct Insides {
    /// `"prelude"` for a type of the prelude.
    package: String,
    /// A type of the prelude: hidden from all but the prelude's own items.
    prelude: bool,
    opaque: bool,
    private: Vec<String>,
}

struct TraitDef {
    name: String,
    /// The first line of its doc comment, or empty.
    about: String,
    /// Of the prelude.
    prelude: bool,
    /// `[P]` in `trait Hole[P]`: a method's type parameters are `Self`,
    /// then these.
    generics: Vec<String>,
    /// Each method's function: its first type parameter is `Self`.
    methods: Vec<(String, usize)>,
}

impl Globals<'_> {
    /// The name of function `fi` in what the compiler writes out. The
    /// methods of impls of a generic trait say which impl, as one type may
    /// have several: `Int.hole (Hole[Part])`.
    fn fn_name(&self, fi: usize) -> String {
        format!("{}{}", self.sigs[fi].decl.name, self.impl_note(fi))
    }

    /// The function `name` means in the body of `user`. In the prelude's own
    /// it is the prelude's, whatever the program calls its functions; and so
    /// is `prelude:name`, which the calls the compiler writes say.
    fn find_fn(&self, user: &FnDecl, name: &str) -> Option<usize> {
        if let Some(own) = name.strip_prefix(crate::PRELUDE_PREFIX) {
            return self.prelude_fn(own);
        }
        if user.prelude
            && let Some(fi) = self.prelude_fn(name)
        {
            return Some(fi);
        }
        find(&self.fn_names, &user.package, name).copied()
    }

    /// The prelude's function `name`: `prelude:name` where the program has a
    /// function of its own by that name.
    fn prelude_fn(&self, name: &str) -> Option<usize> {
        self.fn_names
            .get(&format!("{}{name}", crate::PRELUDE_PREFIX))
            .or_else(|| self.fn_names.get(name))
            .copied()
            .filter(|&fi| self.sigs[fi].decl.prelude)
    }

    /// What `fn_name` adds to a function's name: ` (Hole[Part])`.
    fn impl_note(&self, fi: usize) -> String {
        if self.sigs[fi].of_trait.is_some() {
            return String::new();
        }
        self.impls
            .iter()
            .find(|i| !i.args.is_empty() && i.methods.iter().any(|(_, f)| *f == fi))
            .map_or(String::new(), |i| format!(" ({})", i.shown))
    }
}

impl TraitDef {
    /// The trait with its type parameters, for a hint: `Hole[P]`.
    fn shown(&self) -> String {
        if self.generics.is_empty() {
            self.name.clone()
        } else {
            format!("{}[{}]", self.name, self.generics.join(", "))
        }
    }
}

/// What methods are looked up by: a type without its type arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Head {
    Int,
    Float,
    Float32,
    Char,
    Bool,
    Str,
    Unit,
    Adt(usize),
}

/// What `Type.name(args)` is called on: a type parameter (or what it
/// stands for in an instance), or a named type.
#[derive(Clone, Copy)]
enum SelfType {
    Ty(Ty),
    Head(Head),
}

impl Head {
    fn of(types: &Types, ty: Ty) -> Option<Head> {
        Some(match types.kind(ty) {
            TyKind::Int => Head::Int,
            TyKind::Float => Head::Float,
            TyKind::Float32 => Head::Float32,
            TyKind::Char => Head::Char,
            TyKind::Bool => Head::Bool,
            TyKind::Str => Head::Str,
            TyKind::Unit => Head::Unit,
            TyKind::Adt(a, _) => Head::Adt(*a),
            _ => return None,
        })
    }
}

impl TProgram {
    /// A type of the checked program as the source writes it (`Array[Int]`,
    /// `fn(Request) -> Response with Net`), for a tool that says the type
    /// of an expression: `ayu lsp`'s hover. The program's functions are
    /// instances, so a type parameter left in one shows as `T0`.
    pub fn show_ty(&self, ty: Ty) -> String {
        show(&self.types, &self.adts, &[], ty)
    }
}

/// Formats a type for error messages. `params` names the type parameters in scope.
fn show(types: &Types, adts: &[AdtDef], params: &[String], ty: Ty) -> String {
    match types.kind(ty) {
        TyKind::Int => "Int".into(),
        TyKind::Float => "Float".into(),
        TyKind::Float32 => "Float32".into(),
        TyKind::Char => "Char".into(),
        TyKind::Bool => "Bool".into(),
        TyKind::Str => "String".into(),
        TyKind::Unit => "()".into(),
        TyKind::Never => "Never".into(),
        TyKind::Var(_) => "_".into(),
        TyKind::Param(i) => params
            .get(*i as usize)
            .cloned()
            .unwrap_or_else(|| format!("T{i}")),
        TyKind::Eff(e) => e.to_string(),
        // A struct whose capability variable stands for none: `Routes`.
        TyKind::Adt(a, args)
            if args.len() == 1 && types.kind(args[0]) == &TyKind::Eff(Effects::NONE) =>
        {
            adts[*a].name.clone()
        }
        TyKind::Adt(a, args) if args.is_empty() => adts[*a].name.clone(),
        TyKind::Adt(a, args) if is_tuple(&adts[*a].name) => {
            let args: Vec<String> = args.iter().map(|x| show(types, adts, params, *x)).collect();
            format!("({})", args.join(", "))
        }
        TyKind::Adt(a, args) => {
            let args: Vec<String> = args.iter().map(|x| show(types, adts, params, *x)).collect();
            format!("{}[{}]", adts[*a].name, args.join(", "))
        }
        TyKind::Fn(ps, r, e) => {
            let ps: Vec<String> = ps.iter().map(|x| show(types, adts, params, *x)).collect();
            let mut out = format!("fn({})", ps.join(", "));
            if *r != Types::UNIT {
                out += &format!(" -> {}", show(types, adts, params, *r));
            }
            if !e.is_empty() {
                out += &format!(" with {e}");
            }
            out
        }
    }
}

/// A value no pattern of a `match` covers, for its error message.
#[derive(Debug, Clone)]
enum Witness {
    Any,
    Bool(bool),
    /// A variant of an enum, with its fields when they matter.
    Ctor(usize, usize, Option<Vec<Witness>>),
}

/// Whether `value` is what an assignment to a part of a variable gives it:
/// `xs.?set(i, v)`, `p.?put_f(v)`.
fn puts_a_part(value: &Expr) -> bool {
    matches!(&value.kind, ExprKind::Method(_, m, _)
        if m == crate::parser::ELEMENT_PUT || m.starts_with(crate::parser::FIELD_PUT))
}

/// Whether the type is a tuple: the prelude's `Tuple2` to `Tuple6`.
pub(crate) fn is_tuple(name: &str) -> bool {
    name.strip_prefix("Tuple")
        .and_then(|n| n.parse::<usize>().ok())
        .is_some_and(|n| (2..=crate::parser::MAX_TUPLE).contains(&n))
}

/// A type's name without the prefix the prelude's types take where the
/// program has its own of the same name: `prelude:List` is `List`.
pub(crate) fn prelude_name(name: &str) -> &str {
    name.strip_prefix(crate::PRELUDE_PREFIX).unwrap_or(name)
}

/// The most parts of a string template added up in one chain of `+`; a
/// longer template adds its chains up in a local.
const TEMPLATE_CHAIN: usize = 64;

/// Looks up a global name used in package `pkg` (empty for the main package).
/// A plain name means the package's own item if there is one (public or
/// not), else the main package's or the prelude's; `path.name` is an item of
/// an imported package, already qualified by the parser.
///
/// Items of imported packages are keyed `path.name` when public and
/// `path:name` when not, so other packages cannot reach the private ones.
fn find<'m, V>(map: &'m HashMap<String, V>, pkg: &str, name: &str) -> Option<&'m V> {
    if !pkg.is_empty() && !name.contains('.') {
        for sep in ['.', ':'] {
            if let Some(v) = map.get(&format!("{pkg}{sep}{name}")) {
                return Some(v);
            }
        }
        // The prelude's type or function, where the main package has one of
        // the same name (see `add_prelude`): a package means the prelude's.
        if let Some(v) = map.get(&format!("{}{name}", crate::PRELUDE_PREFIX)) {
            return Some(v);
        }
    }
    map.get(name)
}

/// A capability the program declares, as `name` means it in package `pkg`
/// (the way [`find`] looks up items).
fn find_capability(pkg: &str, name: &str) -> Option<Effects> {
    use crate::effects::find_declared;
    if !pkg.is_empty() && !name.contains('.') {
        for sep in ['.', ':'] {
            if let Some(e) = find_declared(&format!("{pkg}{sep}{name}")) {
                return Some(e);
            }
        }
    }
    find_declared(name)
}

/// For an unknown `path.name`: a note if the package has the item but it is
/// not public.
fn hidden(name: &str, exists: impl Fn(&str) -> bool) -> String {
    match name.rsplit_once('.') {
        Some((path, item)) if exists(&format!("{path}:{item}")) => {
            format!(" ('{item}' is not `pub` in the package {path:?})")
        }
        _ => String::new(),
    }
}

/// Resolves a written type in package `pkg`. `params` are the type
/// parameter names in scope; they map to `param_tys[i]`.
// Called while the globals are still being built, so it takes their parts.
#[allow(clippy::too_many_arguments)]
fn resolve_type(
    types: &mut Types,
    adts: &[AdtDef],
    type_names: &HashMap<String, usize>,
    pkg: &str,
    params: &[String],
    effect_params: &[String],
    param_tys: &[Ty],
    t: &TypeExpr,
) -> Result<Ty, CompileError> {
    match t {
        TypeExpr::Unit(_) => Ok(Types::UNIT),
        TypeExpr::Named(name, args, span) => {
            let arity_err = |n: usize| {
                CompileError::new(
                    *span,
                    format!(
                        "type '{name}' takes {n} type argument(s), but {} were given",
                        args.len()
                    ),
                )
            };
            if let Some(i) = params.iter().position(|p| p == name) {
                if !args.is_empty() {
                    return Err(arity_err(0));
                }
                return Ok(param_tys[i]);
            }
            match name.as_str() {
                "Int" | "Bool" if !args.is_empty() => Err(arity_err(0)),
                "Int" => Ok(Types::INT),
                "Float" => Ok(Types::FLOAT),
                "Float32" => Ok(Types::FLOAT32),
                "Char" => Ok(Types::CHAR),
                "Bool" => Ok(Types::BOOL),
                "String" => Ok(Types::STRING),
                // (`chart.Chart`: which value of JavaScript's it is, for
                // `crate::dts`.)
                crate::js::VALUE if !args.is_empty() => resolve_type(
                    types,
                    adts,
                    type_names,
                    pkg,
                    params,
                    effect_params,
                    param_tys,
                    &TypeExpr::Named(name.clone(), Vec::new(), *span),
                ),
                _ => {
                    let Some(&idx) = find(type_names, pkg, name) else {
                        let why = hidden(name, |n| type_names.contains_key(n));
                        return Err(CompileError::new(
                            *span,
                            format!("unknown type '{name}'{why}"),
                        ));
                    };
                    // A struct's capability variable: the capabilities
                    // after its type arguments, none, or a variable.
                    let caps = has_effect_param(&adts[idx]);
                    let types_len = adts[idx].params.len() - caps as usize;
                    if caps && args.len() >= types_len {
                        let mut e = Effects::NONE;
                        for a in &args[types_len..] {
                            match a {
                                TypeExpr::Named(n, xs, s) if xs.is_empty() => {
                                    e = e.union(resolve_effect(n, pkg, effect_params, *s)?);
                                }
                                other => {
                                    return Err(CompileError::new(
                                        other.span(),
                                        format!(
                                            "'{name}' takes {types_len} type argument(s), then capabilities"
                                        ),
                                    ));
                                }
                            }
                        }
                        let mut out = args[..types_len]
                            .iter()
                            .map(|a| {
                                resolve_type(
                                    types,
                                    adts,
                                    type_names,
                                    pkg,
                                    params,
                                    effect_params,
                                    param_tys,
                                    a,
                                )
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        out.push(types.intern(TyKind::Eff(e)));
                        return Ok(types.intern(TyKind::Adt(idx, out)));
                    }
                    if adts[idx].params.len() != args.len() {
                        return Err(arity_err(adts[idx].params.len()));
                    }
                    let args = args
                        .iter()
                        .map(|a| {
                            resolve_type(
                                types,
                                adts,
                                type_names,
                                pkg,
                                params,
                                effect_params,
                                param_tys,
                                a,
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(types.intern(TyKind::Adt(idx, args)))
                }
            }
        }
        TypeExpr::Fn {
            params: ps,
            ret,
            effects,
            ..
        } => {
            let ps = ps
                .iter()
                .map(|a| {
                    resolve_type(
                        types,
                        adts,
                        type_names,
                        pkg,
                        params,
                        effect_params,
                        param_tys,
                        a,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let r = match ret {
                Some(r) => resolve_type(
                    types,
                    adts,
                    type_names,
                    pkg,
                    params,
                    effect_params,
                    param_tys,
                    r,
                )?,
                None => Types::UNIT,
            };
            let mut e = Effects::NONE;
            for (i, (name, span)) in effects.iter().enumerate() {
                // `(fn() with Stdio, Int)`: the comma goes on with the list.
                let after_comma = |mut err: CompileError| {
                    if i > 0 && name.starts_with(|c: char| c.is_ascii_uppercase()) {
                        err.message += &format!(
                            "; after `with`, a comma goes on with the capabilities: if '{name}' is a type, put the fn type in parentheses, as in `(fn() -> Int with Stdio)`"
                        );
                    }
                    err
                };
                e = e.union(resolve_effect(name, pkg, effect_params, *span).map_err(after_comma)?);
            }
            Ok(types.intern(TyKind::Fn(ps, r, e)))
        }
    }
}

/// Whether an ADT has a capability variable: a struct's last parameter,
/// lower-case.
fn has_effect_param(adt: &AdtDef) -> bool {
    adt.params
        .last()
        .is_some_and(|p| p.starts_with(|c: char| c.is_ascii_lowercase()))
}

/// A capability name, one the program declares (seen from package `pkg`),
/// or one of the function's capability variables.
fn resolve_effect(
    name: &str,
    pkg: &str,
    effect_params: &[String],
    span: Span,
) -> Result<Effects, CompileError> {
    if let Some(i) = effect_params.iter().position(|p| p == name) {
        return Ok(Effects::var(i));
    }
    // `Log[Warn]`: the level is the function's (`log_level`).
    if let Some((base, arg)) = name.strip_suffix(']').and_then(|n| n.split_once('[')) {
        if base != "Log" {
            return Err(CompileError::new(
                span,
                format!("'{base}' takes no argument: only `Log` does, a level (`Log[Warn]`)"),
            ));
        }
        if log_level_of(arg).is_none() {
            return Err(CompileError::new(
                span,
                format!("'{arg}' is not a level of `Log`: write Debug, Info, Warn or Error"),
            ));
        }
        return Ok(Effects::one(Effect::Log));
    }
    if let Some(e) = find_capability(pkg, name) {
        return Ok(e);
    }
    match Effect::from_name(name) {
        Some(e) => Ok(Effects::one(e)),
        None if name.contains('.') => {
            let why = hidden(name, crate::effects::is_declared);
            Err(CompileError::new(
                span,
                format!("unknown capability '{name}'{why}"),
            ))
        }
        None => {
            let all: Vec<&str> = Effect::ALL.iter().map(|e| e.name()).collect();
            let var = if name.starts_with(|c: char| c.is_ascii_lowercase()) {
                format!(
                    ", or a capability variable declared with the function's type parameters, as in `fn f[{name}](...)`"
                )
            } else {
                String::new()
            };
            Err(CompileError::new(
                span,
                format!(
                    "unknown capability '{name}'; expected one of: {}, or one declared with `capability {name}`{var}",
                    all.join(", ")
                ),
            ))
        }
    }
}

/// The function `name` as a program calls it: `Job.?with_run`, which
/// `derives With` writes, is `Job.with(run: ...)`.
fn as_called(name: &str) -> String {
    match name.split_once(".?with_") {
        Some((of, field)) => format!("{of}.with({field}: ...)"),
        None => name.to_string(),
    }
}

/// A level of `Log[...]`, as `log_write` numbers them.
fn log_level_of(name: &str) -> Option<u8> {
    match name {
        "Debug" => Some(0),
        "Info" => Some(1),
        "Warn" => Some(2),
        "Error" => Some(3),
        _ => None,
    }
}

/// The level from which logs are written in a call of a function with these
/// capabilities (`with Log` is 0, every level; `with Log[Warn]` is 2), or
/// `None` without `Log`: a log is written only in such a call (SPEC §6.1).
pub fn declared_log_level(effects: &[(String, Span)]) -> Option<u8> {
    effects.iter().find_map(|(n, _)| match n.as_str() {
        "Log" => Some(0),
        n => n
            .strip_prefix("Log[")
            .and_then(|r| r.strip_suffix(']'))
            .and_then(log_level_of),
    })
}

fn param_tys(types: &mut Types, n: usize) -> Vec<Ty> {
    (0..n as u32)
        .map(|i| types.intern(TyKind::Param(i)))
        .collect()
}

/// Fills in which types implement which traits, and the methods of each
/// type, and checks each impl against its trait.
fn link_impls(g: &mut Globals, types: &mut Types, program: &Program) -> Result<(), CompileError> {
    // Each `impl Trait for Type` block, by its place among the items: its
    // index in `g.impls`, the type's name, and the methods it gives.
    let mut blocks: HashMap<usize, (usize, String, Vec<String>)> = HashMap::new();
    let mut order = Vec::new();
    // The block of each method: the parser puts a block's methods right
    // after it. (Spans tell blocks apart only within a file: the prelude's,
    // and another file's, may start where one of the program's does.)
    let mut block_of: HashMap<*const FnDecl, usize> = HashMap::new();
    let mut current = None;
    for (place, item) in program.items.iter().enumerate() {
        let imp = match item {
            Item::Impl(imp) => imp,
            Item::Fn(f) => {
                if let (Some(o), Some((b, span))) = (&f.owner, current)
                    && o.impl_span == span
                {
                    block_of.insert(f as *const FnDecl, b);
                }
                continue;
            }
            _ => {
                current = None;
                continue;
            }
        };
        current = Some((place, imp.span));
        let ptys = param_tys(types, imp.generics.len());
        let self_ty = resolve_type(
            types,
            &g.adts,
            &g.type_names,
            &imp.package,
            &imp.generics,
            &imp.effect_params,
            &ptys,
            &imp.self_ty,
        )?;
        let Some(head) = Head::of(types, self_ty) else {
            return Err(CompileError::new(
                imp.self_ty.span(),
                "methods can be defined for named types only, not for a type parameter or a function type",
            ));
        };
        for t in imp.bounds.iter().flatten() {
            if find(&g.trait_names, &imp.package, &t.name).is_none() {
                return Err(CompileError::new(
                    t.span,
                    format!("unknown trait '{}'", t.name),
                ));
            }
        }
        let Some(tref) = &imp.trait_ref else {
            continue;
        };
        let app = resolve_trait(g, types, &imp.package, &imp.generics, &[], &ptys, tref)?;
        // (One that is wrong is an error of the block's methods.)
        let bounds = imp
            .bounds
            .iter()
            .map(|traits| {
                let of = |t| {
                    resolve_trait(
                        g,
                        types,
                        &imp.package,
                        &imp.generics,
                        &imp.effect_params,
                        &ptys,
                        t,
                    )
                };
                traits.iter().map(of).filter_map(Result::ok).collect()
            })
            .collect();
        let tname = show(types, &g.adts, &imp.generics, self_ty);
        let shown = show_trait(types, &g.adts, &g.traits, &imp.generics, &app);
        // One type may implement a generic trait more than once, with
        // other arguments: `Hole[Part]` and `Hole[Html]`.
        if let Some(first) = g
            .impls_of
            .get(&(app.trait_, head))
            .into_iter()
            .flatten()
            .map(|&k| &g.impls[k])
            .find(|i| i.args == app.args)
        {
            return Err(CompileError::new(
                imp.span,
                format!(
                    "trait '{shown}' is already implemented for type {tname} (line {})",
                    first.span.line
                ),
            ));
        }
        blocks.insert(place, (g.impls.len(), tname, Vec::new()));
        g.impls_of
            .entry((app.trait_, head))
            .or_default()
            .push(g.impls.len());
        g.impls.push(ImplDef {
            trait_: app.trait_,
            head,
            generics: imp.generics.len(),
            self_ty,
            args: app.args,
            bounds,
            shown,
            span: imp.span,
            methods: Vec::new(),
        });
        order.push(place);
    }
    let in_trait: std::collections::HashSet<usize> = g
        .traits
        .iter()
        .flat_map(|t| t.methods.iter().map(|(_, fi)| *fi))
        .collect();
    for fi in 0..g.sigs.len() {
        let decl = g.sigs[fi].decl;
        let Some(owner) = &decl.owner else { continue };
        if in_trait.contains(&fi) {
            continue;
        }
        let ptys = param_tys(types, decl.generics.len());
        let self_ty = resolve_type(
            types,
            &g.adts,
            &g.type_names,
            &decl.package,
            &decl.generics,
            &decl.effect_params,
            &ptys,
            &owner.self_ty,
        )?;
        let Some(head) = Head::of(types, self_ty) else {
            return Err(CompileError::new(
                owner.self_ty.span(),
                "methods can be defined for named types only, not for a type parameter or a function type",
            ));
        };
        let tname = show(types, &g.adts, &decl.generics, self_ty);
        let block = block_of
            .get(&(decl as *const FnDecl))
            .and_then(|b| blocks.get(b))
            .map(|(k, _, _)| *k);
        // The trait's function of this name, for a method of an impl.
        let via = block.and_then(|k| {
            g.traits[g.impls[k].trait_]
                .methods
                .iter()
                .find(|(m, _)| *m == owner.method)
                .map(|(_, tfi)| *tfi)
        });
        match g.methods.get_mut(&(head, owner.method.clone())) {
            // Another impl of the same generic trait.
            Some(set) if via.is_some() && set.via == via => set.fns.push(fi),
            Some(_) => {
                return Err(CompileError::new(
                    decl.span,
                    format!(
                        "method '{}' is defined twice for type {tname}",
                        owner.method
                    ),
                ));
            }
            None => {
                g.methods.insert(
                    (head, owner.method.clone()),
                    MethodSet { fns: vec![fi], via },
                );
            }
        }
        let Some(k) = block else {
            continue;
        };
        if let Some((_, _, given)) = block_of
            .get(&(decl as *const FnDecl))
            .and_then(|b| blocks.get_mut(b))
        {
            given.push(owner.method.clone());
        }
        let trait_ = &g.traits[g.impls[k].trait_];
        let Some(tfi) = via else {
            let names: Vec<String> = trait_
                .methods
                .iter()
                .map(|(m, _)| format!("'{m}'"))
                .collect();
            return Err(CompileError::new(
                decl.span,
                format!(
                    "trait '{}' has no method '{}'; it has {}",
                    trait_.name,
                    owner.method,
                    names.join(", ")
                ),
            ));
        };
        g.impls[k].methods.push((owner.method.clone(), fi));
        // The trait's signature, with `Self` as this type and the trait's
        // type parameters as the impl's arguments.
        let mut with: Vec<Ty> = vec![self_ty];
        with.extend(g.impls[k].args.iter().copied());
        let want = &g.sigs[tfi];
        let (want_params, want_ret, want_effects) = (want.params.clone(), want.ret, want.effects);
        let want_params: Vec<Ty> = want_params.iter().map(|p| types.subst(*p, &with)).collect();
        let want_ret = types.subst(want_ret, &with);
        let got = &g.sigs[fi];
        if want_params != got.params
            || want_ret != got.ret
            || !got.effects.minus(want_effects).is_empty()
        {
            let generics = &decl.generics;
            let mut sig = format!(
                "fn {}({})",
                owner.method,
                want_params
                    .iter()
                    .enumerate()
                    .map(|(i, t)| if i == 0 && owner.has_self {
                        "self".to_string()
                    } else {
                        show(types, &g.adts, generics, *t)
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            if want_ret != Types::UNIT {
                sig += &format!(" -> {}", show(types, &g.adts, generics, want_ret));
            }
            if !want_effects.is_empty() {
                sig += &format!(" with {want_effects}");
            }
            return Err(CompileError::new(
                decl.span,
                format!(
                    "method '{}' does not match its declaration in trait '{}': expected `{sig}`",
                    owner.method, g.impls[k].shown
                ),
            ));
        }
        // A call through the trait and a call of the impl's own method are
        // written alike: the labels are the trait's.
        let labels = |d: &FnDecl| -> Vec<String> {
            d.params
                .iter()
                .filter(|p| p.labelled)
                .map(|p| format!("`{}:`", p.name))
                .collect()
        };
        let want_labels = labels(g.sigs[tfi].decl);
        if want_labels != labels(decl) {
            let shown = if want_labels.is_empty() {
                "none".to_string()
            } else {
                want_labels.join(", ")
            };
            return Err(CompileError::new(
                decl.span,
                format!(
                    "method '{}' does not match its declaration in trait '{}': its labelled parameters are the trait's ({shown})",
                    owner.method, g.impls[k].shown
                ),
            ));
        }
    }
    // What a block leaves out: a default, or an error.
    for place in order {
        let (k, tname, given) = &blocks[&place];
        let (ti, head) = (g.impls[*k].trait_, g.impls[*k].head);
        for (m, tfi) in g.traits[ti].methods.clone() {
            if given.contains(&m) {
                continue;
            }
            let decl = g.sigs[tfi].decl;
            if decl.owner.as_ref().is_some_and(|o| o.required) {
                return Err(CompileError::new(
                    g.impls[*k].span,
                    format!(
                        "the impl of trait '{}' for type {tname} is missing the method '{m}'",
                        g.impls[*k].shown
                    ),
                ));
            }
            // `Show`'s `shown()` left to its default is the impl's own
            // `to_string()`: the same text, called so that the impl's bounds
            // are checked where it is called (`Some(secret).shown()` is an
            // error there, and not in the prelude's default).
            // (A program's own `Show` renames the prelude's, which is then
            // the one this is for.)
            let renamed = format!("{}Show", crate::PRELUDE_PREFIX);
            let prelude_show = if g.traits.iter().any(|t| t.name == renamed) {
                renamed.as_str()
            } else {
                "Show"
            };
            let tfi = if m == "shown" && g.traits[ti].name == prelude_show {
                g.impls[*k]
                    .methods
                    .iter()
                    .find(|(n, _)| n == "to_string")
                    .map_or(tfi, |&(_, f)| f)
            } else {
                tfi
            };
            g.impls[*k].methods.push((m.clone(), tfi));
            // The type's own method of this name stays what the name means.
            match g.methods.get_mut(&(head, m.clone())) {
                Some(set) if set.via == Some(tfi) => {
                    if !set.fns.contains(&tfi) {
                        set.fns.push(tfi);
                    }
                }
                Some(_) => {}
                None => {
                    g.methods.insert(
                        (head, m),
                        MethodSet {
                            fns: vec![tfi],
                            via: Some(tfi),
                        },
                    );
                }
            }
        }
    }
    Ok(())
}

/// The names a program cannot give a function of its own: the builtins'
/// (SPEC §6.2 lists them), sorted.
pub fn builtin_names() -> Vec<&'static str> {
    let mut names: Vec<&str> = Builtin::ALL
        .iter()
        .map(|b| b.source_name())
        .chain([
            "assert",
            "assert_eq",
            "chan",
            "cancelled",
            "hash_seed",
            "log_level",
            "tz_data",
        ])
        // Not names a program could write (`school(deadline:)`).
        .filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether `f` is one of the prelude's `extern` functions of
/// `assert_scales` (`ayu:scale`), which only observe the program, as trace
/// points do, or of the inputs of a `for` test (`ayu:gen`), which only
/// `ayu test` gives: calling one needs no capability, though its signature
/// has `Ffi`, as every `extern` function's has.
fn observes_only(f: &FnDecl) -> bool {
    f.prelude
        && matches!(&f.body.kind, ExprKind::Hole(h)
            if matches!(h.strip_prefix(crate::parser::EXTERN_BODY),
                Some(crate::codegen::SCALE_MODULE | crate::codegen::GEN_MODULE)))
}

/// Adds a function's signature to the globals; returns its index.
fn add_sig<'a>(
    g: &mut Globals<'a>,
    types: &mut Types,
    f: &'a FnDecl,
) -> Result<usize, CompileError> {
    if f.owner.is_none() && builtin_names().contains(&f.name.as_str()) {
        return Err(CompileError::new(
            f.span,
            format!(
                "'{}' is a builtin function; give this one another name (SPEC §6.2 lists the builtins' names)",
                f.name
            ),
        ));
    }
    let ptys = param_tys(types, f.generics.len());
    let params = f
        .params
        .iter()
        .map(|p| {
            resolve_type(
                types,
                &g.adts,
                &g.type_names,
                &f.package,
                &f.generics,
                &f.effect_params,
                &ptys,
                &p.ty,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let ret = match &f.ret {
        Some(t) => resolve_type(
            types,
            &g.adts,
            &g.type_names,
            &f.package,
            &f.generics,
            &f.effect_params,
            &ptys,
            t,
        )?,
        None => Types::UNIT,
    };
    let mut effects = Effects::NONE;
    for (name, span) in &f.effects {
        let e = resolve_effect(name, &f.package, &f.effect_params, *span)?;
        if effects.union(e) == effects {
            return Err(CompileError::new(
                *span,
                format!("capability '{name}' is listed twice"),
            ));
        }
        effects = effects.union(e);
    }
    let mut bounds = Vec::new();
    for traits in &f.bounds {
        let mut found = Vec::new();
        for t in traits {
            found.push(resolve_trait(
                g,
                types,
                &f.package,
                &f.generics,
                &f.effect_params,
                &ptys,
                t,
            )?);
        }
        bounds.push(found);
    }
    // Methods are found through their type, not by name.
    if f.owner.is_none() && g.fn_names.insert(f.name.clone(), g.sigs.len()).is_some() {
        return Err(CompileError::new(
            f.span,
            format!("function '{}' is defined twice", f.name),
        ));
    }
    g.sigs.push(FnSig {
        decl: f,
        params,
        ret,
        effects,
        bounds,
        of_trait: None,
    });
    Ok(g.sigs.len() - 1)
}

/// A trait as a bound or an impl names it, in `package`, where `generics`
/// (as `ptys`) and `effect_params` are in scope.
#[allow(clippy::too_many_arguments)]
fn resolve_trait(
    g: &Globals,
    types: &mut Types,
    package: &str,
    generics: &[String],
    effect_params: &[String],
    ptys: &[Ty],
    t: &TraitRef,
) -> Result<TraitApp, CompileError> {
    let Some(&ti) = find(&g.trait_names, package, &t.name) else {
        let why = hidden(&t.name, |n| g.trait_names.contains_key(n));
        return Err(CompileError::new(
            t.span,
            format!("unknown trait '{}'{why}", t.name),
        ));
    };
    let want = g.traits[ti].generics.len();
    if t.args.len() != want {
        return Err(CompileError::new(
            t.span,
            format!(
                "trait '{}' takes {want} type argument(s), but {} were given",
                t.name,
                t.args.len()
            ),
        ));
    }
    let args = t
        .args
        .iter()
        .map(|a| {
            resolve_type(
                types,
                &g.adts,
                &g.type_names,
                package,
                generics,
                effect_params,
                ptys,
                a,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(TraitApp { trait_: ti, args })
}

/// A trait with its arguments, for messages: `Hole[Part]`.
fn show_trait(
    types: &Types,
    adts: &[AdtDef],
    traits: &[TraitDef],
    params: &[String],
    app: &TraitApp,
) -> String {
    let name = &traits[app.trait_].name;
    if app.args.is_empty() {
        return name.clone();
    }
    let args: Vec<String> = app
        .args
        .iter()
        .map(|a| show(types, adts, params, *a))
        .collect();
    format!("{name}[{}]", args.join(", "))
}

/// The types the compiler has without a declaration, in the prelude or
/// anywhere else: a program cannot declare one of these names. (The
/// prelude's types, `List`, `Map`, `Duration`, are declared there.)
pub const BUILT_IN_TYPES: [&str; 14] = [
    "Int", "Float", "Float32", "Char", "Bool", "String", "Array", "Bytes", "Option", "Result",
    "Task", "Chan", "Listener", "Conn",
];

/// The program's declarations: its types, constructors, functions' signatures,
/// traits, and which types implement them.
fn declare<'a>(program: &'a Program, types: &mut Types) -> Result<Globals<'a>, CompileError> {
    let mut g = Globals {
        mocks: HashMap::new(),
        mocking: false,
        adts: Vec::new(),
        type_names: HashMap::new(),
        ctors: HashMap::new(),
        insides: HashMap::new(),
        prelude_types: HashSet::new(),
        newtypes: HashSet::new(),
        fn_names: HashMap::new(),
        invariants: HashMap::new(),
        sigs: Vec::new(),
        traits: Vec::new(),
        trait_names: HashMap::new(),
        methods: HashMap::new(),
        impls: Vec::new(),
        impls_of: HashMap::new(),
        files: Vec::new(),
        versions: Versions::default(),
    };
    g.type_names.insert("Task".to_string(), TASK);
    g.adts.push(AdtDef {
        name: "Task".to_string(),
        params: vec!["T".to_string()],
        kind: AdtKind::Task,
    });
    g.type_names.insert("Chan".to_string(), CHAN);
    g.adts.push(AdtDef {
        name: "Chan".to_string(),
        params: vec!["T".to_string()],
        kind: AdtKind::Chan,
    });
    g.type_names.insert("Option".to_string(), OPTION);
    let t = types.intern(TyKind::Param(0));
    g.adts.push(AdtDef {
        name: "Option".to_string(),
        params: vec!["T".to_string()],
        kind: AdtKind::Enum {
            variants: vec![
                VariantDef {
                    name: "None".to_string(),
                    fields: Vec::new(),
                    names: Vec::new(),
                },
                VariantDef {
                    name: "Some".to_string(),
                    fields: vec![t],
                    names: vec![None],
                },
            ],
        },
    });
    g.ctors.insert("None".to_string(), (OPTION, 0));
    g.ctors.insert("Some".to_string(), (OPTION, 1));
    for (name, idx) in [("Listener", LISTENER), ("Conn", CONN)] {
        g.type_names.insert(name.to_string(), idx);
        g.adts.push(AdtDef {
            name: name.to_string(),
            params: Vec::new(),
            kind: AdtKind::Handle,
        });
    }
    g.type_names.insert("Result".to_string(), RESULT);
    let e = types.intern(TyKind::Param(1));
    g.adts.push(AdtDef {
        name: "Result".to_string(),
        params: vec!["T".to_string(), "E".to_string()],
        kind: AdtKind::Enum {
            variants: vec![
                VariantDef {
                    name: "Ok".to_string(),
                    fields: vec![t],
                    names: vec![None],
                },
                VariantDef {
                    name: "Err".to_string(),
                    fields: vec![e],
                    names: vec![None],
                },
            ],
        },
    });
    g.ctors.insert("Ok".to_string(), (RESULT, 0));
    g.ctors.insert("Err".to_string(), (RESULT, 1));
    g.type_names.insert("Array".to_string(), ARRAY);
    g.adts.push(AdtDef {
        name: "Array".to_string(),
        params: vec!["T".to_string()],
        kind: AdtKind::Array,
    });
    g.type_names.insert("Bytes".to_string(), BYTES);
    g.adts.push(AdtDef {
        name: "Bytes".to_string(),
        params: Vec::new(),
        kind: AdtKind::Array,
    });

    // The program's own capabilities, before any signature lists one.
    crate::effects::clear_declared();
    for item in &program.items {
        let Item::Capability(c) = item else { continue };
        let base = c.name.rsplit(['.', ':']).next().unwrap_or(&c.name);
        if Effect::from_name(base).is_some() {
            return Err(CompileError::new(
                c.span,
                format!("capability '{base}' is built in; choose another name"),
            ));
        }
        if crate::effects::is_declared(&c.name) {
            return Err(CompileError::new(
                c.span,
                format!("capability '{}' is declared twice", c.name),
            ));
        }
        if crate::effects::declare(&c.name, &c.name.replace(':', ".")).is_none() {
            return Err(CompileError::new(
                c.span,
                format!(
                    "too many capabilities: a program may declare at most {}",
                    crate::effects::MAX_DECLARED
                ),
            ));
        }
    }

    // Pass 1: declare type names so that types can refer to each other.
    for item in &program.items {
        // A struct's capability variable is its last parameter, lower-case:
        // its type's last argument is what it stands for (`TyKind::Eff`).
        let (name, generics, span, kind) = match item {
            Item::Struct(s) => (
                &s.name,
                &[s.generics.as_slice(), s.effect_params.as_slice()].concat(),
                s.span,
                AdtKind::Struct { fields: Vec::new() },
            ),
            Item::Enum(e) => (
                &e.name,
                &e.generics,
                e.span,
                AdtKind::Enum {
                    variants: Vec::new(),
                },
            ),
            Item::Trait(t) => {
                if find(&g.trait_names, &t.package, &t.name).is_some() {
                    return Err(CompileError::new(
                        t.span,
                        format!("trait '{}' is defined twice", t.name),
                    ));
                }
                g.trait_names.insert(t.name.clone(), g.traits.len());
                g.traits.push(TraitDef {
                    name: t.name.clone(),
                    about: t.about.clone(),
                    prelude: t.prelude,
                    generics: t.generics.clone(),
                    methods: Vec::new(),
                });
                continue;
            }
            Item::Fn(_) | Item::Impl(_) | Item::Capability(_) => continue,
        };
        if BUILT_IN_TYPES.contains(&name.as_str()) {
            let builtin = match name.as_str() {
                "Option" => " (`enum Option[T] { None, Some(T) }`)",
                "Result" => " (`enum Result[T, E] { Ok(T), Err(E) }`)",
                _ => "",
            };
            return Err(CompileError::new(
                span,
                format!("type '{name}' is built in{builtin}; remove this definition"),
            ));
        }
        if g.type_names.contains_key(name) {
            return Err(CompileError::new(
                span,
                format!("type '{name}' is defined twice"),
            ));
        }
        g.type_names.insert(name.clone(), g.adts.len());
        let (package, attrs, private) = match item {
            Item::Struct(s) => (
                &s.package,
                &s.attrs,
                s.fields
                    .iter()
                    .filter(|f| {
                        f.attrs
                            .iter()
                            .any(|a| a.name == crate::parser::PRIVATE_ATTR)
                    })
                    .map(|f| f.name.clone())
                    .collect(),
            ),
            Item::Enum(e) => (&e.package, &e.attrs, Vec::new()),
            _ => unreachable!("a type"),
        };
        let opaque = attrs.iter().any(|a| a.name == crate::parser::OPAQUE_ATTR);
        let prelude = attrs.iter().any(|a| a.name == crate::parser::PRELUDE_ATTR);
        if prelude {
            g.prelude_types.insert(g.adts.len());
        }
        if opaque && !private.is_empty() {
            return Err(CompileError::new(
                span,
                format!(
                    "'{name}' is opaque, so its field '{}' is hidden already; remove `private`",
                    private[0]
                ),
            ));
        }
        if opaque || !private.is_empty() {
            let insides = Insides {
                package: if prelude {
                    "prelude".to_string()
                } else {
                    package.clone()
                },
                prelude,
                opaque,
                private,
            };
            g.insides.insert(g.adts.len(), insides);
        }
        if attrs.iter().any(|a| a.name == crate::parser::NEWTYPE_ATTR) {
            g.newtypes.insert(g.adts.len());
        }
        g.adts.push(AdtDef {
            name: name.clone(),
            params: generics.clone(),
            kind,
        });
    }

    // Pass 2: fill in fields and variants, and collect function signatures.
    for item in &program.items {
        match item {
            Item::Struct(s) => {
                let ptys = param_tys(types, s.generics.len());
                let mut fields: Vec<(String, Ty)> = Vec::new();
                for f in &s.fields {
                    if fields.iter().any(|(n, _)| n == &f.name) {
                        return Err(CompileError::new(
                            f.span,
                            format!("duplicate field '{}'", f.name),
                        ));
                    }
                    let ty = resolve_type(
                        types,
                        &g.adts,
                        &g.type_names,
                        &s.package,
                        &s.generics,
                        &s.effect_params,
                        &ptys,
                        &f.ty,
                    )?;
                    fields.push((f.name.clone(), ty));
                }
                let idx = g.type_names[&s.name];
                g.adts[idx].kind = AdtKind::Struct { fields };
                if let Some(c) = s.invariants.first() {
                    // Built only where the invariant is checked: in its
                    // package.
                    if s.public && !g.insides.get(&idx).is_some_and(|i| i.opaque) {
                        return Err(CompileError::new(
                            c.span,
                            format!(
                                "'{}' is public, so other packages build it, where its `where` clause is not checked; make it `pub opaque struct`, or not public",
                                s.name
                            ),
                        ));
                    }
                    let bare = s.name.rsplit([':', '.']).next().unwrap_or(&s.name);
                    let f = crate::ast::invariant_fn(bare);
                    let f = if s.package.is_empty() {
                        f
                    } else {
                        format!("{}:{f}", s.package)
                    };
                    g.invariants.insert(idx, f);
                }
            }
            Item::Enum(e) => {
                let ptys = param_tys(types, e.generics.len());
                let idx = g.type_names[&e.name];
                let mut variants = Vec::new();
                for (vi, v) in e.variants.iter().enumerate() {
                    if let Some((other, _)) = g.ctors.insert(v.name.clone(), (idx, vi)) {
                        let why = match other {
                            OPTION => " (it belongs to the built-in Option)",
                            RESULT => " (it belongs to the built-in Result)",
                            _ => "",
                        };
                        return Err(CompileError::new(
                            v.span,
                            format!("constructor '{}' is defined twice{why}", v.name),
                        ));
                    }
                    let fields = v
                        .fields
                        .iter()
                        .map(|(_, t)| {
                            resolve_type(
                                types,
                                &g.adts,
                                &g.type_names,
                                &e.package,
                                &e.generics,
                                &[],
                                &ptys,
                                t,
                            )
                        })
                        .collect::<Result<_, _>>()?;
                    variants.push(VariantDef {
                        name: v.name.clone(),
                        fields,
                        names: v.fields.iter().map(|(n, _)| n.clone()).collect(),
                    });
                }
                if variants.is_empty() {
                    return Err(CompileError::new(
                        e.span,
                        format!("enum '{}' has no variants", e.name),
                    ));
                }
                g.adts[idx].kind = AdtKind::Enum { variants };
            }
            Item::Fn(f) => {
                add_sig(&mut g, types, f)?;
            }
            Item::Impl(_) | Item::Capability(_) => {}
            Item::Trait(t) => {
                let ti = g.trait_names[&t.name];
                for f in &t.methods {
                    let fi = add_sig(&mut g, types, f)?;
                    let name = f.owner.as_ref().expect("a trait method").method.clone();
                    if g.traits[ti].methods.iter().any(|(m, _)| *m == name) {
                        return Err(CompileError::new(
                            f.span,
                            format!("method '{name}' is declared twice in trait '{}'", t.name),
                        ));
                    }
                    g.traits[ti].methods.push((name, fi));
                    g.sigs[fi].of_trait = Some(ti);
                }
            }
        }
    }
    link_impls(&mut g, types, program)?;
    Ok(g)
}

/// The program's declarations as `selfhost/typeck` prints them, one a line,
/// for `tests/selfhost.rs` to compare: each type, constructor, signature
/// and trait, then each type's methods and the traits it implements.
#[doc(hidden)]
pub fn declarations(program: &Program) -> Result<String, CompileError> {
    let yielded = crate::derive::yielded(program);
    let program = yielded.as_ref().map_or(program, |(p, _)| p);
    let mut types = Types::new();
    let g = declare(program, &mut types)?;
    let head = |h: &Head| match h {
        Head::Int => "Int".to_string(),
        Head::Float => "Float".to_string(),
        Head::Float32 => "Float32".to_string(),
        Head::Char => "Char".to_string(),
        Head::Bool => "Bool".to_string(),
        Head::Str => "String".to_string(),
        Head::Unit => "()".to_string(),
        Head::Adt(a) => g.adts[*a].name.clone(),
    };
    let mut out = Vec::new();
    for (i, a) in g.adts.iter().enumerate() {
        let shown = |ts: &[Ty]| -> Vec<String> {
            ts.iter()
                .map(|t| show(&types, &g.adts, &a.params, *t))
                .collect()
        };
        let kind = match &a.kind {
            AdtKind::Struct { fields } => {
                let fields: Vec<String> = fields
                    .iter()
                    .map(|(n, t)| format!("{n}: {}", shown(&[*t])[0]))
                    .collect();
                format!("struct {}", fields.join(", "))
            }
            AdtKind::Enum { variants } => {
                let variants: Vec<String> = variants
                    .iter()
                    .map(|v| format!("{}({})", v.name, shown(&v.fields).join(", ")))
                    .collect();
                format!("enum {}", variants.join(" | "))
            }
            AdtKind::Task => "task".to_string(),
            AdtKind::Chan => "chan".to_string(),
            AdtKind::Handle => "handle".to_string(),
            AdtKind::Array => "array".to_string(),
        };
        out.push(format!(
            "adt {i} {}[{}] {kind}",
            a.name,
            a.params.join(", ")
        ));
    }
    let mut ctors: Vec<String> = g
        .ctors
        .iter()
        .map(|(n, (a, v))| format!("ctor {n} {a} {v}"))
        .collect();
    ctors.sort();
    out.extend(ctors);
    for (i, sig) in g.sigs.iter().enumerate() {
        let d = sig.decl;
        let params: Vec<String> = sig
            .params
            .iter()
            .map(|t| show(&types, &g.adts, &d.generics, *t))
            .collect();
        let bounds: Vec<String> = sig
            .bounds
            .iter()
            .map(|b| {
                let names: Vec<String> = b
                    .iter()
                    .map(|t| show_trait(&types, &g.adts, &g.traits, &d.generics, t))
                    .collect();
                format!("[{}]", names.join(", "))
            })
            .collect();
        out.push(format!(
            "fn {i} {}[{}]({}) -> {} with [{}] bounds {}",
            d.name,
            d.generics.join(", "),
            params.join(", "),
            show(&types, &g.adts, &d.generics, sig.ret),
            sig.effects,
            bounds.join(" ")
        ));
    }
    for (i, t) in g.traits.iter().enumerate() {
        let methods: Vec<String> = t.methods.iter().map(|(m, f)| format!("{m}={f}")).collect();
        out.push(format!("trait {i} {} {}", t.shown(), methods.join(" ")));
    }
    let mut methods: Vec<String> = g
        .methods
        .iter()
        .flat_map(|((h, m), set)| {
            set.fns
                .iter()
                .map(move |f| format!("method {} {m} {f}", head(h)))
        })
        .collect();
    methods.sort();
    out.extend(methods);
    let mut impls: Vec<String> = g
        .impls
        .iter()
        .map(|i| {
            format!(
                "impl {} {} {}:{}",
                i.shown,
                head(&i.head),
                i.span.line,
                i.span.col
            )
        })
        .collect();
    impls.sort();
    out.extend(impls);
    Ok(out.join("\n") + "\n")
}

/// The error for an input of a `for` test whose type has no `Arbitrary`
/// (see `crate::lower_for_tests`, which calls `gen_input` for each).
fn for_input_error(callee: &str, ty: &str) -> Option<String> {
    let name = callee.strip_prefix(crate::PRELUDE_PREFIX);
    (name.unwrap_or(callee) == "gen_input").then(|| {
        format!(
            "a `for` test's inputs are made from their types, and {ty} does not implement 'Arbitrary', which says how; add `impl Arbitrary for {ty} {{ ... }}`"
        )
    })
}

/// The error for a value of type `n` that markup (SPEC §10.4) cannot hold,
/// where `callee` is what the parser read the markup's `${...}` into: it
/// speaks of the markup, which is what the program says.
fn markup_value_error(callee: &str, n: &str) -> Option<String> {
    match callee {
        "std/html.nodes" => Some(format!(
            "markup cannot show a value of type {n}: `${{...}}` in content is a String, an Int, an Html or an Array of Html"
        )),
        "std/html.attr_of" | "std/html.address_of" if n.starts_with("PII[") => Some(
            "an attribute does not take personal data: a PII is shown as text, or as the `value` of an element without a `name` (a form writes a named one into the URL); take the value out with `.expose()` if it is meant to be here"
                .to_string(),
        ),
        "std/html.on_typed" => Some(format!(
            "oninput takes a function of the input's text, a String or a PII[String], not of a {n}"
        )),
        "std/html.on_form" => Some(format!(
            "ayu:onform reads the form as a type that derives Json, and {n} does not"
        )),
        "std/html.attr_of" | "std/html.address_of" | "std/html.value_of" => Some(format!(
            "an attribute cannot be a value of type {n}: its `${{...}}` is a String, an Int, a Bool (present when true) or an Option[String] (absent when None)"
        )),
        "std/js.data" => Some(format!(
            "JavaScript cannot be given a {n}: it is given what derives Json, a js.Value or a function"
        )),
        "std/js.read_data" => Some(format!(
            "the function of `ayu:mount` reads a {n}, which does not derive Json: it runs again when what it reads has changed, which is told by its JSON"
        )),
        "std/html.keyed" => Some(format!(
            "a key cannot be a value of type {n}: `$for ... key k` takes a String or an Int"
        )),
        _ => None,
    }
}

/// Whether the build has tests, and the functions they mock with
/// `mock(f, ...)`, numbered in the order of the functions: found
/// before any function is checked, as each target's body becomes
/// [`mock_guard`]'s. What `mock` names that is no function to mock is
/// left out here, for its check to say so.
fn find_mocks(program: &Program, g: &Globals) -> (bool, HashMap<usize, u32>) {
    let mut found = std::collections::BTreeSet::new();
    let tests = program
        .items
        .iter()
        .any(|i| matches!(i, Item::Fn(f) if f.test.is_some() && !f.is_bench()));
    if !tests {
        return (false, HashMap::new());
    }
    for item in &program.items {
        let Item::Fn(f) = item else { continue };
        if f.prelude {
            continue;
        }
        let mut body = f.body.clone();
        body.walk_mut(&mut |e| {
            if let ExprKind::Call(name, args) = &e.kind
                && name == "mock"
                && g.find_fn(f, name).is_none()
                && let Some(fi) = args.first().and_then(|t| mock_target(g, f, t))
                && mockable(&g.sigs[fi]).is_ok()
            {
                found.insert(fi);
            }
        });
    }
    let slots = found.into_iter().enumerate().map(|(k, fi)| (fi, k as u32));
    (true, slots.collect())
}

/// The function `t` names where `user` writes `mock(t, ...)`: a function
/// (`send_mail`) or a type's (`Client.send`).
fn mock_target(g: &Globals, user: &FnDecl, t: &Expr) -> Option<usize> {
    match &t.kind {
        ExprKind::Var(n) => g.find_fn(user, n),
        ExprKind::Field(obj, name) => {
            let ExprKind::Ctor(ty, none) = &obj.kind else {
                return None;
            };
            if !none.is_empty() {
                return None;
            }
            let &a = find(&g.type_names, &user.package, ty)?;
            Some(g.methods.get(&(Head::Adt(a), name.clone()))?.pick())
        }
        _ => None,
    }
}

/// Whether a test may mock the function `sig`, or why not (SPEC §12.2).
fn mockable(sig: &FnSig) -> Result<(), &'static str> {
    let d = sig.decl;
    if d.prelude || d.package.starts_with("std/") || d.package == "std" {
        Err("is the standard library's, which a test does not mock")
    } else if !d.generics.is_empty() || !d.effect_params.is_empty() {
        Err("is generic, which a test does not mock")
    } else if sig.effects.is_empty() {
        Err(
            "needs no capability: a test runs what it does as it is, and mocks only what reaches outside the program",
        )
    } else if d.test.is_some() {
        Err("is a test")
    } else {
        Ok(())
    }
}

pub fn check(program: &Program, files: &[String]) -> Result<TProgram, CompileError> {
    check_versioned(program, files, Versions::default())
}

/// [`check`], for a program whose packages are written for the language
/// versions in `versions` (SPEC §13.7).
pub fn check_versioned(
    program: &Program,
    files: &[String],
    versions: Versions,
) -> Result<TProgram, CompileError> {
    check_but(program, files, versions, &Passed::default())
}

/// [`check_versioned`] without the bodies of the functions in `passed` (a
/// function's place, and its name): those whose last check passed and can
/// be this one's (`crate::checked`). Their declarations are checked like
/// any other's, and so is each generic function they use, by itself. The
/// program this gives lacks them: it is for reporting what the check found,
/// not for generating code. Where a test mocks a function, every body is
/// checked: a mock changes how the functions that reach it are compiled.
pub fn check_but(
    program: &Program,
    files: &[String],
    versions: Versions,
    passed: &Passed,
) -> Result<TProgram, CompileError> {
    let made_before = passed.made;
    let made_now = &passed.now;
    let passed = &passed.fns;
    // A function the program writes in place of one a `derives` would.
    let yielded = crate::derive::yielded(program);
    let (program, gave_way) = match &yielded {
        Some((p, other_types)) => (p, other_types.clone()),
        None => (program, Vec::new()),
    };
    let mut types = Types::new();
    let mut sites = Sites::default();
    let mut holes = Vec::new();
    personal::check_pii_free_name(program)?;
    let mut g = declare(program, &mut types)?;
    g.files = files.to_vec();
    g.versions = versions;
    (g.mocking, g.mocks) = find_mocks(program, &g);
    check_health(&g, &mut types)?;
    check_newtypes(program, &g, &mut types)?;
    personal::check_pii_free_impls(&g)?;

    // Check generic functions once with abstract type parameters, so errors are
    // reported even for functions that are never instantiated.
    let mut decided = Decided::new();
    for (i, sig) in g.sigs.iter().enumerate() {
        // A trait's method without a body has nothing to check.
        if !sig.decl.generics.is_empty() && !sig.decl.owner.as_ref().is_some_and(|o| o.required) {
            let args = param_tys(&mut types, sig.decl.generics.len());
            FnChecker::new(
                &g,
                &mut types,
                &mut sites,
                &mut holes,
                &mut decided,
                i,
                args,
                false,
            )
            .check()?;
        }
    }

    // Instantiate: start from the non-generic functions and follow calls.
    let mut instances: HashMap<Instance, usize> = HashMap::new();
    let mut queue: Vec<Instance> = Vec::new();
    let place = |d: &FnDecl| (d.span.file, d.span.line, d.span.col);
    // How many of the program's functions are at a place: code the compiler
    // writes for a function has that function's place, and is not the one
    // that passed. (The prelude's have their lines in a file of no number.)
    let mut at_place: HashMap<(u32, usize, usize), u32> = HashMap::new();
    let skipping = !passed.is_empty() && g.mocks.is_empty();
    // Whether `d` is the function written with `name`: a package's function
    // is `path:name` by now, and a method has its own name in its owner.
    let named = |d: &FnDecl, name: &str| {
        d.name == name
            || d.name
                .strip_suffix(name)
                .is_some_and(|p| p.ends_with([':', '.']))
            || d.owner.as_ref().is_some_and(|o| o.method == name)
    };
    if skipping {
        for sig in g.sigs.iter().filter(|s| !s.decl.prelude) {
            *at_place.entry(place(sig.decl)).or_default() += 1;
        }
    }
    let mut left_out: HashSet<usize> = HashSet::new();
    for (i, sig) in g.sigs.iter().enumerate() {
        if skipping
            && !sig.decl.prelude
            && sig.decl.generics.is_empty()
            && sig.decl.test.is_none()
            && sig.decl.case_of.is_none()
            && at_place.get(&place(sig.decl)) == Some(&1)
            && passed
                .get(&place(sig.decl))
                .is_some_and(|name| named(sig.decl, name))
        {
            left_out.insert(i);
            continue;
        }
        // Prelude functions are instantiated only when called.
        if sig.decl.generics.is_empty() && !sig.decl.prelude {
            instances.insert((i, Vec::new()), queue.len());
            queue.push((i, Vec::new()));
        }
    }
    // Instances added on demand (generic and prelude functions), as opposed
    // to the program's own functions, however many there are.
    provenance::check_template_impls(&g)?;
    let roots = queue.len();
    if !left_out.is_empty() && std::env::var_os("AYU_TIMINGS").is_some() {
        eprintln!(
            "timing: {} bodies left out, {roots} checked",
            left_out.len()
        );
    }
    let mut funcs = Vec::new();
    let mut all_closures: Vec<TFunc> = Vec::new();
    while funcs.len() < queue.len() {
        let (fi, args) = queue[funcs.len()].clone();
        let checker = FnChecker::new(
            &g,
            &mut types,
            &mut sites,
            &mut holes,
            &mut decided,
            fi,
            args.clone(),
            true,
        );
        let (mut func, mut closures, pending) = checker.check()?;
        let mut targets = Vec::with_capacity(pending.len());
        for key in pending {
            // A call of a function that is left out: of [`PASSED`], which is
            // given a place below.
            if key.1.is_empty() && left_out.contains(&key.0) {
                targets.push(PASSED);
                continue;
            }
            let next = queue.len();
            let idx = *instances.entry(key.clone()).or_insert_with(|| {
                queue.push(key);
                next
            });
            grows_too_much(
                &types,
                queue.len() - roots + if left_out.is_empty() { 0 } else { made_before },
                &queue[idx].1,
                g.sigs[fi].decl.span,
            )?;
            targets.push(idx);
        }
        // Closure numbers become indices into `all_closures` here, and into
        // `funcs` once every instance is known.
        let base = all_closures.len();
        patch_calls(&mut func.body, &targets);
        shift_closures(&mut func.body, base);
        for c in func
            .requires
            .iter_mut()
            .chain(func.ensures.iter_mut())
            .chain(func.same.iter_mut())
            .map(|(_, c)| c)
            .chain(func.trusted.iter_mut())
        {
            patch_calls(c, &targets);
            shift_closures(c, base);
        }
        for c in &mut closures {
            patch_calls(&mut c.body, &targets);
            shift_closures(&mut c.body, base);
        }
        all_closures.extend(closures);
        if !args.is_empty() && g.mocks.contains_key(&fi) && g.sigs[fi].decl.generics.is_empty() {
            func.name += " (real)";
        } else if !args.is_empty() {
            let shown: Vec<String> = args
                .iter()
                .map(|a| show(&types, &g.adts, &[], *a))
                .collect();
            func.name = format!("{}[{}]", func.name, shown.join(", "));
        }
        func.name += &g.impl_note(fi);
        funcs.push(func);
    }

    // Closure bodies follow the function instances.
    let n = funcs.len();
    funcs.extend(all_closures);
    for f in &mut funcs {
        shift_closures(&mut f.body, n);
        for c in f
            .requires
            .iter_mut()
            .chain(f.ensures.iter_mut())
            .chain(f.same.iter_mut())
            .map(|(_, c)| c)
            .chain(f.trusted.iter_mut())
        {
            shift_closures(c, n);
        }
    }
    made_now.set(queue.len() - roots);
    // One function stands for all those left out, where a call names one:
    // the program is not one to run, and no check follows such a call. It
    // is no function of the program's: it has no body, contract or name
    // that a later pass could find or report.
    if !left_out.is_empty()
        && let Some(first) = funcs.first()
    {
        let mut stand_in = first.clone();
        stand_in.name = "(passed)".to_string();
        stand_in.body = unit_expr(stand_in.body.span);
        stand_in.requires.clear();
        stand_in.ensures.clear();
        stand_in.trusted.clear();
        stand_in.same.clear();
        stand_in.export = false;
        stand_in.ready = false;
        stand_in.method = false;
        stand_in.prelude = true;
        let at = funcs.len();
        funcs.push(stand_in);
        for f in &mut funcs {
            name_passed(&mut f.body, at);
            for c in f
                .requires
                .iter_mut()
                .chain(f.ensures.iter_mut())
                .chain(f.same.iter_mut())
                .map(|(_, c)| c)
                .chain(f.trusted.iter_mut())
            {
                name_passed(c, at);
            }
        }
    }

    provenance::prune_companions(&mut funcs);
    let provenance = provenance::prov(&g, &mut types).map(|p| p.steps);
    // What a typed hole may call (`src/holes.rs`): the program's functions and
    // the methods of its impls. Not the prelude's (SPEC §4), not a trait's own
    // declarations (`Eq.eq`, generic over `Self`: the impls are listed), and not
    // `from_template` and its kin, which only a template literal calls, nor
    // `?with_f`, which `x.with(f: ...)` does: a program cannot write its name.
    let only_by_a_literal = |sig: &FnSig| {
        sig.decl.owner.as_ref().is_some_and(|o| {
            o.trait_name.as_ref().is_some_and(|(t, _)| t == "Template")
                && o.method.starts_with("from_template")
        })
    };
    let unwritable = |sig: &FnSig| {
        let owner = sig.decl.owner.as_ref();
        owner.is_some_and(|o| o.method.starts_with('?'))
    };
    let signatures = g
        .sigs
        .iter()
        .enumerate()
        .filter(|(_, sig)| {
            !sig.decl.prelude
                && sig.of_trait.is_none()
                && !only_by_a_literal(sig)
                && !unwritable(sig)
        })
        .map(|(i, sig)| SigInfo {
            name: g.fn_name(i),
            signature: signature_text(&types, &g.adts, &g.traits, sig),
            effects: sig.effects,
            hidden: methods::hidden_to(sig.decl),
        })
        .collect();
    let builtin_methods = methods::RECEIVERS
        .iter()
        .map(|&on| (on, methods::method_list(&g, &types, on)))
        .filter(|(_, ms)| !ms.is_empty())
        .collect();
    let renamed = format!("{}List", crate::PRELUDE_PREFIX);
    let list_adt = g
        .adts
        .iter()
        .position(|a| a.name == renamed)
        .or_else(|| g.adts.iter().position(|a| a.name == "List"))
        .filter(|_| {
            g.sigs
                .iter()
                .any(|sig| sig.decl.prelude && sig.decl.name.starts_with("list_"))
        });
    let adt_methods: Vec<(usize, MethodInfo)> = g
        .sigs
        .iter()
        .filter(|sig| sig.of_trait.is_none())
        .filter_map(|sig| {
            let owner = sig.decl.owner.as_ref().filter(|o| o.has_self)?;
            let TyKind::Adt(a, _) = types.kind(*sig.params.first()?) else {
                return None;
            };
            // `?with_f` is `with(f: ...)`; those of a type are made one below.
            let field = owner.method.strip_prefix("?with_");
            let name = if field.is_some() {
                "with"
            } else {
                &owner.method
            };
            let params: Vec<String> = sig
                .decl
                .params
                .iter()
                .skip(1)
                .map(|p| {
                    if p.labelled || field.is_some() {
                        format!("{}: ...", p.name)
                    } else {
                        p.name.clone()
                    }
                })
                .collect();
            Some((
                *a,
                MethodInfo {
                    name: name.to_string(),
                    call: format!("{name}({})", params.join(", ")),
                    signature: Some(method_text(&types, &g.adts, &g.traits, sig, name)),
                    effects: sig.effects,
                    hidden: methods::hidden_to(sig.decl),
                },
            ))
        })
        .collect();
    let adt_methods = one_with(adt_methods);
    let method_prefix = |name: &str| {
        methods::RECEIVERS
            .iter()
            .filter_map(|r| r.prefix())
            .any(|p| {
                name.strip_prefix(p)
                    .is_some_and(|rest| rest.starts_with('_'))
            })
    };
    let prelude_functions = g
        .sigs
        .iter()
        .enumerate()
        .filter(|(_, sig)| {
            sig.decl.prelude
                && sig.decl.public
                && sig.decl.owner.is_none()
                && !method_prefix(&sig.decl.name)
        })
        .map(|(i, sig)| SigInfo {
            name: g.fn_name(i),
            signature: signature_text(&types, &g.adts, &g.traits, sig),
            effects: sig.effects,
            hidden: methods::hidden_to(sig.decl),
        })
        .collect();
    erase_newtypes(&g.newtypes, &mut types, &mut g.adts, &mut funcs);
    let mut fields = std::mem::take(&mut sites.fields);
    fields.sort_by_key(|f| (f.at.file, f.at.line, f.at.col, f.adt, f.field));
    fields.dedup();
    Ok(TProgram {
        js_uses: Default::default(),
        types,
        adts: g.adts,
        funcs,
        sites: sites.list,
        holes,
        signatures,
        provenance,
        regions: false,
        versions: g.versions,
        fields,
        builtin_methods,
        list_adt,
        adt_methods,
        prelude_functions,
        proved_bounds: Default::default(),
        gave_way,
        mocks: g.mocks.len() as u32,
    })
}

/// A newtype may not contain itself (`newtype N = Option[N]`): once each
/// newtype is the type it wraps, that type would have no end. An enum can
/// (`enum N { N(Option[N]) }`), since it stays on the heap.
fn check_newtypes(program: &Program, g: &Globals, types: &mut Types) -> Result<(), CompileError> {
    let base = |adt: usize| match &g.adts[adt].kind {
        AdtKind::Enum { variants } => variants[0].fields[0],
        _ => unreachable!("a newtype is an enum of one constructor"),
    };
    fn contains(
        types: &mut Types,
        base: &dyn Fn(usize) -> Ty,
        newtypes: &HashSet<usize>,
        ty: Ty,
        target: usize,
        path: &mut Vec<usize>,
    ) -> bool {
        match types.kind(ty).clone() {
            TyKind::Adt(a, xs) => {
                if a == target {
                    return true;
                }
                // Another newtype is what it wraps, with its arguments in
                // their places (`newtype P[T] = Int` drops them); one met
                // again on the way is reported for itself.
                if newtypes.contains(&a) {
                    if path.contains(&a) {
                        return false;
                    }
                    path.push(a);
                    let inner = types.subst(base(a), &xs);
                    let found = contains(types, base, newtypes, inner, target, path);
                    path.pop();
                    return found;
                }
                xs.iter()
                    .any(|x| contains(types, base, newtypes, *x, target, path))
            }
            TyKind::Fn(ps, r, _) => ps
                .iter()
                .chain([&r])
                .any(|x| contains(types, base, newtypes, *x, target, path)),
            _ => false,
        }
    }
    for item in &program.items {
        let Item::Enum(e) = item else { continue };
        if !e
            .attrs
            .iter()
            .any(|a| a.name == crate::parser::NEWTYPE_ATTR)
        {
            continue;
        }
        let adt = g.type_names[&e.name];
        if contains(types, &base, &g.newtypes, base(adt), adt, &mut vec![adt]) {
            let wraps = show(types, &g.adts, &e.generics, base(adt));
            let params = if e.generics.is_empty() {
                String::new()
            } else {
                format!("[{}]", e.generics.join(", "))
            };
            return Err(CompileError::new(
                e.span,
                format!(
                    "newtype '{0}' contains itself: as the {wraps} it wraps, it would have no end; make it an enum, `enum {0}{params} {{ {0}({wraps}) }}`",
                    e.name
                ),
            ));
        }
    }
    Ok(())
}

/// Turns every newtype into the type it wraps once the program is checked,
/// so that `UserId(5)` is `5` at run time (SPEC §4): its constructor is the
/// value it is given, `id.0` and a pattern `UserId(p)` read the value
/// itself, and a `List[UserId]` is a `List[Int]`. The checker has already
/// told the types apart and picked each call's function, so nothing after
/// it needs them; hole reports and signatures keep the names.
fn erase_newtypes(
    newtypes: &HashSet<usize>,
    types: &mut Types,
    adts: &mut [AdtDef],
    funcs: &mut [TFunc],
) {
    if newtypes.is_empty() {
        return;
    }
    let base = newtypes
        .iter()
        .map(|&a| match &adts[a].kind {
            AdtKind::Enum { variants } => (a, variants[0].fields[0]),
            _ => unreachable!("a newtype is an enum of one constructor"),
        })
        .collect();
    let mut er = Eraser {
        base,
        types,
        memo: HashMap::new(),
    };
    for adt in adts.iter_mut() {
        match &mut adt.kind {
            AdtKind::Struct { fields } => fields.iter_mut().for_each(|(_, t)| *t = er.ty(*t)),
            AdtKind::Enum { variants } => {
                for v in variants {
                    v.fields.iter_mut().for_each(|t| *t = er.ty(*t));
                }
            }
            AdtKind::Task | AdtKind::Chan | AdtKind::Handle | AdtKind::Array => {}
        }
    }
    for f in funcs {
        f.params.iter_mut().for_each(|t| *t = er.ty(*t));
        f.locals.iter_mut().for_each(|t| *t = er.ty(*t));
        f.ret = er.ty(f.ret);
        er.expr(&mut f.body);
        for (_, c) in f
            .requires
            .iter_mut()
            .chain(f.ensures.iter_mut())
            .chain(f.same.iter_mut())
        {
            er.expr(c);
        }
        f.trusted.iter_mut().for_each(|c| er.expr(c));
        for t in &mut f.templates {
            t.holes.iter_mut().for_each(|h| *h = er.ty(*h));
            t.ty = er.ty(t.ty);
            t.part = er.ty(t.part);
        }
    }
}

struct Eraser<'a> {
    /// Each newtype's ADT, and the type it wraps.
    base: HashMap<usize, Ty>,
    types: &'a mut Types,
    memo: HashMap<Ty, Ty>,
}

impl Eraser<'_> {
    fn ty(&mut self, t: Ty) -> Ty {
        if let Some(&e) = self.memo.get(&t) {
            return e;
        }
        let e = match self.types.kind(t).clone() {
            TyKind::Adt(a, xs) if self.base.contains_key(&a) => {
                let base = self.types.subst(self.base[&a], &xs);
                self.ty(base)
            }
            TyKind::Adt(a, xs) => {
                let xs = xs.iter().map(|x| self.ty(*x)).collect();
                self.types.intern(TyKind::Adt(a, xs))
            }
            TyKind::Fn(ps, r, fx) => {
                let ps = ps.iter().map(|x| self.ty(*x)).collect();
                let r = self.ty(r);
                self.types.intern(TyKind::Fn(ps, r, fx))
            }
            _ => t,
        };
        self.memo.insert(t, e);
        e
    }

    fn is_newtype(&self, t: Ty) -> bool {
        matches!(self.types.kind(t), TyKind::Adt(a, _) if self.base.contains_key(a))
    }

    fn expr(&mut self, e: &mut TExpr) {
        // The constructor, and a read of what it holds, are the value itself.
        loop {
            let inner = match &mut e.kind {
                TExprKind::Alloc { fields, .. } if self.is_newtype(e.ty) => fields.pop(),
                TExprKind::Load { obj, .. } if self.is_newtype(obj.ty) => {
                    Some(std::mem::replace(&mut **obj, unit_expr(e.span)))
                }
                _ => None,
            };
            match inner {
                Some(x) => *e = x,
                None => break,
            }
        }
        if let TExprKind::Match { scrut, arms, .. } = &mut e.kind {
            let ty = scrut.ty;
            for arm in arms.iter_mut() {
                self.pat(&mut arm.pat, ty);
            }
        }
        for_each_child(e, &mut |c| self.expr(c));
        e.ty = self.ty(e.ty);
    }

    /// `p` matches a value of type `ty`, as the checker saw it.
    fn pat(&mut self, p: &mut TPat, ty: Ty) {
        let TPat::Ctor { fields, .. } = p else {
            return;
        };
        if self.is_newtype(ty) {
            let (sub, inner) = fields.pop().expect("a newtype's constructor has one field");
            *p = sub;
            return self.pat(p, inner);
        }
        for (sub, t) in fields.iter_mut() {
            self.pat(sub, *t);
            *t = self.ty(*t);
        }
    }
}

fn unit_expr(span: Span) -> TExpr {
    TExpr {
        kind: TExprKind::Unit,
        ty: Types::UNIT,
        span,
    }
}

/// The rules of `@health(ready)` (SPEC §12.9): one function of the main
/// package, `fn() -> Result[(), String]`, with any capabilities, which the
/// host calls for `/readyz`.
fn check_health(g: &Globals, types: &mut Types) -> Result<(), CompileError> {
    let want = types.intern(TyKind::Adt(RESULT, vec![Types::UNIT, Types::STRING]));
    let mut first: Option<&FnDecl> = None;
    for sig in &g.sigs {
        let d = sig.decl;
        let Some(attr) = d.attrs.iter().find(|a| a.name == "health") else {
            continue;
        };
        let fail = |msg: String| Err(CompileError::new(attr.span, msg));
        if d.owner.is_some() || !d.package.is_empty() || d.test.is_some() {
            return fail(
                "`@health(ready)` goes before a function of the program's main package, not a method or a package's function".into(),
            );
        }
        if !d.generics.is_empty() || !d.params.is_empty() || sig.ret != want {
            return fail(format!(
                "the readiness check '{}' must be `fn {}() -> Result[(), String]`: the host calls it with no arguments, and `Err` says why the program is not ready",
                d.name, d.name
            ));
        }
        if let Some(f) = first {
            return fail(format!(
                "a program has one readiness check, and '{}' is one already",
                f.name
            ));
        }
        first = Some(d);
    }
    Ok(())
}

fn signature_text(types: &Types, adts: &[AdtDef], traits: &[TraitDef], sig: &FnSig) -> String {
    written(types, adts, traits, sig, None)
}

/// A prelude function's signature as the method `name` it is: `fn
/// split(self, sep: String) -> Array[String]`.
fn method_text(
    types: &Types,
    adts: &[AdtDef],
    traits: &[TraitDef],
    sig: &FnSig,
    name: &str,
) -> String {
    written(types, adts, traits, sig, Some(name))
}

/// The methods of types with the `with` of each field of a type (`with(a:
/// ...)`, as `call` says) made one that takes them all, as it is written:
/// `fn with(self, a: Int, b: Int) -> S`.
fn one_with(methods: Vec<(usize, MethodInfo)>) -> Vec<(usize, MethodInfo)> {
    let of_a_field = |m: &MethodInfo| m.name == "with" && m.call.ends_with(": ...)");
    let mut out: Vec<(usize, MethodInfo)> = Vec::new();
    for (adt, m) in methods {
        let first = out
            .iter_mut()
            .find(|(of, first)| *of == adt && of_a_field(first) && of_a_field(&m));
        let Some((_, first)) = first else {
            out.push((adt, m));
            continue;
        };
        first.call.pop();
        first.call += &format!(", {}", &m.call["with(".len()..]);
        // What is between `self, ` and the result, put before the result.
        if let (Some(all), Some(one)) = (&mut first.signature, &m.signature)
            && let (Some(end), Some(to)) = (all.rfind(") -> "), one.rfind(") -> "))
            && let Some(from) = one.find("(self, ")
        {
            all.insert_str(end, &format!(", {}", &one[from + "(self, ".len()..to]));
        }
    }
    out
}

/// A signature as written, or, given a method's name, as that method's,
/// whose first parameter is `self`.
fn written(
    types: &Types,
    adts: &[AdtDef],
    traits: &[TraitDef],
    sig: &FnSig,
    method: Option<&str>,
) -> String {
    let d = sig.decl;
    let generics = if d.generics.is_empty() {
        String::new()
    } else {
        // Each type parameter with its bounds: `[H: Hole[Part] + Show, P]`.
        let params: Vec<String> = d
            .generics
            .iter()
            .zip(&sig.bounds)
            .map(|(name, bounds)| {
                if bounds.is_empty() {
                    return name.clone();
                }
                let shown: Vec<String> = bounds
                    .iter()
                    .map(|b| show_trait(types, adts, traits, &d.generics, b))
                    .collect();
                format!("{name}: {}", shown.join(" + "))
            })
            .collect();
        format!("[{}]", params.join(", "))
    };
    let params: Vec<String> = d
        .params
        .iter()
        .zip(&sig.params)
        .enumerate()
        .map(|(i, (p, t))| {
            if i == 0 && method.is_some() {
                "self".to_string()
            } else {
                let given = if p.given { "given " } else { "" };
                let name = crate::given::name_of(p);
                format!("{given}{name}: {}", show(types, adts, &d.generics, *t))
            }
        })
        .collect();
    let params = with_star(&d.params, params);
    let name = method.unwrap_or(&d.name);
    let mut text = format!("fn {name}{generics}({})", params.join(", "));
    if sig.ret != Types::UNIT {
        text += &format!(" -> {}", show(types, adts, &d.generics, sig.ret));
    }
    if !sig.effects.is_empty() {
        text += &format!(" with {}", sig.effects);
    }
    // A method's clauses name its first parameter, which it writes `self`.
    let contracts = if method.is_some() {
        &[][..]
    } else {
        &d.contracts[..]
    };
    for c in contracts {
        let kw = match c.kind {
            ContractKind::Requires => "requires",
            ContractKind::Ensures => "ensures",
            ContractKind::Invariant => "invariant",
            ContractKind::Decreases => "decreases",
            ContractKind::Same => "same as",
            ContractKind::Cost => "cost",
        };
        text += &format!(" {kw} {}", c.text);
    }
    text
}

/// The parameters of a signature as shown, `shown`, with the `*` before the
/// first labelled one, as they are declared: `other: Decimal, *, scale: Int`.
pub fn with_star(params: &[Param], mut shown: Vec<String>) -> Vec<String> {
    if let Some(i) = params.iter().position(|p| p.labelled) {
        shown.insert(i, "*".to_string());
    }
    shown
}

/// Adds `by` to the function index of every closure made in `e`.
fn shift_closures(e: &mut TExpr, by: usize) {
    if let TExprKind::MakeClosure { func, .. } = &mut e.kind {
        *func += by;
    }
    for_each_child(e, &mut |c| shift_closures(c, by));
}

/// In a call, a function whose body is left out ([`check_but`]), until the
/// one that stands for them all has its place.
const PASSED: usize = usize::MAX;

/// Makes the calls of [`PASSED`] in `e` calls of the function at `at`.
fn name_passed(e: &mut TExpr, at: usize) {
    for_each_child(e, &mut |c| name_passed(c, at));
    if let TExprKind::Call(Callee::Func(f), _)
    | TExprKind::Spawn {
        callee: Callee::Func(f),
        ..
    } = &mut e.kind
        && *f == PASSED
    {
        *f = at;
    }
}

fn patch_calls(e: &mut TExpr, targets: &[usize]) {
    for_each_child(e, &mut |c| patch_calls(c, targets));
    if let TExprKind::Call(callee @ Callee::Pending(_), _)
    | TExprKind::Spawn {
        callee: callee @ Callee::Pending(_),
        ..
    } = &mut e.kind
    {
        let Callee::Pending(slot) = *callee else {
            unreachable!()
        };
        *callee = Callee::Func(targets[slot]);
    }
}

/// Calls `f` on every direct sub-expression of `e` (including match arms).
pub fn for_each_child(e: &mut TExpr, f: &mut dyn FnMut(&mut TExpr)) {
    match &mut e.kind {
        TExprKind::Int(_)
        | TExprKind::Float(_)
        | TExprKind::Char(_)
        | TExprKind::Bool(_)
        | TExprKind::Str(_)
        | TExprKind::Unit
        | TExprKind::Local(_)
        | TExprKind::Move(_)
        | TExprKind::Break
        | TExprKind::Continue
        | TExprKind::Cancelled(_)
        | TExprKind::DebugOutput
        | TExprKind::Mutant(_)
        | TExprKind::HashSeed
        | TExprKind::LogLevel
        | TExprKind::TzData
        | TExprKind::CaseValue
        | TExprKind::Unreachable
        | TExprKind::Hole(_) => {}
        TExprKind::SetLocal(_, x)
        | TExprKind::Unary(_, x)
        | TExprKind::Load { obj: x, .. }
        | TExprKind::ToStr(x)
        | TExprKind::StrLen(x)
        | TExprKind::TaskSettle(x)
        | TExprKind::TaskFailure(x) => f(x),
        TExprKind::Binary(_, l, r) | TExprKind::While(l, r) => {
            f(l);
            f(r);
        }
        TExprKind::Call(_, xs)
        | TExprKind::Bench(_, xs)
        | TExprKind::Mock(_, xs)
        | TExprKind::Alloc { fields: xs, .. }
        | TExprKind::List { items: xs, .. }
        | TExprKind::StrOp(_, xs)
        | TExprKind::ArrayOp(_, xs, _)
        | TExprKind::Num(_, xs) => xs.iter_mut().for_each(f),
        TExprKind::Block(xs, tail) => {
            xs.iter_mut().for_each(&mut *f);
            if let Some(t) = tail {
                f(t);
            }
        }
        TExprKind::If(c, t, e) => {
            f(c);
            f(t);
            if let Some(e) = e {
                f(e);
            }
        }
        TExprKind::Match { scrut, arms, .. } => {
            f(scrut);
            for a in arms {
                if let Some(g) = &mut a.guard {
                    f(g);
                }
                f(&mut a.body);
            }
        }
        TExprKind::Return(v) | TExprKind::CaseRun { value: v, .. } => {
            if let Some(v) = v {
                f(v);
            }
        }
        TExprKind::Assert { cond, values, .. } => {
            f(cond);
            values.iter_mut().for_each(f);
        }
        TExprKind::Spawn { args, .. } => args.iter_mut().for_each(f),
        TExprKind::Join { task, cancel, .. } => {
            f(task);
            if let Some(c) = cancel {
                f(&mut c.err);
            }
        }
        TExprKind::Cancel { task, .. } => f(task),
        TExprKind::School { body, deadline, .. } => {
            if let Some(d) = deadline {
                f(&mut d.at);
            }
            f(body);
        }
        TExprKind::ChanNew { capacity, .. } => f(capacity),
        TExprKind::Send {
            chan,
            value,
            cancel,
            ..
        } => {
            f(chan);
            f(value);
            f(&mut cancel.err);
        }
        TExprKind::Recv { chan, cancel, .. } => {
            f(chan);
            f(&mut cancel.err);
        }
        TExprKind::Close { chan, .. } => f(chan),
        TExprKind::ForChan { chan, body, .. } => {
            f(chan);
            f(body);
        }
        TExprKind::Select {
            arms,
            default,
            cancelled,
            ..
        } => {
            for a in arms.iter_mut() {
                f(&mut a.chan);
                f(&mut a.body);
            }
            if let Some(d) = cancelled {
                f(d);
            }
            if let Some(d) = default {
                f(d);
            }
        }
        TExprKind::MakeClosure { captures, .. } => captures.iter_mut().for_each(f),
        TExprKind::CallClosure { callee, args, .. } => {
            f(callee);
            args.iter_mut().for_each(f);
        }
    }
}

/// Like [`for_each_child`], but read-only. Calls `f` on every direct sub-expression of `e` (including match arms).
pub fn for_each_child_ref<'a>(e: &'a TExpr, f: &mut dyn FnMut(&'a TExpr)) {
    match &e.kind {
        TExprKind::Int(_)
        | TExprKind::Float(_)
        | TExprKind::Char(_)
        | TExprKind::Bool(_)
        | TExprKind::Str(_)
        | TExprKind::Unit
        | TExprKind::Local(_)
        | TExprKind::Move(_)
        | TExprKind::Break
        | TExprKind::Continue
        | TExprKind::Cancelled(_)
        | TExprKind::DebugOutput
        | TExprKind::Mutant(_)
        | TExprKind::HashSeed
        | TExprKind::LogLevel
        | TExprKind::TzData
        | TExprKind::CaseValue
        | TExprKind::Unreachable
        | TExprKind::Hole(_) => {}
        TExprKind::SetLocal(_, x)
        | TExprKind::Unary(_, x)
        | TExprKind::Load { obj: x, .. }
        | TExprKind::ToStr(x)
        | TExprKind::StrLen(x)
        | TExprKind::TaskSettle(x)
        | TExprKind::TaskFailure(x) => f(x),
        TExprKind::Binary(_, l, r) | TExprKind::While(l, r) => {
            f(l);
            f(r);
        }
        TExprKind::Call(_, xs)
        | TExprKind::Bench(_, xs)
        | TExprKind::Mock(_, xs)
        | TExprKind::Alloc { fields: xs, .. }
        | TExprKind::List { items: xs, .. }
        | TExprKind::StrOp(_, xs)
        | TExprKind::ArrayOp(_, xs, _)
        | TExprKind::Num(_, xs) => xs.iter().for_each(f),
        TExprKind::Block(xs, tail) => {
            xs.iter().for_each(&mut *f);
            if let Some(t) = tail {
                f(t);
            }
        }
        TExprKind::If(c, t, e) => {
            f(c);
            f(t);
            if let Some(e) = e {
                f(e);
            }
        }
        TExprKind::Match { scrut, arms, .. } => {
            f(scrut);
            for a in arms {
                if let Some(g) = &a.guard {
                    f(g);
                }
                f(&a.body);
            }
        }
        TExprKind::Return(v) | TExprKind::CaseRun { value: v, .. } => {
            if let Some(v) = v {
                f(v);
            }
        }
        TExprKind::Assert { cond, values, .. } => {
            f(cond);
            values.iter().for_each(f);
        }
        TExprKind::Spawn { args, .. } => args.iter().for_each(f),
        TExprKind::Join { task, cancel, .. } => {
            f(task);
            if let Some(c) = cancel {
                f(&c.err);
            }
        }
        TExprKind::Cancel { task, .. } => f(task),
        TExprKind::School { body, deadline, .. } => {
            if let Some(d) = deadline {
                f(&d.at);
            }
            f(body);
        }
        TExprKind::ChanNew { capacity, .. } => f(capacity),
        TExprKind::Send {
            chan,
            value,
            cancel,
            ..
        } => {
            f(chan);
            f(value);
            f(&cancel.err);
        }
        TExprKind::Recv { chan, cancel, .. } => {
            f(chan);
            f(&cancel.err);
        }
        TExprKind::Close { chan, .. } => f(chan),
        TExprKind::ForChan { chan, body, .. } => {
            f(chan);
            f(body);
        }
        TExprKind::Select {
            arms,
            default,
            cancelled,
            ..
        } => {
            for a in arms {
                f(&a.chan);
                f(&a.body);
            }
            if let Some(d) = cancelled {
                f(d);
            }
            if let Some(d) = default {
                f(d);
            }
        }
        TExprKind::MakeClosure { captures, .. } => captures.iter().for_each(f),
        TExprKind::CallClosure { callee, args, .. } => {
            f(callee);
            args.iter().for_each(f);
        }
    }
}

// ------------------------------------------------------- function checker

#[derive(Clone)]
struct LocalVar {
    index: u32,
    ty: Ty,
    mutable: bool,
}

/// The locals of one function body: the function itself, or a closure in it.
/// Closures are checked by the enclosing function's checker, so that they share
/// its inference variables, but each has its own frame of locals.
#[derive(Default)]
struct Frame {
    scopes: Vec<HashMap<String, LocalVar>>,
    local_types: Vec<Ty>,
    /// Name (None for compiler temporaries) and declaration site of each local,
    /// for "cannot infer" errors.
    local_info: Vec<(Option<String>, Span)>,
    /// Which locals are `var`s.
    local_mutable: Vec<bool>,
    ret: Ty,
    /// How many `school` blocks enclose the expression being checked.
    school_depth: usize,
    /// The loops enclosing it, innermost last: the `school_depth` at each.
    loops: Vec<usize>,
    /// Set for closures.
    closure: Option<ClosureCx>,
    /// The companion of each variable an `Err(e)` pattern binds: the local
    /// that holds the error's provenance (see [`provenance`]).
    companions: HashMap<u32, u32>,
    /// What the body asks of the server while an event runs
    /// (std/browser's `fetch`, and the functions that call it). Each must
    /// come back to the body's own type, where the answer finds its way back
    /// (see `FnChecker::sends_checked`).
    sends: Vec<Send>,
}

/// A call that asks, or may ask, the server while an event runs.
struct Send {
    /// The type its answer comes back to.
    to: Ty,
    span: Span,
    name: String,
    /// Whether what asks is a function that the call is given, and may call
    /// for many.
    given: bool,
    /// Whether it asks for certain: it is std/browser's own.
    sure: bool,
    /// What the function takes: one that takes a `to` is an operation, which
    /// may ask, and one that only gives an `Int` reads something.
    takes: Vec<Ty>,
}

#[derive(Default)]
struct ClosureCx {
    /// The capabilities of the closure's type, when its header writes them
    /// or it was checked against a type; otherwise its type gets the ones
    /// its body uses.
    allowed: Option<Effects>,
    /// Whether `allowed` is what the header writes (`fn(x: Int) with Clock`).
    written: bool,
    used: Effects,
    /// Captured variables: (local in the enclosing frame, local in this one).
    captures: Vec<(u32, u32, Ty)>,
}

impl Frame {
    /// Adds a capture of the enclosing frame's variable `v`.
    fn capture(&mut self, name: &str, v: &LocalVar, span: Span) -> LocalVar {
        let index = self.local_types.len() as u32;
        self.local_types.push(v.ty);
        self.local_info.push((Some(name.to_string()), span));
        self.local_mutable.push(false);
        let local = LocalVar {
            index,
            ty: v.ty,
            mutable: false,
        };
        self.scopes[0].insert(name.to_string(), local.clone());
        let cx = self.closure.as_mut().expect("only closures capture");
        cx.captures.push((v.index, index, v.ty));
        local
    }
}

/// A closure body, checked and waiting for inference to finish.
struct PendingClosure {
    name: String,
    params: Vec<Ty>,
    ret: Ty,
    effects: Effects,
    frame: Frame,
    body: TExpr,
    span: Span,
}

/// Marks a part's page that is placed as in a hole ([`place_tails`]).
pub(crate) const PLACED: &str = "?placed";

/// Marks each method call that `e`, a page's function, may give as its page:
/// a part's page there (`if open { a.b.view() } else { ... }`) is placed as in
/// a hole.
pub(crate) fn place_tails(e: &mut Expr) {
    match &mut e.kind {
        ExprKind::Block(b) => b.tail.iter_mut().for_each(|t| place_tails(t)),
        ExprKind::If(_, then, els) => {
            then.tail.iter_mut().for_each(|t| place_tails(t));
            els.iter_mut().for_each(|e| place_tails(e));
        }
        ExprKind::Match(_, arms) => arms.iter_mut().for_each(|a| place_tails(&mut a.body)),
        ExprKind::Method(..) => {
            let span = e.span;
            let call = std::mem::replace(&mut e.kind, ExprKind::Unit);
            e.kind = ExprKind::Call(PLACED.into(), vec![Expr { kind: call, span }]);
        }
        _ => {}
    }
}

/// `place_tails` of markup that a page puts in a part, where that is worked out
/// by a block, an `if` or a `match`, or by a function called there, which has
/// what `return` gives too (`given_to` in `src/tags.rs`).
pub(crate) fn place_given(e: &mut Expr) {
    match &mut e.kind {
        ExprKind::Block(_) | ExprKind::If(..) | ExprKind::Match(..) => place_tails(e),
        ExprKind::Apply(f, args) if args.is_empty() => {
            if let ExprKind::Lambda { body, .. } = &mut f.kind {
                body.walk_mut(&mut |x| {
                    if let ExprKind::Return(Some(x)) = &mut x.kind {
                        place_tails(x);
                    }
                });
                place_tails(body);
            }
        }
        _ => {}
    }
}

/// Whether `e` makes a `browser.Listener`.
pub(crate) fn listens(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Call(f, _)
            if f.strip_prefix("std/browser.")
                .is_some_and(|f| ["every", "page_key", "window_size", "events"].contains(&f)) =>
        {
            true
        }
        // (An event's operation, or a list's row, has holes of its own.)
        ExprKind::Lambda { .. } => false,
        _ => crate::updates::children(e).into_iter().any(listens),
    }
}

/// What tells one operation given to `browser.debounce` from another: its
/// name, or where it is written.
fn operation_name(op: &Expr, package: &str) -> String {
    match &op.kind {
        ExprKind::Var(f) => format!("{package} {f}"),
        ExprKind::Field(of, f) => match &of.kind {
            ExprKind::Ctor(t, none) if none.is_empty() => format!("{package} {t}.{f}"),
            _ => format!("{package} {}:{}", op.span.line, op.span.col),
        },
        _ => format!("{package} {}:{}", op.span.line, op.span.col),
    }
}

/// Whether `name(args)` is an event's markup, and how many frames below
/// the one it is in what it runs is: 0 for a message (`html.On(event,
/// msg)`), 1 for a function written there (`html.OnInput(fn(s) { ... })`).
fn event_markup(name: &str, args: &[Expr]) -> Option<usize> {
    let written = |e: &Expr| matches!(e.kind, ExprKind::Lambda { .. });
    match (name, args) {
        ("std/html.On", [ev, _]) if matches!(ev.kind, ExprKind::Str(_)) => Some(0),
        (
            "std/html.OnInput" | "std/html.OnCheck" | "std/html.OnFile" | "std/html.on_typed"
            | "std/html.on_form",
            [f],
        ) if written(f) => Some(1),
        ("std/html.on_key_event" | "std/html.on_pointer_event", [_, f]) if written(f) => Some(1),
        _ => None,
    }
}

/// Closure layout: `[0] table index | [8..] captured values`, one slot each.
pub const CLOSURE_ENV: u32 = 8;

/// The type arguments of the calls a generic function makes whose bounds
/// are on generic traits, as its check with abstract type parameters
/// decided them: (function, where, callee) -> type arguments, which may
/// mention the function's type parameters. Its instances start from them:
/// with `H: Hole[Part]` and `K: Hole[Html]` both `Int`, the type of `x`
/// alone does not say which impl `x.hole()` means.
type Decided = HashMap<(usize, Span, usize), Vec<Ty>>;

/// The name of a template literal's hole, when it is a variable or a field
/// of one: `user.id` for `${user.id}`. Logs name their attributes with it.
fn hole_name(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Var(name) => Some(name.clone()),
        ExprKind::Field(base, field) => Some(format!("{}.{field}", hole_name(base)?)),
        _ => None,
    }
}

/// A template literal checked in a body, whose type is decided once the
/// body's types are known (see `FnChecker::check_templates`).
struct PendingTemplate {
    pieces: Vec<String>,
    /// Each hole's type, and where it is.
    holes: Vec<(Ty, Span)>,
    /// The type it makes, and its `P`.
    ty: Ty,
    part: Ty,
    span: Span,
}

/// The prelude's traits behind template literals: `Template` and its
/// `from_template`, `Hole` and its `hole`.
#[derive(Clone, Copy)]
struct TemplateTraits {
    template: usize,
    from_template: usize,
    /// `from_template_named`, which also takes each hole's name, if the
    /// trait has it (the prelude's does; a program's own may not).
    named: Option<usize>,
    /// `from_template_errors`, which also takes each hole's provenance
    /// when a hole is an error (SPEC §5), if the trait has it.
    errors: Option<usize>,
    hole: usize,
    hole_fn: usize,
}

/// A step from a page's value to a part in it (`FnChecker::place_of`).
#[derive(Clone)]
enum PlaceStep {
    Field(String),
    /// A variant's field: which, and of how many.
    Case(String, usize, usize),
    /// The element of an array with the key that the variable `?k{n}` holds:
    /// the element's name in its loop, its key there, and `n`.
    Row(String, Expr, usize),
    /// Here, if the part's key (of the part, named so) is what the variable
    /// `?k{n}` holds: `<Edit ${e} key=${e.id} />`. The key, as it is written.
    Keyed(String, Expr, Expr, usize),
    /// A part without fields (`<Card />`), which the page's value does not
    /// hold: what is made of it changes nothing.
    Made(String, Expr),
}

/// What the variable of a `$for` over a page's elements is taken from, for
/// [`FnChecker::place_of`]: the list that holds the elements, where it can be
/// told ([`crate::rows::source`]), and the function that gives one's key.
fn row_of(list: &Expr, body: &Expr, whole: &Expr, span: Span) -> Expr {
    let mut xs = Vec::new();
    if let ExprKind::Lambda {
        params, body: page, ..
    } = &body.kind
        && let ExprKind::Call(k, given) = &page.kind
        && k == "std/html.keyed"
    {
        xs.extend(crate::rows::source(list, whole));
        xs.push(Expr {
            kind: ExprKind::Lambda {
                params: params.clone(),
                ret: None,
                effects: Vec::new(),
                body: Box::new(given[0].clone()),
            },
            span,
        });
    }
    Expr {
        kind: ExprKind::Call("?row".into(), xs),
        span,
    }
}

/// `?k0`, the key a step to an element is by, and the function that gives an
/// element's.
fn row_key(name: &str, key: &Expr, n: usize, span: Span) -> (Expr, Expr) {
    let ex = |kind| Expr { kind, span };
    let of = ex(ExprKind::Lambda {
        params: vec![(name.to_string(), None, span)],
        ret: None,
        effects: Vec::new(),
        body: Box::new(key.clone()),
    });
    (of, ex(ExprKind::Var(format!("?k{n}"))))
}

/// A variant's fields by names of their own, as a pattern and as values.
fn case_names(n: usize, depth: usize) -> Vec<String> {
    (0..n).map(|i| format!("?f{depth}_{i}")).collect()
}

/// `from` with `new` at the end of `steps`.
fn put_at(from: Expr, steps: &[PlaceStep], new: Expr, span: Span) -> Expr {
    let ex = |kind| Expr { kind, span };
    let pat = |kind| Pattern { kind, span };
    let Some((step, rest)) = steps.split_first() else {
        return new;
    };
    match step {
        PlaceStep::Row(name, key, n) => {
            let (of, k) = row_key(name, key, *n, span);
            let row = format!("?r{n}");
            let put = put_at(ex(ExprKind::Var(row.clone())), rest, new, span);
            let put = ex(ExprKind::Lambda {
                params: vec![(row, None, span)],
                ret: None,
                effects: Vec::new(),
                body: Box::new(put),
            });
            ex(ExprKind::Call(
                "std/html.row_put".into(),
                vec![from, of, k, put],
            ))
        }
        PlaceStep::Keyed(..) => put_at(from, rest, new, span),
        PlaceStep::Made(..) => from,
        PlaceStep::Field(f) => {
            let inner = ex(ExprKind::Field(Box::new(from.clone()), f.clone()));
            let inner = put_at(inner, rest, new, span);
            ex(ExprKind::Method(
                Box::new(from),
                format!("?with_{f}"),
                vec![inner],
            ))
        }
        PlaceStep::Case(ctor, i, n) => {
            let names = case_names(*n, rest.len());
            let pats = names
                .iter()
                .enumerate()
                .map(|(k, x)| {
                    pat(if k == *i && rest.is_empty() {
                        PatternKind::Wild
                    } else {
                        PatternKind::Bind(x.clone())
                    })
                })
                .collect();
            let mut fields: Vec<Expr> =
                names.iter().map(|x| ex(ExprKind::Var(x.clone()))).collect();
            fields[*i] = put_at(fields[*i].clone(), rest, new, span);
            let arm = |pat: Pattern, body: Expr| Arm {
                pat,
                guard: None,
                body,
                span,
            };
            let arms = vec![
                arm(
                    pat(PatternKind::Ctor(ctor.clone(), pats)),
                    ex(ExprKind::Ctor(ctor.clone(), fields)),
                ),
                arm(
                    pat(PatternKind::Bind("?other".into())),
                    ex(ExprKind::Var("?other".into())),
                ),
            ];
            ex(ExprKind::Match(Box::new(from), arms))
        }
    }
}

/// The nodes of markup that a part takes one element of ([`FnChecker::one_node`]).
const ONE_NODE: &str = "?one";

/// The nodes of `x`, markup put in a part, which may take only one.
fn put_nodes(x: &Expr, one: bool) -> Expr {
    let of = if one { ONE_NODE } else { "std/html.nodes" };
    Expr {
        kind: ExprKind::Call(of.into(), vec![x.clone()]),
        span: x.span,
    }
}

/// What a part is given for `?content(x, one, part)`, markup of the page: its
/// events tell the page `level` what they give.
fn put_in(xs: &[Expr], level: &str) -> Expr {
    let one = matches!(xs[1].kind, ExprKind::Bool(true));
    let by = if one {
        "std/html.content_one"
    } else {
        "std/html.content"
    };
    let span = xs[0].span;
    let page = Expr {
        kind: ExprKind::Var(level.to_string()),
        span,
    };
    let mut x = xs[0].clone();
    place_given(&mut x);
    Expr {
        kind: ExprKind::Call(by.into(), vec![page, xs[2].clone(), put_nodes(&x, one)]),
        span,
    }
}

/// Marks what the function gives that a page writes for a part: it is of the
/// page around it, though the function gives the part's.
const OF_PAGE: &str = "?of_page";

/// Those of `args`, what the page gives a part, that may give a list worked out
/// in a way [`crate::rows::source`] does not follow, for [`FnChecker::of_given`]
/// to see whether one holds what the part gives.
fn worked_out(args: &[Expr], body: &Expr) -> Vec<Expr> {
    (args.iter().map(crate::rows::value))
        .filter(|a| match &a.kind {
            ExprKind::List(xs) => !xs.is_empty(),
            ExprKind::Call(f, _) => !f.starts_with('?') && !f.starts_with("std/html."),
            ExprKind::If(..)
            | ExprKind::Match(..)
            | ExprKind::Block(_)
            | ExprKind::Method(..)
            | ExprKind::Apply(..) => true,
            _ => false,
        })
        .filter(|a| crate::rows::source(a, body).is_none())
        .cloned()
        .collect()
}

/// Marks an expression in such a function: `?gives(e, names, lists)`, see
/// [`given_in`].
const GIVES: &str = "?gives";

/// `e` in the function that a page writes for a part, with the names of what
/// the part gives it (`params`, and what `src/tags.rs` calls them in `x`, the
/// page's markup), and the lists of `args`, what the page gives the part, of
/// the function `body`: where a part made of one is put back. `also` are lists
/// whose place is not known ([`worked_out`]).
pub(crate) fn given_in(
    e: Expr,
    params: &[(String, Option<TypeExpr>, Span)],
    x: &Expr,
    args: &[Expr],
    body: &Expr,
    also: Vec<Expr>,
) -> Expr {
    if params.is_empty() {
        return e;
    }
    let span = e.span;
    let ex = |kind| Expr { kind, span };
    let mut names: Vec<String> = params.iter().map(|p| p.0.clone()).collect();
    x.clone().walk_mut(&mut |e| {
        if let ExprKind::Block(b) = &e.kind {
            for s in &b.stmts {
                if let Stmt::Let { name, value, .. } = s
                    && matches!(&value.kind, ExprKind::Var(v) if v.starts_with("?c")
                        && params.iter().any(|p| p.0 == *v))
                {
                    names.push(name.clone());
                }
            }
        }
    });
    let names = names.into_iter().map(|n| ex(ExprKind::Var(n))).collect();
    let lists = (args.iter())
        .filter_map(|a| crate::rows::source(crate::rows::value(a), body))
        .chain(also)
        .collect();
    let all = vec![e, ex(ExprKind::List(names)), ex(ExprKind::List(lists))];
    ex(ExprKind::Call(GIVES.into(), all))
}

/// What a name is taken from that a part gives the page's function: any of the
/// lists the page gives the part ([`FnChecker::of_given`]).
const GIVEN: &str = "?given";

/// The variable `e` is read from through fields.
fn root_name(mut e: &Expr) -> Option<&str> {
    while let ExprKind::Field(of, _) = &e.kind {
        e = of;
    }
    match &e.kind {
        ExprKind::Var(v) => Some(v),
        _ => None,
    }
}

/// Whether `a`, an argument of a part's `view`, tells the page something: it is
/// `?tell` (`tags::TELL`), or `?content`, whose events do.
fn is_tell(a: &Expr) -> bool {
    match &a.kind {
        ExprKind::Call(n, _) => n == crate::tags::TELL || n == crate::tags::CONTENT,
        ExprKind::Labelled(_, x) => is_tell(x),
        // (What `src/parts.rs` writes, to find what the content listens to.)
        ExprKind::Lambda { body, .. } => {
            matches!(&body.kind, ExprKind::Call(n, _) if n == crate::tags::CONTENT)
        }
        _ => false,
    }
}

/// The key `k` of the part `of`, of any part named `?of`: `e.order.id` as
/// `?of.order.id`. `None` where it does not read `of`.
fn key_of_part(of: &Expr, k: &Expr) -> Option<Expr> {
    let of = crate::rows::way(of)?;
    let (mut k, mut found) = (k.clone(), false);
    k.walk_mut(&mut |x| {
        if crate::rows::way(x).as_ref() == Some(&of) {
            x.kind = ExprKind::Var("?of".into());
            found = true;
        }
    });
    found.then_some(k)
}

/// What is at the end of `steps` in `from`, as an `Option`: `None` where a
/// variant on the way is another.
fn get_at(from: Expr, steps: &[PlaceStep], span: Span) -> Expr {
    let ex = |kind| Expr { kind, span };
    let pat = |kind| Pattern { kind, span };
    let Some((step, rest)) = steps.split_first() else {
        return ex(ExprKind::Ctor("Some".into(), vec![from]));
    };
    match step {
        PlaceStep::Row(name, key, n) => {
            let (of, k) = row_key(name, key, *n, span);
            let row = format!("?r{n}");
            let arm = |pat: Pattern, body: Expr| Arm {
                pat,
                guard: None,
                body,
                span,
            };
            let there = pat(PatternKind::Bind(row.clone()));
            let arms = vec![
                arm(
                    pat(PatternKind::Ctor("Some".into(), vec![there])),
                    get_at(ex(ExprKind::Var(row)), rest, span),
                ),
                arm(
                    pat(PatternKind::Wild),
                    ex(ExprKind::Ctor("None".into(), Vec::new())),
                ),
            ];
            let found = ex(ExprKind::Call("std/html.row_at".into(), vec![from, of, k]));
            ex(ExprKind::Match(Box::new(found), arms))
        }
        PlaceStep::Made(_, part) => ex(ExprKind::Ctor("Some".into(), vec![part.clone()])),
        PlaceStep::Keyed(name, key, _, n) => {
            let of = ex(ExprKind::Lambda {
                params: vec![(name.clone(), None, span)],
                ret: None,
                effects: Vec::new(),
                body: Box::new(key.clone()),
            });
            let k = ex(ExprKind::Var(format!("?k{n}")));
            ex(ExprKind::Call(
                "std/html.if_key".into(),
                vec![get_at(from, rest, span), of, k],
            ))
        }
        PlaceStep::Field(f) => get_at(ex(ExprKind::Field(Box::new(from), f.clone())), rest, span),
        PlaceStep::Case(ctor, i, n) => {
            let names = case_names(*n, rest.len());
            let pats = names
                .iter()
                .enumerate()
                .map(|(k, x)| {
                    pat(if k == *i {
                        PatternKind::Bind(x.clone())
                    } else {
                        PatternKind::Wild
                    })
                })
                .collect();
            let arm = |pat: Pattern, body: Expr| Arm {
                pat,
                guard: None,
                body,
                span,
            };
            let arms = vec![
                arm(
                    pat(PatternKind::Ctor(ctor.clone(), pats)),
                    get_at(ex(ExprKind::Var(names[*i].clone())), rest, span),
                ),
                arm(
                    pat(PatternKind::Wild),
                    ex(ExprKind::Ctor("None".into(), Vec::new())),
                ),
            ];
            ex(ExprKind::Match(Box::new(from), arms))
        }
    }
}

/// The name of the place at the end of `steps`, as an answer's way back
/// is told apart by: its fields, variants and keys, `rows/7/Draft.0`.
fn place_name(steps: &[PlaceStep], span: Span) -> Expr {
    let ex = |kind| Expr { kind, span };
    let add = |a: Expr, b: Expr| {
        ex(ExprKind::Binary(
            crate::ast::BinOp::Add,
            Box::new(a),
            Box::new(b),
        ))
    };
    let mut out: Option<Expr> = None;
    let mut text = String::new();
    for (i, s) in steps.iter().enumerate() {
        if i > 0 {
            text.push('/');
        }
        match s {
            PlaceStep::Field(f) => text.push_str(f),
            PlaceStep::Made(of, _) => text.push_str(of),
            PlaceStep::Case(c, i, _) => text.push_str(&format!("{c}.{i}")),
            PlaceStep::Row(_, _, n) | PlaceStep::Keyed(_, _, _, n) => {
                let before = ex(ExprKind::Str(std::mem::take(&mut text)));
                let before = match out {
                    Some(o) => add(o, before),
                    None => before,
                };
                let key = ex(ExprKind::Var(format!("?k{n}")));
                let key = ex(ExprKind::Call("std/html.key_text_of".into(), vec![key]));
                out = Some(add(before, key));
            }
        }
    }
    let last = ex(ExprKind::Str(text));
    match out {
        Some(o) => add(o, last),
        None => last,
    }
}

struct FnChecker<'g, 'a> {
    g: &'g Globals<'a>,
    types: &'g mut Types,
    sites: &'g mut Sites,
    holes: &'g mut Vec<HoleInfo>,
    decided: &'g mut Decided,
    /// The function being checked.
    fi: usize,
    /// True while checking a `requires` / `ensures` clause.
    in_contract: bool,
    /// A `bench` block's `measure` has been seen.
    measured: bool,
    /// While checking a `mock`'s replacement: the function it replaces,
    /// which a call there calls for real (see [`MockOp`]).
    mock_real: Option<usize>,
    /// Holes seen in this body: (name, span, type, bindings in scope). Reported after inference.
    hole_list: Vec<PendingHole>,
    decl: &'a FnDecl,
    /// Substitution for the function's own type parameters.
    type_args: Vec<Ty>,
    /// When false, the function is checked with abstract type parameters and
    /// the calls it makes are not instantiated.
    concrete: bool,
    params: Vec<Ty>,
    effects: Effects,
    /// The capabilities the function's own body uses (not its closures').
    used_effects: Effects,
    /// The body being checked: the function's, or a closure's.
    cur: Frame,
    /// The frames enclosing `cur`, outermost first.
    outer: Vec<Frame>,
    closures: Vec<PendingClosure>,
    /// Solutions of inference variables.
    vars: Vec<Option<Ty>>,
    /// The variables that stand for the type of a float literal: `Float`,
    /// unless what the literal meets is a `Float32`.
    float_literals: HashSet<u32>,
    /// What each name of a `match`'s pattern was taken out of, innermost
    /// last: the value matched, the variant, which field, and of how many.
    taken_from: Vec<(String, (Expr, String, usize, usize))>,
    /// While an event's markup is checked (`onclick=${e}`): the frame it is
    /// in (how many enclose it), and whether it calls something that needs
    /// `Dom`, which makes it run when the event happens (`html.Do`).
    event_probe: Option<(usize, bool)>,
    /// The variable that holds the page a part placed now may tell (`placed_told`).
    told: Option<String>,
    /// The variables that stand for what a struct's capability variable is
    /// (`Routes[_]`), with the least it must be (the capabilities of the
    /// functions put in it) and where those were last added. One that
    /// nothing fixes becomes that least set when a call needs it, or at the
    /// end of the body.
    eff_vars: HashMap<u32, (Effects, Span)>,
    /// The type a call is expected to have, from `expr_with`, for the call
    /// to take at once: it binds capability variables no argument fixes.
    call_expected: Option<Ty>,
    /// For a variable that stands for a type argument of a call: the
    /// function, the index of its type parameter, and where it is called.
    var_origins: Vec<(Ty, usize, usize, Span)>,
    /// Calls to user functions: (function index, type arguments).
    pending: Vec<(usize, Vec<Ty>, Span)>,
    /// The traits each of the function's type parameters implements.
    bounds: Vec<Vec<TraitApp>>,
    /// The template literals in the body, in order.
    templates: Vec<PendingTemplate>,
    /// While a log call is checked for its debug form (see `log_detailed`).
    in_log_detail: bool,
    /// For the next template literal: the holes as written, which name its
    /// attributes and give their provenance, where the literal's own holes
    /// are their `detailed()` (see `log_detailed`).
    hole_origins: Option<Vec<Expr>>,
}

impl<'g, 'a> FnChecker<'g, 'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        g: &'g Globals<'a>,
        types: &'g mut Types,
        sites: &'g mut Sites,
        holes: &'g mut Vec<HoleInfo>,
        decided: &'g mut Decided,
        fi: usize,
        type_args: Vec<Ty>,
        concrete: bool,
    ) -> Self {
        let sig = &g.sigs[fi];
        let params = sig
            .params
            .iter()
            .map(|p| types.subst(*p, &type_args))
            .collect();
        let ret = types.subst(sig.ret, &type_args);
        Self {
            g,
            types,
            sites,
            holes,
            decided,
            fi,
            in_contract: false,
            measured: false,
            mock_real: None,
            hole_list: Vec::new(),
            decl: sig.decl,
            type_args,
            concrete,
            params,
            effects: sig.effects,
            used_effects: Effects::NONE,
            cur: Frame {
                scopes: vec![HashMap::new()],
                ret,
                ..Frame::default()
            },
            outer: Vec::new(),
            closures: Vec::new(),
            vars: Vec::new(),
            float_literals: HashSet::new(),
            taken_from: Vec::new(),
            event_probe: None,
            told: None,
            eff_vars: HashMap::new(),
            call_expected: None,
            var_origins: Vec::new(),
            pending: Vec::new(),
            bounds: sig.bounds.clone(),
            templates: Vec::new(),
            in_log_detail: false,
            hole_origins: None,
        }
    }

    fn err<T>(&self, span: Span, msg: impl Into<String>) -> Result<T, CompileError> {
        Err(CompileError::new(span, msg))
    }

    /// The arguments of a call of the function `fi` named `callee`, checked
    /// against its labelled parameters and without their labels: then they
    /// are in the order of its parameters (SPEC §6). The first `skip`
    /// parameters are not among `args` (a method's receiver).
    fn labelled_args<'e>(
        &self,
        fi: usize,
        skip: usize,
        callee: &str,
        args: &'e [Expr],
        span: Span,
    ) -> Result<std::borrow::Cow<'e, [Expr]>, CompileError> {
        let decl = self.g.sigs[fi].decl;
        // (A page drawn by hand, which does not write what it is given for
        // the parts inside it.)
        let names = |start: &str, end: &str| {
            let given = decl.params.iter().filter(|p| crate::given::is_carried(p));
            let given = given.map(|p| format!("{start}{}{end}", crate::given::name_of(p)));
            given.collect::<Vec<_>>()
        };
        let given = names("`", "`");
        if !given.is_empty() && args.len() + skip < decl.params.len() {
            return Err(CompileError::new(
                span,
                format!(
                    "a part inside this one needs {}: show it by its tag, in `<ayu:give {}>`",
                    given.join(" and "),
                    names("", "=${...}").join(" ")
                ),
            ));
        }
        if !decl.params.iter().any(|p| p.labelled) && !args.iter().any(|a| label_of(a).is_some()) {
            return Ok(std::borrow::Cow::Borrowed(args));
        }
        let params: Vec<(&str, bool)> = decl
            .params
            .iter()
            .skip(skip)
            .map(|p| (p.name.as_str(), p.labelled))
            .collect();
        check_labels(callee, &params, args, span)?;
        Ok(std::borrow::Cow::Owned(unlabelled(args)))
    }

    fn name(&mut self, ty: Ty) -> String {
        // A float literal nothing has decided reads as the `Float` it
        // would be.
        let open: Vec<u32> = self
            .float_literals
            .iter()
            .copied()
            .filter(|v| self.vars[*v as usize].is_none())
            .collect();
        for v in &open {
            self.vars[*v as usize] = Some(Types::FLOAT);
        }
        let ty = self.zonk(ty);
        for v in open {
            self.vars[v as usize] = None;
        }
        show(self.types, &self.g.adts, &self.decl.generics, ty)
    }

    /// For `same as f`: that `f` is a function like this one, and the
    /// condition `result == f(params...)`.
    fn same_as(&mut self, c: &crate::ast::Contract) -> Result<Expr, CompileError> {
        let ExprKind::Var(name) = &c.expr.kind else {
            unreachable!("`same as` names a function")
        };
        let at = c.expr.span;
        let err = |m: String| Err(CompileError::new(at, m));
        let Some(g) = self.g.find_fn(self.decl, name) else {
            return err(format!("unknown function '{name}'"));
        };
        let other = &self.g.sigs[g];
        let (other_params, other_ret, other_effects) =
            (other.params.clone(), other.ret, other.effects);
        let other_generic = !other.decl.generics.is_empty();
        if other.decl.name == self.decl.name {
            return err(format!(
                "'{name}' is this function; `same as` names another, which gives the same results"
            ));
        }
        if !self.decl.generics.is_empty() || other_generic {
            return err("`same as` is not yet for generic functions".to_string());
        }
        if self.effects != Effects::NONE || other_effects != Effects::NONE {
            return err(format!(
                "`same as` compares functions without capabilities, whose results are all they do; this one or '{name}' has some"
            ));
        }
        let mine = self.params.clone();
        let ret = self.cur.ret;
        if mine != other_params || ret != other_ret {
            let mut show = |ps: &[Ty], r: Ty| {
                let ps: Vec<String> = ps.iter().map(|t| self.name(*t)).collect();
                format!("({}) -> {}", ps.join(", "), self.name(r))
            };
            let theirs = show(&other_params, other_ret);
            let ours = show(&mine, ret);
            return err(format!(
                "'{name}' takes and gives {theirs}, and this function {ours}; `same as` needs the same parameters and result"
            ));
        }
        let ex = |kind| Expr { kind, span: at };
        let args: Vec<Expr> = self
            .decl
            .params
            .iter()
            .map(|p| ex(ExprKind::Var(p.name.clone())))
            .collect();
        let result = || Box::new(ex(ExprKind::Var("result".into())));
        let theirs = || Box::new(ex(ExprKind::Call(name.clone(), args.clone())));
        let equal = ex(ExprKind::Binary(BinOp::Eq, result(), theirs()));
        // NaN is not equal to itself: two NaNs are the same result.
        if ret != Types::FLOAT && ret != Types::FLOAT32 {
            return Ok(equal);
        }
        let nan = |x: Box<Expr>| ex(ExprKind::Binary(BinOp::Ne, x.clone(), x));
        let both = ex(ExprKind::Binary(
            BinOp::And,
            Box::new(nan(result())),
            Box::new(nan(theirs())),
        ));
        Ok(ex(ExprKind::Binary(
            BinOp::Or,
            Box::new(equal),
            Box::new(both),
        )))
    }

    fn check(mut self) -> Result<(TFunc, Vec<TFunc>, Vec<Instance>), CompileError> {
        for (p, ty) in self.decl.params.iter().zip(self.params.clone()) {
            if self.cur.scopes[0].contains_key(&p.name) {
                return self.err(p.span, format!("duplicate parameter '{}'", p.name));
            }
            self.declare(&p.name, ty, false, p.span);
        }

        // Contracts see only the parameters (and `result`, in `ensures`).
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        let mut trusted_ensures = Vec::new();
        let mut same = Vec::new();
        let mut result_local = None;
        for c in &self.decl.contracts {
            // Measured by `ayu test` (`crate::cost`), not a condition.
            if c.kind == ContractKind::Cost {
                if let Err((span, m)) = crate::cost::read(self.decl, c) {
                    return self.err(span, m);
                }
                continue;
            }
            let kind = match c.kind {
                ContractKind::Requires => SiteKind::Requires,
                ContractKind::Ensures => SiteKind::Ensures,
                ContractKind::Same => SiteKind::Same,
                ContractKind::Invariant | ContractKind::Decreases | ContractKind::Cost => {
                    unreachable!("loop contracts are on loops")
                }
            };
            let trusted = self.decl.prelude && kind == SiteKind::Ensures && !CHECK_PRELUDE;
            // The prelude's generic functions are checked once with abstract
            // types; their `requires` become sites only in instances, so
            // programs that never call them do not list them.
            let id = if trusted || (self.decl.prelude && !self.concrete) {
                0
            } else {
                self.sites.id(kind, &self.decl.name, &c.text, c.span)
            };
            self.in_contract = true;
            let cond = if let Some(n) = c.visible_params {
                // Hide the parameters declared after this one.
                let later: Vec<String> = self.decl.params[n..]
                    .iter()
                    .map(|p| p.name.clone())
                    .collect();
                let hidden: Vec<(String, LocalVar)> = later
                    .iter()
                    .filter_map(|name| self.cur.scopes[0].remove_entry(name))
                    .collect();
                let cond = self.expr(&c.expr);
                self.cur.scopes[0].extend(hidden);
                cond.map_err(|mut e| {
                    if let Some(name) = later.iter().find(|n| e.message == format!("unknown variable '{n}'")) {
                        e.message = format!(
                            "'{name}' is declared after this parameter; a `where` clause may only use its own and earlier parameters (or state the condition with `requires`)"
                        );
                    }
                    e
                })
            } else if c.kind == ContractKind::Requires {
                self.expr(&c.expr)
            } else if c.kind == ContractKind::Same {
                // `result == f(params...)`, as an `ensures` would read it.
                let body = self.same_as(c)?;
                self.cur.scopes.push(HashMap::new());
                let idx = match result_local {
                    Some(i) => i,
                    None => {
                        let i = self.new_local(self.cur.ret, Some("result"), c.span);
                        result_local = Some(i);
                        i
                    }
                };
                self.cur.scopes.last_mut().unwrap().insert(
                    "result".into(),
                    LocalVar {
                        index: idx,
                        ty: self.cur.ret,
                        mutable: false,
                    },
                );
                let cond = self.expr(&body);
                self.cur.scopes.pop();
                cond
            } else {
                if self.decl.params.iter().any(|p| p.name == "result") {
                    return self.err(
                        c.span,
                        "a parameter named 'result' hides the return value in `ensures`; rename it",
                    );
                }
                self.cur.scopes.push(HashMap::new());
                let idx = match result_local {
                    Some(i) => i,
                    None => {
                        let i = self.new_local(self.cur.ret, Some("result"), c.span);
                        result_local = Some(i);
                        i
                    }
                };
                self.cur.scopes.last_mut().unwrap().insert(
                    "result".into(),
                    LocalVar {
                        index: idx,
                        ty: self.cur.ret,
                        mutable: false,
                    },
                );
                let cond = self.expr(&c.expr);
                self.cur.scopes.pop();
                cond
            }?;
            self.in_contract = false;
            self.expect(Types::BOOL, &cond, c.expr.span)?;
            match c.kind {
                ContractKind::Requires => requires.push((id, cond)),
                ContractKind::Ensures if trusted => trusted_ensures.push(cond),
                ContractKind::Ensures => ensures.push((id, cond)),
                ContractKind::Same => same.push((id, cond)),
                ContractKind::Invariant | ContractKind::Decreases | ContractKind::Cost => {}
            }
        }

        if is_const(self.decl) {
            self.constant_expr(&self.decl.body)?;
        }
        let extern_module = match &self.decl.body.kind {
            ExprKind::Hole(h) => h.strip_prefix(crate::parser::EXTERN_BODY).map(String::from),
            _ => None,
        };
        let guard = self
            .g
            .mocks
            .get(&self.fi)
            .copied()
            .filter(|_| self.concrete && self.type_args.is_empty());
        let mut body = if let Some(k) = guard {
            self.used_effects = self.effects;
            self.mock_guard(k)
        } else if extern_module.is_some() {
            self.check_extern()?;
            self.used_effects = self.effects;
            TExpr {
                kind: TExprKind::Unit,
                ty: self.cur.ret,
                span: self.decl.body.span,
            }
        } else {
            match &self.decl.ret {
                // What a page's function gives may be a part's page, placed.
                Some(TypeExpr::Named(n, _, _)) if n == "std/html.Html" => {
                    let mut body = self.decl.body.clone();
                    place_tails(&mut body);
                    self.expr(&body)?
                }
                _ => self.expr(&self.decl.body)?,
            }
        };
        if self.decl.is_bench() && !self.measured {
            return self.err(
                self.decl.span,
                "a bench block needs a `measure { ... }`: the part that is timed, after what prepares it",
            );
        }
        if self.decl.test.is_some()
            && self
                .known(body.ty, body.span)
                .is_ok_and(|t| t != Types::UNIT && t != Types::NEVER)
        {
            let n = self.name(body.ty);
            return self.err(
                body.span,
                format!("a {} block must not produce a value, but this one ends with a value of type {n}; use `let _ = ...` or `assert(...)`", if self.decl.is_bench() { "bench" } else { "test" }),
            );
        }
        body = self.js_let_go(body, self.cur.ret);
        self.expect(self.cur.ret, &body, self.decl.body.span)?;
        self.sends_checked(self.cur.ret)?;
        self.check_templates()?;
        // What the bounds of each call decide about generic traits'
        // arguments, now that the body's types are known (a later call may
        // decide what an earlier one needs), and before a type left open
        // is an error: one that more than one impl fits says so.
        // Again while that decides more: a call may need what one after it
        // decides.
        let calls = self.pending.clone();
        let mut left = usize::MAX;
        // The first bound that cannot hold, whatever is decided yet.
        let mut unmet_bound = None;
        loop {
            let mut open = 0;
            let mut unclear = None;
            for (fi, args, span) in &calls {
                let (unmet, undecided) = self.bound_fits(*fi, args);
                open += undecided;
                match unmet {
                    Some((i, app, fit @ Fit::Many(_))) => {
                        unclear.get_or_insert((*fi, args, i, app, fit, *span));
                    }
                    Some((i, app, fit)) => {
                        unmet_bound.get_or_insert((*fi, args, i, app, fit, *span));
                    }
                    None => {}
                }
            }
            if open > 0 && open < left {
                left = open;
                continue;
            }
            if let Some((fi, args, i, app, fit, span)) = unclear {
                let args: Vec<Ty> = args.iter().map(|a| self.zonk(*a)).collect();
                return self.bound_error(fi, &args, i, &app, fit, span);
            }
            break;
        }
        if let Err(open) = self.finish(&mut body) {
            // A type may be left open because of a bound that does not
            // hold: then that is what is wrong.
            let Some((fi, args, i, app, fit, span)) = unmet_bound else {
                return Err(open);
            };
            let args: Vec<Ty> = args.iter().map(|a| self.zonk(*a)).collect();
            return self.bound_error(fi, &args, i, &app, fit, span);
        }
        for (_, c) in requires
            .iter_mut()
            .chain(ensures.iter_mut())
            .chain(same.iter_mut())
        {
            self.zonk_expr(c)?;
        }
        // The prelude's `ensures` too: the verifier assumes them, and reads
        // the types of what their patterns bind.
        for c in trusted_ensures.iter_mut() {
            self.zonk_expr(c)?;
        }
        let mut closures = Vec::new();
        for mut c in std::mem::take(&mut self.closures) {
            self.finish_locals(&mut c.frame)?;
            self.zonk_expr(&mut c.body)?;
            let params: Vec<Ty> = c.params.iter().map(|t| self.zonk(*t)).collect();
            closures.push(TFunc {
                name: c.name,
                export: false,
                locals: c.frame.local_types[params.len()..].to_vec(),
                local_names: c
                    .frame
                    .local_info
                    .iter()
                    .zip(&c.frame.local_mutable)
                    .map(|((n, s), m)| (n.clone(), *s, *m))
                    .collect(),
                used_effects: None,
                method: false,
                allow: Vec::new(),
                ready: false,
                params,
                param_names: Vec::new(),
                prelude: self.decl.prelude,
                log_level: None,
                package: self.decl.package.clone(),
                ret: self.zonk(c.ret),
                effects: c.effects,
                body: c.body,
                requires: Vec::new(),
                ensures: Vec::new(),
                trusted: Vec::new(),
                same: Vec::new(),
                result_local: None,
                test: None,
                case_of: None,
                bench: false,
                constant: false,
                span: c.span,
                closure: true,
                borrowed: Vec::new(),
                import: None,
                templates: Vec::new(),
            });
        }
        self.report_holes();
        let templates = std::mem::take(&mut self.templates)
            .into_iter()
            .map(|t| TemplateInfo {
                pieces: t.pieces,
                holes: t.holes.iter().map(|(h, _)| self.zonk(*h)).collect(),
                ty: self.zonk(t.ty),
                part: self.zonk(t.part),
                span: t.span,
            })
            .collect();

        let mut pending = Vec::new();
        for (fi, args, span) in std::mem::take(&mut self.pending) {
            let args: Vec<Ty> = args.iter().map(|a| self.zonk(*a)).collect();
            if let (Some((i, app, fit)), _) = self.bound_fits(fi, &args) {
                return self.bound_error(fi, &args, i, &app, fit, span);
            }
            let args: Vec<Ty> = args.iter().map(|a| self.zonk(*a)).collect();
            for (i, traits) in self.g.sigs[fi].bounds.iter().enumerate() {
                for app in traits {
                    let ti = app.trait_;
                    if !self.g.traits[ti].generics.is_empty() {
                        continue;
                    }
                    if personal::pii_free(self.g) == Some(ti) {
                        if let Some(held) = self.personal(args[i]) {
                            return self.personal_error(fi, args[i], held, span);
                        }
                        continue;
                    }
                    if let Some((by, held)) = self.personal_by_impl(args[i], ti) {
                        return self.personal_error(fi, by, held, span);
                    }
                    if !self.implements(args[i], ti) {
                        let n = self.name(args[i]);
                        let callee = &self.g.sigs[fi].decl;
                        let who = match &callee.owner {
                            Some(o) => format!("the method '{}'", o.method),
                            None => format!("'{}'", callee.name),
                        };
                        let param = &callee.generics[i];
                        let tr = &self.g.traits[ti].name;
                        if let Some(h) = self.secret_hint(args[i]) {
                            return self.err(
                                span,
                                format!(
                                    "{n} does not implement trait '{tr}', which {who} needs: {h}"
                                ),
                            );
                        }
                        if let Some(m) = markup_value_error(&callee.name, &n)
                            .or_else(|| for_input_error(&callee.name, &n))
                        {
                            return self.err(span, m);
                        }
                        let hint = self.unmet_hint(ti, tr, args[i]);
                        return self.err(
                            span,
                            format!("type {n} does not implement trait '{tr}', which {who} needs for {param}{hint}"),
                        );
                    }
                }
            }
            // An instance's calls are those of the function it is made of,
            // which are checked here.
            if !self.concrete || self.decl.generics.is_empty() {
                let g = self.g;
                for (i, traits) in g.sigs[fi].bounds.iter().enumerate() {
                    for b in traits {
                        if personal::pii_free(g) == Some(b.trait_) {
                            continue;
                        }
                        let app = TraitApp {
                            trait_: b.trait_,
                            args: b.args.iter().map(|a| self.types.subst(*a, &args)).collect(),
                        };
                        if let Some(found) = self.unmet_inside(args[i], &app, 0) {
                            return self.inside_error(fi, &args, i, &app, found, span);
                        }
                    }
                }
            }
            if !self.concrete
                && self.g.sigs[fi]
                    .bounds
                    .iter()
                    .flatten()
                    .any(|b| !self.g.traits[b.trait_].generics.is_empty())
                && args.iter().all(|a| {
                    let mut open = Vec::new();
                    self.open_vars(*a, &mut open);
                    open.is_empty()
                })
            {
                self.decided.insert((self.fi, span, fi), args.clone());
            }
            let (fi, args) = self.dispatch(fi, args);
            if self.concrete && !args.iter().all(|a| self.types.is_concrete(*a)) {
                return self.err(
                    span,
                    format!(
                        "cannot infer the type arguments of '{}'",
                        self.g.sigs[fi].decl.name
                    ),
                );
            }
            pending.push((fi, args));
        }
        let n_params = self.params.len();
        let locals = self.cur.local_types[n_params..].to_vec();
        let func = TFunc {
            name: self.decl.name.clone(),
            // Module exports: the main package's public functions. A generic
            // one has no single Wasm signature, so `pub` only lets other
            // packages call it.
            export: self.decl.public
                && self.decl.package.is_empty()
                && !self.decl.prelude
                && self.decl.generics.is_empty(),
            params: self.params,
            param_names: self.decl.params.iter().map(|p| p.name.clone()).collect(),
            local_names: self
                .cur
                .local_info
                .iter()
                .zip(&self.cur.local_mutable)
                .map(|((n, s), m)| (n.clone(), *s, *m))
                .collect(),
            used_effects: self
                .decl
                .effect_params
                .is_empty()
                .then_some(self.used_effects),
            method: self.decl.owner.is_some(),
            allow: self.decl.allowed().map(String::from).collect(),
            ready: self.decl.attrs.iter().any(|a| a.name == "health"),
            prelude: self.decl.prelude,
            log_level: declared_log_level(&self.decl.effects),
            package: self.decl.package.clone(),
            ret: self.cur.ret,
            effects: self.effects,
            locals,
            body,
            requires,
            ensures,
            trusted: trusted_ensures,
            same,
            result_local,
            test: self.decl.test.clone(),
            case_of: self.decl.case_of.clone(),
            bench: self.decl.is_bench(),
            constant: is_const(self.decl),
            span: self.decl.span,
            closure: false,
            borrowed: Vec::new(),
            // (The host's name has no package in it, as `extern "ui" fn arg`
            // does not say one: `ui:arg` is `arg`.)
            import: extern_module.map(|m| {
                let name = &self.decl.name;
                let own = name.rsplit([':', '.']).next().unwrap_or(name);
                (m, own.to_string())
            }),
            templates,
        };
        Ok((func, closures, pending))
    }

    /// The rules of an `extern` function's header: one signature of
    /// scalars, which cross to the host as Wasm values (§10.1), and no
    /// capability but `Ffi`.
    fn check_extern(&mut self) -> Result<(), CompileError> {
        let d = self.decl;
        if !d.generics.is_empty() || !d.effect_params.is_empty() {
            return self.err(
                d.span,
                "an `extern` function cannot be generic: the host's function has one signature",
            );
        }
        if let Some((e, span)) = d.effects.iter().find(|(e, _)| e != "Ffi") {
            return self.err(
                *span,
                format!("an `extern` function needs only `Ffi`, not `{e}`: what the host's code does is up to the host"),
            );
        }
        let crosses = |t: Ty| t == Types::INT || t == Types::FLOAT || t == Types::BOOL;
        for (p, ty) in d.params.iter().zip(self.params.clone()) {
            if !crosses(ty) {
                let n = self.name(ty);
                return self.err(
                    p.span,
                    format!("a `{n}` cannot cross to the host yet: an `extern` function takes `Int`, `Float` and `Bool`"),
                );
            }
        }
        let ret = self.cur.ret;
        if !crosses(ret) && ret != Types::UNIT {
            let n = self.name(ret);
            let span = d.ret.as_ref().map_or(d.span, |t| t.span());
            return self.err(
                span,
                format!("a `{n}` cannot cross from the host yet: an `extern` function returns `Int`, `Float`, `Bool` or nothing"),
            );
        }
        Ok(())
    }

    /// Records the holes of this body. Generic functions report them once, from
    /// the abstract check, so instances do not repeat them.
    fn report_holes(&mut self) {
        if self.concrete && !self.decl.generics.is_empty() {
            return;
        }
        let requires = self.contract_texts(ContractKind::Requires);
        let ensures = self.contract_texts(ContractKind::Ensures);
        for (name, span, ty, bindings) in std::mem::take(&mut self.hole_list) {
            let expected = self.name(ty);
            let bindings = bindings
                .into_iter()
                .map(|(n, t, m)| (n, self.name(t), m))
                .collect();
            self.holes.push(HoleInfo {
                name,
                func: self.decl.name.clone(),
                span,
                expected,
                effects: self.effects,
                bindings,
                requires: requires.clone(),
                ensures: ensures.clone(),
            });
        }
    }

    fn contract_texts(&self, kind: ContractKind) -> Vec<String> {
        self.decl
            .contracts
            .iter()
            .filter(|c| c.kind == kind)
            .map(|c| c.text.clone())
            .collect()
    }

    /// Replaces solved inference variables in every type, and reports any that remain.
    fn finish(&mut self, body: &mut TExpr) -> Result<(), CompileError> {
        self.default_markup_messages();
        // A float literal that met no `Float32` is a `Float`.
        for v in self.float_literals.clone() {
            if self.vars[v as usize].is_none() {
                self.vars[v as usize] = Some(Types::FLOAT);
            }
        }
        self.settle_eff_vars()?;
        let mut frame = std::mem::take(&mut self.cur);
        let result = self.finish_locals(&mut frame);
        self.cur = frame;
        result?;
        self.zonk_expr(body)
    }

    /// Markup whose message type nothing decides (no event, and not where
    /// an `Html[M]` is expected) is an `Html[()]` (SPEC §10.4): the `M` of a
    /// call of `std/html.element` still open at the end is `()`.
    fn default_markup_messages(&mut self) {
        let open: Vec<Ty> = self
            .var_origins
            .iter()
            .filter(|(_, fi, i, _)| {
                let decl = &self.g.sigs[*fi].decl;
                match decl.name.as_str() {
                    "std/html.element" => decl.generics[*i] == "M",
                    // (A text alone, put in a part.)
                    "std/html.still" | "std/html.still_one" => decl.generics[*i] == "S",
                    _ => false,
                }
            })
            .map(|(t, ..)| *t)
            .collect();
        for t in open {
            if matches!(self.types.kind(self.shallow(t)), TyKind::Var(_)) {
                self.unify(t, Types::UNIT);
            }
        }
    }

    /// Applies the solution to a frame's locals; all must be known by now.
    fn finish_locals(&mut self, frame: &mut Frame) -> Result<(), CompileError> {
        let mut first_temp = None;
        for i in 0..frame.local_types.len() {
            let t = self.zonk(frame.local_types[i]);
            frame.local_types[i] = t;
            if !self.fully_inferred(t) {
                match frame.local_info[i].clone() {
                    // Named variables give the most useful message, so report them first.
                    (Some(name), span) => {
                        let why = self.undecided(t);
                        return self.err(
                            span,
                            format!(
                                "cannot infer the type of '{name}'{why}; add a type annotation"
                            ),
                        );
                    }
                    (None, span) => {
                        first_temp.get_or_insert((span, t));
                    }
                }
            }
        }
        if let Some((span, t)) = first_temp {
            let why = self.undecided(t);
            return self.err(
                span,
                format!("cannot infer the type of this value{why}; add a type annotation"),
            );
        }
        Ok(())
    }

    fn fully_inferred(&self, ty: Ty) -> bool {
        match self.types.kind(ty) {
            TyKind::Var(_) => false,
            TyKind::Param(_) => !self.concrete,
            TyKind::Adt(_, xs) => xs.clone().iter().all(|x| self.fully_inferred(*x)),
            TyKind::Fn(ps, r, _) => ps.iter().chain([r]).all(|x| self.fully_inferred(*x)),
            _ => true,
        }
    }

    fn zonk_expr(&mut self, e: &mut TExpr) -> Result<(), CompileError> {
        e.ty = self.zonk(e.ty);
        if !self.fully_inferred(e.ty) && matches!(e.kind, TExprKind::Hole(_)) {
            return self.err(
                e.span,
                "cannot infer the type this hole should have; add a type annotation",
            );
        }
        if !self.fully_inferred(e.ty) {
            let why = self.undecided(e.ty);
            return self.err(
                e.span,
                format!("cannot infer the type of this expression{why}; add a type annotation"),
            );
        }
        if let TExprKind::Match { arms, .. } = &mut e.kind {
            for arm in arms.iter_mut() {
                self.zonk_pat(&mut arm.pat);
            }
        }
        let mut result = Ok(());
        for_each_child(e, &mut |c| {
            if result.is_ok() {
                result = self.zonk_expr(c);
            }
        });
        result
    }

    fn zonk_pat(&mut self, p: &mut TPat) {
        if let TPat::Ctor { fields, .. } = p {
            for (sub, ty) in fields.iter_mut() {
                *ty = self.zonk(*ty);
                self.zonk_pat(sub);
            }
        }
    }

    // ------------------------------------------------------ inference

    fn fresh(&mut self) -> Ty {
        self.vars.push(None);
        self.types.intern(TyKind::Var(self.vars.len() as u32 - 1))
    }

    /// Fresh variables for the type arguments of a call of `fi` at `span`,
    /// remembered for the error if one is never decided.
    fn type_args(&mut self, fi: usize, span: Span) -> Vec<Ty> {
        (0..self.g.sigs[fi].decl.generics.len())
            .map(|i| {
                let t = self.fresh();
                self.var_origins.push((t, fi, i, span));
                t
            })
            .collect()
    }

    /// Why `ty` is not known, when a call's type argument is what is
    /// missing: ": the call of 'read' at 3:11 does not decide its type
    /// parameter T". Empty otherwise.
    fn undecided(&self, ty: Ty) -> String {
        let mut open = Vec::new();
        self.open_vars(ty, &mut open);
        for v in open {
            let origin = self
                .var_origins
                .iter()
                .find(|(t, ..)| self.shallow(*t) == v);
            if let Some((_, fi, i, span)) = origin {
                let decl = &self.g.sigs[*fi].decl;
                let name = match &decl.owner {
                    Some(o) => o.method.clone(),
                    None => decl.name.clone(),
                };
                return format!(
                    ": the call of '{name}' at {}:{} does not decide its type parameter {}",
                    span.line, span.col, decl.generics[*i]
                );
            }
        }
        String::new()
    }

    /// The unsolved variables in `ty`, outermost first.
    fn open_vars(&self, ty: Ty, out: &mut Vec<Ty>) {
        let ty = self.shallow(ty);
        match self.types.kind(ty) {
            TyKind::Var(_) => out.push(ty),
            TyKind::Adt(_, xs) => xs.iter().for_each(|x| self.open_vars(*x, out)),
            TyKind::Fn(ps, r, _) => ps.iter().chain([r]).for_each(|x| self.open_vars(*x, out)),
            _ => {}
        }
    }

    /// A variable for what a struct's capability variable is, at least none.
    fn eff_var(&mut self) -> Ty {
        let t = self.fresh();
        let TyKind::Var(v) = self.types.kind(t) else {
            unreachable!()
        };
        self.eff_vars.insert(*v, (Effects::NONE, Span::default()));
        t
    }

    /// The capability variable `ty` of a struct that nothing has fixed yet.
    fn open_eff_var(&self, ty: Ty) -> Option<u32> {
        match self.types.kind(self.shallow(ty)) {
            TyKind::Var(v) if self.eff_vars.contains_key(v) => Some(*v),
            _ => None,
        }
    }

    /// Adds `e` to what the open variable `v` must be at least.
    fn add_lower(&mut self, v: u32, e: Effects, span: Span) {
        let entry = self.eff_vars.get_mut(&v).expect("an effect variable");
        if !e.minus(entry.0).is_empty() {
            *entry = (entry.0.union(e), span);
        }
    }

    /// Fixes the variable to the least it may be, if nothing has.
    fn freeze(&mut self, ty: Ty) {
        if let Some(v) = self.open_eff_var(ty) {
            let least = self.eff_vars[&v].0;
            self.vars[v as usize] = Some(self.types.intern(TyKind::Eff(least)));
        }
    }

    /// The type arguments of a struct whose fields are read: what its
    /// capability variable is becomes fixed.
    fn read_args(&mut self, targs: &[Ty]) -> Vec<Ty> {
        if let Some(last) = targs.last() {
            self.freeze(*last);
        }
        targs.iter().map(|t| self.shallow(*t)).collect()
    }

    /// At the end of a body: fixes every open capability variable, and
    /// checks that those fixed by a type written down hold what was put in
    /// them.
    fn settle_eff_vars(&mut self) -> Result<(), CompileError> {
        let mut vs: Vec<u32> = self.eff_vars.keys().copied().collect();
        vs.sort();
        for v in vs {
            let t = self.types.intern(TyKind::Var(v));
            self.freeze(t);
            let (least, span) = self.eff_vars[&v];
            if let TyKind::Eff(have) = self.types.kind(self.shallow(t)).clone()
                && !least.minus(have).is_empty()
            {
                return self.err(
                    span,
                    format!(
                        "this needs the capability {}, which the type it is given allows {}",
                        least.minus(have),
                        if have.is_empty() {
                            "no capability".to_string()
                        } else {
                            format!("only {have}")
                        }
                    ),
                );
            }
        }
        Ok(())
    }

    /// Follows solved variables at the top level only.
    fn shallow(&self, mut ty: Ty) -> Ty {
        while let TyKind::Var(v) = self.types.kind(ty) {
            match self.vars[*v as usize] {
                Some(t) => ty = t,
                None => break,
            }
        }
        ty
    }

    /// Fully applies the current solution.
    fn zonk(&mut self, ty: Ty) -> Ty {
        self.freeze(ty);
        let ty = self.shallow(ty);
        match self.types.kind(ty).clone() {
            TyKind::Adt(a, xs) => {
                let xs = xs.iter().map(|x| self.zonk(*x)).collect();
                self.types.intern(TyKind::Adt(a, xs))
            }
            TyKind::Fn(ps, r, e) => {
                let ps = ps.iter().map(|x| self.zonk(*x)).collect();
                let r = self.zonk(r);
                self.types.intern(TyKind::Fn(ps, r, e))
            }
            _ => ty,
        }
    }

    fn occurs(&self, v: u32, ty: Ty) -> bool {
        let ty = self.shallow(ty);
        match self.types.kind(ty) {
            TyKind::Var(w) => *w == v,
            TyKind::Adt(_, xs) => xs.iter().any(|x| self.occurs(v, *x)),
            TyKind::Fn(ps, r, _) => ps.iter().chain([r]).any(|x| self.occurs(v, *x)),
            _ => false,
        }
    }

    fn unify(&mut self, a: Ty, b: Ty) -> bool {
        let (a, b) = (self.shallow(a), self.shallow(b));
        if a == b {
            return true;
        }
        // What a callee's capability variable is, met before the call binds
        // it (`Routes[e]`): `bind_effects` checks it. (One that is not open
        // is the function's own, which is no other set.)
        let pending = |t: &TyKind| matches!(t, TyKind::Eff(e) if e.is_open());
        if pending(self.types.kind(a)) || pending(self.types.kind(b)) {
            return true;
        }
        match (self.types.kind(a).clone(), self.types.kind(b).clone()) {
            (TyKind::Var(v), _) if !self.occurs(v, b) => {
                self.literal_fits(v, b) && {
                    self.vars[v as usize] = Some(b);
                    true
                }
            }
            (_, TyKind::Var(v)) if !self.occurs(v, a) => {
                self.literal_fits(v, a) && {
                    self.vars[v as usize] = Some(a);
                    true
                }
            }
            (TyKind::Adt(x, xs), TyKind::Adt(y, ys)) if x == y => {
                xs.iter().zip(&ys).all(|(p, q)| self.unify(*p, *q))
            }
            (TyKind::Fn(xs, r, e), TyKind::Fn(ys, q, f)) if xs.len() == ys.len() && e == f => {
                xs.iter().zip(&ys).all(|(p, q)| self.unify(*p, *q)) && self.unify(r, q)
            }
            _ => false,
        }
    }

    /// Whether the variable `v` may become `ty`: any type, unless it is a
    /// float literal's, which becomes a `Float`, a `Float32`, or the type
    /// of another literal (decided with it).
    fn literal_fits(&mut self, v: u32, ty: Ty) -> bool {
        if !self.float_literals.contains(&v) {
            return true;
        }
        match self.types.kind(ty) {
            TyKind::Var(w) => {
                self.float_literals.insert(*w);
                true
            }
            TyKind::Float | TyKind::Float32 => true,
            _ => false,
        }
    }

    /// Whether `ty` is the type of a float literal that nothing has
    /// decided yet.
    fn float_literal(&self, ty: Ty) -> bool {
        matches!(self.types.kind(self.shallow(ty)), TyKind::Var(v) if self.float_literals.contains(v))
    }

    /// `ty` as far as it is known, a float literal nothing has decided
    /// being a `Float` from here on.
    fn settled(&mut self, ty: Ty) -> Ty {
        let t = self.shallow(ty);
        if let TyKind::Var(v) = self.types.kind(t)
            && self.float_literals.contains(v)
        {
            self.vars[*v as usize] = Some(Types::FLOAT);
            return Types::FLOAT;
        }
        t
    }

    /// Checks that `expr` has type `expected`. `Never` is compatible with every type.
    fn expect(&mut self, expected: Ty, expr: &TExpr, span: Span) -> Result<(), CompileError> {
        if self.shallow(expr.ty) == Types::NEVER || self.unify(expected, expr.ty) {
            return Ok(());
        }
        // A closure that needs fewer capabilities fits where more are allowed.
        let (want, have) = (self.shallow(expected), self.shallow(expr.ty));
        if self.sub(have, want) {
            Ok(())
        } else {
            let (e, f) = (self.name(expected), self.name(expr.ty));
            // Text where a template's type is expected (`let q: Sql = "..."`).
            let template = self.template_traits().is_some_and(|tt| {
                have == Types::STRING
                    && Head::of(self.types, want)
                        .is_some_and(|h| self.g.impls_of.contains_key(&(tt.template, h)))
            });
            // A function that makes what is expected, not called: a
            // constructor with fields written without them (`Typed`).
            let makes = match self.types.kind(have).clone() {
                TyKind::Fn(ps, r, _) if self.name(r) == e => Some(ps.len()),
                _ => None,
            };
            let hint = if template {
                format!("; a {e} is made by a t\"...\" literal, never from a String")
            } else if e.starts_with("std/html.Pressed[") {
                // Markup's `onkeydown=${...}`, given a message alone.
                "; onkeydown takes a key and its message: onkeydown=${html.key(\"Enter\", msg)}, or a function of the key: onkeydown=${fn(e) { ... }}"
                    .to_string()
            } else if let Some(n) = makes {
                format!(
                    "; this is a function that makes a {e}: give it its {n} argument(s), as `Name(...)`"
                )
            } else {
                String::new()
            };
            // Markup of another message type: at the message that made it so.
            if let Some(err) = self.markup_message_error(expected, expr) {
                return Err(err);
            }
            self.err(
                span,
                format!("type mismatch: expected {e}, found {f}{hint}"),
            )
        }
    }

    /// What the page being checked is of, from what its function returns: the
    /// `S` of `Html[S]`.
    fn page_of(&mut self) -> Option<Ty> {
        // A `$for`'s body is a closure of no written type: the page is the
        // function's it is in.
        let mut rets = vec![self.cur.ret];
        rets.extend(self.outer.iter().rev().map(|f| f.ret));
        let pages: Vec<Ty> = (rets.into_iter())
            .filter_map(|r| self.html_message(r, "Html"))
            .collect();
        // (Nor is it known in one that has given `<p>...</p>` and no more.)
        let known = pages.iter().find(|p| {
            let p = self.zonk(**p);
            !matches!(self.types.kind(p), TyKind::Var(_))
        });
        known.or(pages.first()).copied()
    }

    /// The types a page or a part gives back: a tuple's, or the one.
    fn elements_of(&mut self, ty: Ty) -> Vec<Ty> {
        let ty = self.zonk(ty);
        match self.types.kind(ty).clone() {
            TyKind::Adt(a, args)
                if prelude_name(&self.g.adts[a].name).starts_with("Tuple") && args.len() > 1 =>
            {
                args.iter().map(|t| self.zonk(*t)).collect()
            }
            _ => vec![ty],
        }
    }

    /// The variable that holds each of `elems` in the function being checked:
    /// its first parameter of the type.
    fn holders(&mut self, elems: &[Ty], span: Span) -> Vec<Option<String>> {
        let params: Vec<String> = self.decl.params.iter().map(|p| p.name.clone()).collect();
        let mut used = vec![false; params.len()];
        let mut out = Vec::new();
        for e in elems {
            let mut found = None;
            for (i, p) in params.iter().enumerate() {
                if used[i] || !self.var_visible(p) {
                    continue;
                }
                let var = Expr {
                    kind: ExprKind::Var(p.clone()),
                    span,
                };
                if let Ok(x) = self.expr(&var)
                    && self.zonk(x.ty) == *e
                {
                    used[i] = true;
                    found = Some(p.clone());
                    break;
                }
            }
            out.push(found);
        }
        out
    }

    /// `value`, bound to `?part` while `rest` is checked.
    /// Whether `ty` is a value of JavaScript's, outside of `std/js`.
    fn is_js_value(&self, ty: Ty) -> bool {
        self.decl.package != crate::js::PACKAGE
            && matches!(self.types.kind(self.shallow(ty)), TyKind::Adt(a, _)
                if self.g.adts[*a].name == crate::js::VALUE)
    }

    /// The function of `std/js` for a value of type `ty` that is copied as it
    /// is in memory, not by way of its JSON: many numbers, or bytes.
    fn js_copied(&self, ty: Ty) -> Option<&'static str> {
        match self.types.kind(ty) {
            _ if ty == Types::BYTES => Some("bytes"),
            TyKind::Adt(ARRAY, of) => match self.shallow(of[0]) {
                Types::FLOAT => Some("floats"),
                Types::INT => Some("ints"),
                _ => None,
            },
            _ => None,
        }
    }

    /// `x`, or nothing where what gives nothing (a function, an `if` without
    /// `else`, a `match` whose other arms do) ends with a call of JavaScript's
    /// (`{ chart.destroy() }`), whose value is let go of.
    fn js_let_go(&self, x: TExpr, ret: Ty) -> TExpr {
        if self.shallow(ret) != Types::UNIT || !self.is_js_value(x.ty) {
            return x;
        }
        TExpr {
            span: x.span,
            ty: Types::UNIT,
            kind: TExprKind::Block(vec![x], None),
        }
    }

    /// `v.name`, of a value of JavaScript's.
    fn js_member(&mut self, v: TExpr, name: &str, span: Span) -> Result<TExpr, CompileError> {
        let ex = |kind| Expr { kind, span };
        let part = ex(ExprKind::Var("?part".into()));
        let name = ex(ExprKind::Str(name.into()));
        let at = ex(ExprKind::Str(self.place(span)));
        let rest = ex(ExprKind::Call("std/js.member".into(), vec![part, name, at]));
        self.with_part(v, &rest)
    }

    /// `v.name(args)`, of a value of JavaScript's; `v.new(args)` is its
    /// `new v(args)`.
    fn js_call(
        &mut self,
        v: TExpr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let ex = |kind| Expr { kind, span };
        if let Some(a) = args
            .iter()
            .find(|a| matches!(a.kind, ExprKind::Labelled(..)))
        {
            return self.err(
                a.span,
                "a function of JavaScript's has no labelled arguments: an object is written `{ name: value }`",
            );
        }
        let args = args.iter().cloned().map(crate::js::given).collect();
        let args = ex(ExprKind::List(args));
        let part = ex(ExprKind::Var("?part".into()));
        let at = ex(ExprKind::Str(self.place(span)));
        let rest = if name == "new" {
            ExprKind::Call("std/js.made".into(), vec![part, args, at])
        } else {
            let name = ex(ExprKind::Str(name.into()));
            ExprKind::Call("std/js.invoked".into(), vec![part, name, args, at])
        };
        self.with_part(v, &ex(rest))
    }

    /// `x` as JavaScript is given it, a `js.Arg`: a value of its own as it is,
    /// a function as one it may call, and any other as JSON has it.
    fn js_given(&mut self, x: &Expr) -> Result<TExpr, CompileError> {
        let span = x.span;
        let ex = |kind| Expr { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.into()));
        let v = self.expr(x)?;
        let ty = self.known(v.ty, span)?;
        let by = match self.types.kind(ty).clone() {
            TyKind::Adt(a, _) if self.g.adts[a].name == "std/js.Arg" => return Ok(v),
            _ if self.is_js_value(ty) => "std/js.value",
            TyKind::Fn(params, ret, _) => {
                let first = params.first().copied();
                let rest = params.iter().skip(1).all(|p| self.is_js_value(*p));
                if !first.is_some_and(|p| !self.is_js_value(p) && self.unify(p, ret)) || !rest {
                    let n = self.name(ty);
                    return self.err(
                        span,
                        format!("JavaScript cannot be given a {n}: a function it calls takes the component's value, then what JavaScript calls it with, each a js.Value, and gives the component's next value, as in `fn clicked(self, event: js.Value) -> Chart`"),
                    );
                }
                let mut args = vec![var("?s")];
                for i in 1..params.len() {
                    let i = ex(ExprKind::Int(i as i64 - 1));
                    args.push(ex(ExprKind::Call(
                        "std/js.argument".into(),
                        vec![var("?a"), i],
                    )));
                }
                let call = ex(ExprKind::Lambda {
                    params: vec![("?s".into(), None, span), ("?a".into(), None, span)],
                    ret: None,
                    effects: Vec::new(),
                    body: Box::new(ex(ExprKind::Call("?part".into(), args))),
                });
                let rest = ex(ExprKind::Call("std/js.callback".into(), vec![call]));
                return self.with_part(v, &rest);
            }
            _ => match self.js_copied(ty) {
                Some("bytes") => "std/js.bytes",
                Some("floats") => "std/js.floats",
                Some(_) => "std/js.ints",
                None => "std/js.data",
            },
        };
        let rest = ex(ExprKind::Call(by.into(), vec![var("?part")]));
        self.with_part(v, &rest)
    }

    fn with_part(&mut self, value: TExpr, rest: &Expr) -> Result<TExpr, CompileError> {
        let span = value.span;
        self.cur.scopes.push(HashMap::new());
        let tmp = self.declare("?part", value.ty, false, span);
        let rest = self.expr(rest);
        self.cur.scopes.pop();
        let rest = rest?;
        Ok(TExpr {
            ty: rest.ty,
            span: rest.span,
            kind: TExprKind::Block(
                vec![TExpr {
                    kind: TExprKind::SetLocal(tmp, Box::new(value)),
                    ty: Types::UNIT,
                    span,
                }],
                Some(Box::new(rest)),
            ),
        })
    }

    /// Where `e` is in a page that gives back `elems`: which of them, and the
    /// way from it, through fields and the variants a `match` took apart.
    fn place_of(&mut self, e: &Expr, elems: &[Ty]) -> Option<(usize, Vec<PlaceStep>)> {
        match &e.kind {
            ExprKind::Field(base, field) => {
                let (i, mut steps) = self.place_of(base, elems)?;
                steps.push(PlaceStep::Field(field.clone()));
                Some((i, steps))
            }
            // (What `src/parts.rs` writes, to find what a row listens to: the
            // list that holds the row, and its key.)
            ExprKind::Call(f, xs) if f == "std/browser.g_row_in" && xs.len() == 5 => {
                let ExprKind::Lambda { params, body, .. } = &xs[4].kind else {
                    return None;
                };
                self.place_of_row(&params[0].0, &xs[3], body, elems)
            }
            ExprKind::Call(f, xs) if f == "?row" => {
                let [list, of] = xs.as_slice() else {
                    return None;
                };
                let ExprKind::Lambda { params, body, .. } = &of.kind else {
                    return None;
                };
                self.place_of_row(&params[0].0, list, body, elems)
            }
            ExprKind::Call(f, _) if f == GIVEN => None,
            ExprKind::Var(name) => {
                let from = self.taken_from.iter().rev().find(|(n, _)| n == name);
                if let Some((_, (mut of, ctor, i, n))) = from.cloned() {
                    while let ExprKind::Block(b) = &mut of.kind
                        && b.stmts.is_empty()
                        && let Some(tail) = b.tail.take()
                    {
                        of = *tail;
                    }
                    if matches!(&of.kind, ExprKind::Call(..)) {
                        return self.place_of(&of, elems);
                    }
                    let (at, mut steps) = self.place_of(&of, elems)?;
                    steps.push(PlaceStep::Case(ctor, i, n));
                    return Some((at, steps));
                }
                if !self.var_visible(name) {
                    return None;
                }
                let ty = self.expr(e).ok()?.ty;
                let ty = self.zonk(ty);
                elems.iter().position(|t| *t == ty).map(|i| (i, Vec::new()))
            }
            _ => None,
        }
    }

    /// The way to the element `name` of `list`, whose key is `key`.
    fn place_of_row(
        &mut self,
        name: &str,
        list: &Expr,
        key: &Expr,
        elems: &[Ty],
    ) -> Option<(usize, Vec<PlaceStep>)> {
        let ty = self.expr(list).ok()?.ty;
        let ty = self.zonk(ty);
        if !matches!(self.types.kind(ty), TyKind::Adt(ARRAY, _)) {
            return None;
        }
        let (i, mut steps) = self.place_of(list, elems)?;
        // (A list that is no part of the page's value has no way to it.)
        if steps.is_empty() {
            return None;
        }
        steps.push(PlaceStep::Row(name.to_string(), key.clone(), steps.len()));
        Some((i, steps))
    }

    /// Says why a part in a row, `arg`, cannot be put back, where it is one:
    /// its page gives the part's own next value, and `obj` is the row or in it.
    fn row_without_way(
        &mut self,
        obj: &Expr,
        arg: &Expr,
        elems: &[Ty],
        span: Span,
    ) -> Result<(), CompileError> {
        let mut root = obj;
        while let ExprKind::Field(of, _) = &root.kind {
            root = of;
        }
        let ExprKind::Var(name) = &root.kind else {
            return Ok(());
        };
        let from = self.taken_from.iter().rev().find(|(n, _)| n == name);
        let keyed = match from.map(|(_, (of, ..))| &of.kind) {
            Some(ExprKind::Call(f, xs)) if f == "?row" => !xs.is_empty(),
            _ => return Ok(()),
        };
        let part = self.expr(obj)?.ty;
        let part = self.zonk(part);
        let page = self.expr(arg)?.ty;
        let Some(m) = self.html_message(page, "Html") else {
            return Ok(());
        };
        if self.elements_of(m)[0] != part || elems.contains(&part) {
            return Ok(());
        }
        let t = self.name(part);
        self.err(
            span,
            if keyed {
                format!("this part gives the next {t}, and the list of this `$for` does not say where that is put back: loop over a list in the page's value (`self.rows`), or what `filter`, `sort_by`, `sort`, `reverse`, `take`, `skip` and `window` give of one")
            } else {
                format!("this part gives the next {t}, which is put back by its key: write one, as in `$for {name} in ... key {name}.id`")
            },
        )
    }

    /// Markup's `${p.confirm.view(...)}` in a page of `p`, where `confirm` is
    /// a part with operations of its own (its page is of itself): what its
    /// events give is put back where the part is. So is each argument the
    /// part gives back with itself. `None` where the hole is anything else.
    /// And `oninput=${f}`, where `f` gives only the value.
    fn placed(
        &mut self,
        callee: &str,
        arg: &Expr,
        span: Span,
    ) -> Result<Option<TExpr>, CompileError> {
        let ex = |kind| Expr { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.to_string()));
        let call = |f: &str, args: Vec<Expr>| ex(ExprKind::Call(f.to_string(), args));
        let lambda = |params: &[&str], body: Expr| {
            ex(ExprKind::Lambda {
                params: params.iter().map(|p| (p.to_string(), None, span)).collect(),
                ret: None,
                effects: Vec::new(),
                body: Box::new(body),
            })
        };
        let tuple = |mut xs: Vec<Expr>| {
            if xs.len() == 1 {
                xs.remove(0)
            } else {
                ex(ExprKind::Ctor(format!("Tuple{}", xs.len()), xs))
            }
        };
        let listens =
            callee == "std/browser.listener" || callee == "std/html.nodes" && listens(arg);
        let Some(page) = self.page_of() else {
            // (Where a part's page is drawn by its own code, `src/parts.rs`.)
            return if listens {
                self.listening(callee, arg, None, span)
            } else {
                Ok(None)
            };
        };
        let elems = self.elements_of(page);
        if callee == "std/html.on_typed" {
            if elems.len() == 1 {
                return Ok(None);
            }
            let f = self.expr(arg)?;
            let ty = self.zonk(f.ty);
            let gives = match self.types.kind(ty).clone() {
                TyKind::Fn(_, r, _) => Some(self.zonk(r)),
                _ => None,
            };
            let whole = match gives {
                Some(r) => self.whole_with(r, page, &elems, var("?x"), span)?,
                None => None,
            };
            let typed = match whole {
                Some(whole) => call(
                    "std/html.typed_in",
                    vec![var("?part"), lambda(&["?x"], whole)],
                ),
                None => call("std/html.typed_by", vec![var("?part")]),
            };
            return Ok(Some(self.with_part(f, &typed)?));
        }
        if listens {
            return self.listening(callee, arg, Some(page), span);
        }
        let ExprKind::Method(obj, _, args) = &arg.kind else {
            return Ok(None);
        };
        if args.iter().any(is_tell) && page != Types::UNIT {
            return self.placed_told(callee, arg, page, &elems, span);
        }
        if let Some((name, lists)) = self.given_by_part(obj) {
            return self.of_given(callee, arg, &name, &lists, &elems, span);
        }
        let (obj, key) = match &obj.kind {
            ExprKind::Call(n, xs) if n == crate::tags::KEY => (&xs[0], Some(&xs[1])),
            _ => (&**obj, None),
        };
        let told = self.told.take();
        let made = match &obj.kind {
            ExprKind::StructLit(of, fields) if fields.is_empty() => {
                Some((0, vec![PlaceStep::Made(of.clone(), obj.clone())]))
            }
            _ => None,
        };
        // A page that hears nothing holds no value to change.
        if made.is_some() && page == Types::UNIT {
            let value = self.expr(arg)?;
            let still = call("std/html.unit", vec![var("?part")]);
            let still = if callee.is_empty() {
                still
            } else {
                call(callee, vec![still])
            };
            return Ok(Some(self.with_part(value, &still)?));
        }
        let Some((root, mut steps)) = made.or_else(|| self.place_of(obj, &elems)) else {
            self.row_without_way(obj, arg, &elems, span)?;
            return Ok(None);
        };
        if let Some(k) = key {
            let Some(own) = key_of_part(obj, k) else {
                return self.err(
                    k.span,
                    "a part's `key` is worked out from the part it shows, as in `<Edit ${e} key=${e.id} />`".to_string(),
                );
            };
            steps.push(PlaceStep::Keyed("?of".into(), own, k.clone(), steps.len()));
        }
        if steps.is_empty() {
            return Ok(None);
        }
        let part_ty = self.expr(obj)?.ty;
        let part_ty = self.zonk(part_ty);
        let value = self.expr(arg)?;
        // In markup, what fills a hole; elsewhere, the page itself.
        let hole = |e: Expr| {
            if callee.is_empty() {
                e
            } else {
                call(callee, vec![e])
            }
        };
        let again = hole(var("?part"));
        let Some(m) = self.html_message(value.ty, "Html") else {
            return Ok(Some(self.with_part(value, &again)?));
        };
        let parts = self.elements_of(m);
        if parts[0] != part_ty {
            return Ok(Some(self.with_part(value, &again)?));
        }
        // Where the part is, then each argument it gives back.
        let mut places = vec![(root, steps)];
        let mut from = 0;
        for t in &parts[1..] {
            let mut found = None;
            while found.is_none() && from < args.len() {
                let ty = self.expr(&args[from])?.ty;
                if self.zonk(ty) == *t {
                    found = self.place_of(&args[from], &elems);
                }
                from += 1;
            }
            let Some(place) = found else {
                let t = self.name(*t);
                return self.err(
                    span,
                    format!("this part gives back a {t} it was given, so what it is given is a place in this page, as in `a.data`"),
                );
            };
            places.push(place);
        }
        let one = elems.len() == 1;
        let elem = |s: &str, i: usize| {
            if one {
                var(s)
            } else {
                ex(ExprKind::Field(Box::new(var(s)), i.to_string()))
            }
        };
        let given = |s: &str, i: usize| {
            if places.len() == 1 {
                var(s)
            } else {
                ex(ExprKind::Field(Box::new(var(s)), i.to_string()))
            }
        };
        // `set`: each value in its place, one after another.
        let set = |first: usize| {
            let let_ = |i: usize, value: Expr| Stmt::Let {
                name: format!("?e{i}"),
                mutable: false,
                ty: None,
                value,
                span,
            };
            let mut stmts: Vec<Stmt> = (0..elems.len()).map(|i| let_(i, elem("?s", i))).collect();
            for (k, (i, steps)) in places.iter().enumerate().skip(first) {
                stmts.push(let_(
                    *i,
                    put_at(var(&format!("?e{i}")), steps, given("?new", k), span),
                ));
            }
            let whole = tuple((0..elems.len()).map(|i| var(&format!("?e{i}"))).collect());
            lambda(
                &["?s", "?new"],
                ex(ExprKind::Block(Block {
                    stmts,
                    tail: Some(Box::new(whole)),
                    span,
                })),
            )
        };
        let holders = self.holders(&elems, span);
        let Some(now) = holders.iter().cloned().collect::<Option<Vec<String>>>() else {
            return self.err(
                span,
                "a part is placed in a function that has what the page gives back as parameters"
                    .to_string(),
            );
        };
        let whole = tuple(now.iter().map(|n| var(n)).collect());
        // A part is found again in what the page gives back when an answer
        // to what it asked comes (`html.placed_at`); one that also gives back
        // what it was given has no way back yet (SPEC §10.4).
        let placed = if places.len() == 1 {
            let (at, steps) = &places[0];
            let get = lambda(&["?s"], get_at(elem("?s", *at), steps, span));
            let at = place_name(steps, span);
            let (by, whole) = match told {
                Some(page) => ("std/html.placed_told", var(&page)),
                None => ("std/html.placed_at", whole),
            };
            call(by, vec![whole, var("?part"), get, set(0), at])
        } else {
            call("std/html.placed", vec![whole, var("?part"), set(0)])
        };
        // The keys of the rows on the way, as they are now.
        let keys: Vec<Stmt> = places
            .iter()
            .flat_map(|(_, steps)| steps)
            .filter_map(|s| match s {
                PlaceStep::Row(_, key, n) | PlaceStep::Keyed(_, _, key, n) => Some(Stmt::Let {
                    name: format!("?k{n}"),
                    mutable: false,
                    ty: None,
                    value: key.clone(),
                    span,
                }),
                _ => None,
            })
            .collect();
        let mut put = hole(placed);
        if !keys.is_empty() {
            put = ex(ExprKind::Block(Block {
                stmts: keys,
                tail: Some(Box::new(put)),
                span,
            }));
        }
        Ok(Some(self.with_part(value, &put)?))
    }

    /// Where the part `obj` is of what another part gives the page's function
    /// (`${fn(r) { <Row ${r} key=${r.id} /> }}`): the name it has there, and
    /// the lists the page gives that part.
    fn given_by_part(&self, obj: &Expr) -> Option<(String, Vec<Expr>)> {
        let of = match &obj.kind {
            ExprKind::Call(n, xs) if n == crate::tags::KEY => &xs[0],
            _ => obj,
        };
        let name = root_name(of)?;
        let (_, (from, ..)) = self.taken_from.iter().rev().find(|(n, _)| n == name)?;
        match &from.kind {
            ExprKind::Call(f, lists) if f == GIVEN => Some((name.to_string(), lists.clone())),
            _ => None,
        }
    }

    /// `placed`, where the part `arg` shows is of what another part gives,
    /// `name`: what its events give is put back by its key in the one of
    /// `lists` that holds such, as that of a row in a `$for` is.
    fn of_given(
        &mut self,
        callee: &str,
        arg: &Expr,
        name: &str,
        lists: &[Expr],
        elems: &[Ty],
        span: Span,
    ) -> Result<Option<TExpr>, CompileError> {
        let told = self.told.take();
        let ExprKind::Method(keyed, view, args) = &arg.kind else {
            unreachable!("a part's page")
        };
        let (obj, key) = match &keyed.kind {
            ExprKind::Call(n, xs) if n == crate::tags::KEY => (&xs[0], Some(&xs[1])),
            _ => (&**keyed, None),
        };
        let part = self.expr(obj)?.ty;
        let part = self.zonk(part);
        let page = self.expr(arg)?.ty;
        // (Only a part that gives its own next value has to be put back.)
        let own = match self.html_message(page, "Html") {
            Some(m) => self.elements_of(m)[0] == part,
            None => false,
        };
        if !own || elems.contains(&part) {
            return Ok(None);
        }
        let t = self.name(part);
        let Some(key) = key else {
            let of = crate::rows::way(obj).unwrap_or_default();
            return self.err(
                span,
                format!("this part gives the next {t}, which is put back by its key: write one, as in `<{t} ${{{of}}} key=${{{name}.id}} />`"),
            );
        };
        let var = Expr {
            kind: ExprKind::Var(name.to_string()),
            span,
        };
        let whole = self.expr(&var)?.ty;
        let whole = self.zonk(whole);
        let mut found: Vec<(String, &Expr)> = Vec::new();
        let (mut hidden, mut other) = (false, false);
        for l in lists {
            // (One of `worked_out` has no way.)
            let at = crate::rows::way(l);
            let mut reads = self.reads_through(l, name);
            if at.is_none() {
                l.clone().walk_mut(&mut |x| match &x.kind {
                    ExprKind::Var(v) => reads |= v == name,
                    // (A closure's parameter of that name is its own.)
                    ExprKind::Lambda { params, .. } if params.iter().any(|p| p.0 == name) => {
                        x.kind = ExprKind::Unit;
                    }
                    _ => {}
                });
            }
            if reads {
                hidden = true;
                continue;
            }
            let x = match self.expr(l) {
                Ok(x) => x,
                Err(e) if at.is_none() => return Err(e),
                Err(_) => continue,
            };
            let ty = self.zonk(x.ty);
            let holds = match self.types.kind(ty).clone() {
                TyKind::Adt(ARRAY, of) => self.zonk(of[0]) == whole,
                _ => false,
            };
            if !holds {
                continue;
            }
            match at {
                Some(at) if self.place_of(l, elems).is_some_and(|(_, s)| !s.is_empty()) => {
                    if found.iter().all(|(p, _)| *p != at) {
                        found.push((at, l));
                    }
                }
                _ => other = true,
            }
        }
        if hidden {
            return self.err(
                span,
                format!("this part gives the next {t}, and `{name}` is also what the page gives beside this function: give the function's parameter another name"),
            );
        }
        let list = match found.as_slice() {
            [(a, _)] if other => {
                return self.err(
                    span,
                    format!("this part gives the next {t}, and may be of `{a}` or of another list the page gives beside this function, which is not one in the page's value: it does not say in which that is put back"),
                );
            }
            [(_, l)] => (*l).clone(),
            [] => {
                return self.err(
                    span,
                    format!("this part gives the next {t}, and the page does not say where that is put back: beside this function, give a list in the page's value (`self.rows`), or what `filter`, `sort_by`, `sort`, `reverse`, `take` and `window` give of one"),
                );
            }
            [(a, _), (b, _), ..] => {
                return self.err(
                    span,
                    format!("this part gives the next {t}, and may be of `{a}` or of `{b}`, which the page gives beside this function: it does not say in which that is put back"),
                );
            }
        };
        let mut reads = false;
        key.clone().walk_mut(&mut |x| {
            reads |= matches!(&x.kind, ExprKind::Var(v) if v == name);
        });
        if !reads {
            return self.err(
                key.span,
                format!("a part's `key` is worked out from the part it shows, as in `<{t} ${{{name}}} key=${{{name}.id}} />`"),
            );
        }
        let of = Expr {
            kind: ExprKind::Lambda {
                params: vec![(name.to_string(), None, span)],
                ret: None,
                effects: Vec::new(),
                body: Box::new(key.clone()),
            },
            span,
        };
        let row = Expr {
            kind: ExprKind::Call("?row".into(), vec![list, of]),
            span,
        };
        let arg = Expr {
            kind: ExprKind::Method(Box::new(obj.clone()), view.clone(), args.clone()),
            span: arg.span,
        };
        self.taken_from
            .push((name.to_string(), (row, "Some".into(), 0, 1)));
        self.told = told;
        let placed = self.placed(callee, &arg, span);
        self.taken_from.pop();
        placed
    }

    /// Whether the way to `list` reads a variable `name`, of the list itself
    /// or of a list around it whose row it is in.
    fn reads_through(&self, list: &Expr, name: &str) -> bool {
        let mut at = root_name(list).map(str::to_string);
        let mut before = self.taken_from.len();
        while let Some(n) = at {
            if n == name {
                return true;
            }
            let Some(i) = self.taken_from[..before].iter().rposition(|(m, _)| *m == n) else {
                return false;
            };
            before = i;
            at = match &self.taken_from[i].1.0.kind {
                ExprKind::Call(f, xs) if f == "?row" => xs.first().and_then(root_name),
                ExprKind::Call(f, xs) if f == "std/browser.g_row_in" => {
                    xs.get(3).and_then(root_name)
                }
                _ => root_name(&self.taken_from[i].1.0),
            }
            .map(str::to_string);
        }
        false
    }

    /// `placed`, where `arg` gives the part functions to tell its page
    /// something with (`?tell`, see `tags::TELL`): each that gives the page's
    /// next value has the page be that, of the value it has when it is told.
    fn placed_told(
        &mut self,
        callee: &str,
        arg: &Expr,
        page: Ty,
        elems: &[Ty],
        span: Span,
    ) -> Result<Option<TExpr>, CompileError> {
        let ex = |kind| Expr { kind, span };
        let holder = self.holders(elems, span).remove(0);
        let Some(holder) = holder.filter(|_| elems.len() == 1) else {
            let page = self.name(page);
            return self.err(
                span,
                format!("what this part tells its page, or the events of what is put in it, change the page's value, and it is placed where no parameter is the page's {page}"),
            );
        };
        let ExprKind::Method(obj, view, args) = &arg.kind else {
            unreachable!("a part's page")
        };
        let level = format!("?page{}", self.outer.len());
        let mut given = Vec::new();
        for a in args {
            let (label, x) = match &a.kind {
                ExprKind::Labelled(l, x) => (Some(l), &**x),
                _ => (None, a),
            };
            let x = match &x.kind {
                ExprKind::Call(n, xs) if n == crate::tags::TELL => {
                    self.tells(&xs[0], &xs[1], page, &holder, &level)?
                }
                ExprKind::Call(n, xs) if n == crate::tags::CONTENT => put_in(xs, &level),
                // (What it is given may be of a list the page gives beside it.)
                ExprKind::Lambda {
                    params,
                    ret,
                    effects,
                    body,
                } if let ExprKind::Call(n, xs) = &body.kind
                    && n == crate::tags::CONTENT =>
                {
                    Expr {
                        kind: ExprKind::Lambda {
                            params: params.clone(),
                            ret: ret.clone(),
                            effects: effects.clone(),
                            body: Box::new(ex(ExprKind::Call(
                                OF_PAGE.into(),
                                vec![given_in(
                                    put_in(xs, &level),
                                    params,
                                    &xs[0],
                                    args,
                                    &self.decl.body,
                                    worked_out(args, &self.decl.body),
                                )],
                            ))),
                        },
                        span: x.span,
                    }
                }
                _ => x.clone(),
            };
            given.push(match label {
                Some(l) => ex(ExprKind::Labelled(l.clone(), Box::new(x))),
                None => x,
            });
        }
        let arg = Expr {
            kind: ExprKind::Method(obj.clone(), view.clone(), given),
            span: arg.span,
        };
        let of = self.expr(&ex(ExprKind::Call(
            "std/html.page_of".into(),
            vec![ex(ExprKind::Var(holder))],
        )))?;
        self.cur.scopes.push(HashMap::new());
        let tmp = self.declare(&level, of.ty, false, span);
        self.told = Some(level);
        let placed = self.placed(callee, &arg, span);
        self.told = None;
        self.cur.scopes.pop();
        let Some(placed) = placed? else {
            return self.err(
                span,
                "this part tells its page something, and is no part of the page's value: show one of the page's fields".to_string(),
            );
        };
        Ok(Some(TExpr {
            ty: placed.ty,
            span: placed.span,
            kind: TExprKind::Block(
                vec![TExpr {
                    kind: TExprKind::SetLocal(tmp, Box::new(of)),
                    ty: Types::UNIT,
                    span,
                }],
                Some(Box::new(placed)),
            ),
        }))
    }

    /// The nodes of `x`, checked once: a check of its own for the type would
    /// double at each part within a part. Refuses an array, as a part that
    /// takes one element is given no more.
    fn one_node(&mut self, x: &Expr) -> Result<TExpr, CompileError> {
        let nodes = self.expr(&put_nodes(x, false))?;
        // (A part's page, placed, is a block: one element.)
        if let TExprKind::Call(_, given) = &nodes.kind
            && let [given] = given.as_slice()
            && let ty = self.zonk(given.ty)
            && matches!(self.types.kind(ty), TyKind::Adt(ARRAY, _))
        {
            return self.err(
                x.span,
                "this part takes one element here, and this is an array of them: put them in one element".to_string(),
            );
        }
        Ok(nodes)
    }

    /// The function a part is given for `x`, which the page wrote.
    fn tells(
        &mut self,
        x: &Expr,
        no: &Expr,
        page: Ty,
        holder: &str,
        level: &str,
    ) -> Result<Expr, CompileError> {
        let span = x.span;
        let ex = |kind| Expr { kind, span };
        let closures = self.closures.len();
        // (Not run here: what it needs `Dom` for happens when it is told.)
        let probe = match &x.kind {
            ExprKind::Lambda { .. } => x.clone(),
            _ => ex(ExprKind::Lambda {
                params: Vec::new(),
                ret: None,
                effects: Vec::new(),
                body: Box::new(x.clone()),
            }),
        };
        let ty = self.expr(&probe)?.ty;
        self.closures.truncate(closures);
        let ty = self.zonk(ty);
        let TyKind::Fn(_, gives, _) = self.types.kind(ty).clone() else {
            unreachable!("a function")
        };
        let gives = self.zonk(gives);
        // One that gives nothing, or a function given on.
        if gives == Types::UNIT {
            return Ok(probe);
        }
        if gives != page {
            if !matches!(x.kind, ExprKind::Lambda { .. })
                && matches!(self.types.kind(gives), TyKind::Fn(..))
            {
                return Ok(x.clone());
            }
            let (gives, page) = (self.name(gives), self.name(page));
            return self.err(
                span,
                format!("what a part tells its page gives the page's value after it, a {page}, and this gives a {gives}"),
            );
        }
        let (ExprKind::Lambda { params, body, .. }, ExprKind::Lambda { params: takes, .. }) =
            (probe.kind, &no.kind)
        else {
            unreachable!("functions")
        };
        let params = if matches!(x.kind, ExprKind::Lambda { .. }) {
            params
        } else {
            takes.clone()
        };
        let op = ex(ExprKind::Lambda {
            params: vec![(holder.to_string(), None, span)],
            ret: None,
            effects: Vec::new(),
            body,
        });
        let tell = ex(ExprKind::Call(
            "std/html.tell".into(),
            vec![ex(ExprKind::Var(level.to_string())), op],
        ));
        Ok(ex(ExprKind::Lambda {
            params,
            ret: None,
            effects: Vec::new(),
            body: Box::new(tell),
        }))
    }

    /// `${browser.every(1000, Clock.tick)}` in a page: what it hears makes the
    /// next value from the one the page shows, as an event of its own does.
    /// `None` when `arg` is no `Listener`.
    fn listening(
        &mut self,
        callee: &str,
        arg: &Expr,
        page: Option<Ty>,
        span: Span,
    ) -> Result<Option<TExpr>, CompileError> {
        let ex = |kind| Expr { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.to_string()));
        let call = |f: &str, args: Vec<Expr>| ex(ExprKind::Call(f.to_string(), args));
        let value = self.expr(arg)?;
        let nodes = |e: Expr| {
            if callee == "std/html.nodes" {
                call(callee, vec![e])
            } else {
                e
            }
        };
        let mut ty = self.zonk(value.ty);
        let mut by = "std/browser.listening";
        if let TyKind::Adt(OPTION, args) = self.types.kind(ty).clone() {
            ty = self.zonk(args[0]);
            by = "std/browser.listening_if";
        }
        let of = match self.types.kind(ty).clone() {
            TyKind::Adt(a, args) if self.g.adts[a].name == "std/browser.Listener" => {
                self.zonk(args[0])
            }
            _ => return Ok(Some(self.with_part(value, &nodes(var("?part")))?)),
        };
        let page = page.unwrap_or(of);
        let elems = self.elements_of(page);
        let whole = self.whole_with(of, page, &elems, var("?x"), span)?;
        let holder = self.holders(&[of], span).remove(0);
        let (Some(whole), Some(now)) = (whole, holder) else {
            let (of, page) = (self.name(of), self.name(page));
            return self.err(
                span,
                format!("this gives the next {of}, and it is placed in a page that gives a {page}: place it in the page of a {of}, in a function that has it as a parameter"),
            );
        };
        let whole = ex(ExprKind::Lambda {
            params: vec![("?x".to_string(), None, span)],
            ret: None,
            effects: Vec::new(),
            body: Box::new(whole),
        });
        let heard = nodes(call(by, vec![var("?part"), var(&now), whole]));
        Ok(Some(self.with_part(value, &heard)?))
    }

    /// What a page gives back when an event gives only `x`, of type `ty`: the
    /// others as they are. `None` when `x` is all.
    fn whole_with(
        &mut self,
        ty: Ty,
        page: Ty,
        elems: &[Ty],
        x: Expr,
        span: Span,
    ) -> Result<Option<Expr>, CompileError> {
        let ex = |kind| Expr { kind, span };
        let whole = if ty == page {
            x
        } else if elems.len() > 1
            && let Some(i) = elems.iter().position(|e| *e == ty)
        {
            let holders = self.holders(elems, span);
            let mut all = Vec::new();
            for (j, h) in holders.into_iter().enumerate() {
                if j == i {
                    all.push(x.clone());
                } else if let Some(h) = h {
                    all.push(ex(ExprKind::Var(h)));
                } else {
                    return Ok(None);
                }
            }
            ex(ExprKind::Ctor(format!("Tuple{}", all.len()), all))
        } else {
            return Ok(None);
        };
        Ok(Some(whole))
    }

    /// `onclick=${x}` where `x` is only the new value, or one of those the
    /// page gives back.
    fn handled(&mut self, args: &[Expr], span: Span) -> Result<Option<TExpr>, CompileError> {
        let [event, value] = args else {
            return Ok(None);
        };
        let made = value;
        let ours = |e: &Expr| matches!(&e.kind, ExprKind::Var(v) if v == "?part");
        if ours(made)
            || matches!(&made.kind, ExprKind::Ctor(c, xs) if c.starts_with("Tuple") && xs.iter().any(ours))
        {
            return Ok(None);
        }
        let Some(page) = self.page_of() else {
            return Ok(None);
        };
        let elems = self.elements_of(page);
        if elems.len() == 1 {
            return Ok(None);
        }
        let x = self.expr(value)?;
        let ty = self.zonk(x.ty);
        let part = Expr {
            kind: ExprKind::Var("?part".into()),
            span,
        };
        let whole = self
            .whole_with(ty, page, &elems, part.clone(), span)?
            .unwrap_or(part);
        let on = Expr {
            kind: ExprKind::Ctor("std/html.On".into(), vec![event.clone(), whole]),
            span,
        };
        Ok(Some(self.with_part(x, &on)?))
    }

    /// Where `expected` is an `Html[M]` and `expr` is markup of another
    /// message type, the error at the innermost part of `expr` (an event's
    /// message, or a part placed in it) whose message type is not `M`.
    fn markup_message_error(&mut self, expected: Ty, expr: &TExpr) -> Option<CompileError> {
        let want = self.html_message(expected, "Html")?;
        let want_name = self.name(want);
        let (span, found) = self.markup_culprit(expr, &want_name)?;
        Some(CompileError::new(
            span,
            format!(
                "a message of type {found} in markup whose messages are {want_name}: this markup is an Html[{want_name}]"
            ),
        ))
    }

    /// The `M` of `std/html.{what}[M]`, if `ty` is one.
    fn html_message(&mut self, ty: Ty, what: &str) -> Option<Ty> {
        let ty = self.zonk(ty);
        let name = self.name(ty);
        if !name.starts_with(&format!("std/html.{what}[")) {
            return None;
        }
        match self.types.kind(ty).clone() {
            TyKind::Adt(_, args) => args.first().copied(),
            _ => None,
        }
    }

    /// The innermost `Attr[M]` or `Html[M]` in `e` whose `M` is not named
    /// `want`, first in the source: its span and its `M`.
    fn markup_culprit(&mut self, e: &TExpr, want: &str) -> Option<(Span, String)> {
        let mut children = Vec::new();
        for_each_child_ref(e, &mut |c| children.push(c));
        children.sort_by_key(|c| (c.span.line, c.span.col));
        for c in children {
            if let Some(found) = self.markup_culprit(c, want) {
                return Some(found);
            }
        }
        let m = self
            .html_message(e.ty, "Attr")
            .or_else(|| self.html_message(e.ty, "Html"))?;
        let found = self.name(m);
        (found != want && e.span.line > 0).then_some((e.span, found))
    }

    /// The common type of two branches, where `Never` defers to the other side.
    fn join(&mut self, a: Ty, b: Ty, span: Span) -> Result<Ty, CompileError> {
        if self.shallow(a) == Types::NEVER {
            return Ok(b);
        }
        if self.shallow(b) == Types::NEVER || self.unify(a, b) {
            return Ok(a);
        }
        let (x, y) = (self.name(a), self.name(b));
        self.err(span, format!("branches have different types: {x} and {y}"))
    }

    /// The type of `ty` must be known at this point (e.g. for field access).
    /// Converts an interpolated value to a `String`.
    fn stringify(&mut self, e: TExpr, span: Span) -> Result<TExpr, CompileError> {
        let t = self.known(e.ty, span)?;
        if t == Types::STRING {
            return Ok(e);
        }
        if t == Types::FLOAT || t == Types::FLOAT32 {
            // Written in Ayu, in the prelude.
            let name = if t == Types::FLOAT {
                "float_to_string"
            } else {
                "float32_to_string"
            };
            let fi = self.needs_prelude_fn(name, "a Float in a string", span)?;
            self.pending.push((fi, Vec::new(), span));
            return Ok(TExpr {
                kind: TExprKind::Call(Callee::Pending(self.pending.len() - 1), vec![e]),
                ty: Types::STRING,
                span,
            });
        }
        if t == Types::CHAR {
            return Ok(TExpr {
                kind: TExprKind::StrOp(StrOp::FromChar, vec![e]),
                ty: Types::STRING,
                span,
            });
        }
        if t != Types::INT && t != Types::BOOL {
            // By `Show`.
            if let Some(fi) = self.find_method(t, "to_string") {
                let n = self.g.sigs[fi].params.len();
                if n != 1 {
                    let t = self.name(t);
                    return self.err(
                        span,
                        format!("cannot turn a {t} into text: its to_string takes {} argument(s) besides self; text uses `fn to_string(self) -> String`", n.saturating_sub(1)),
                    );
                }
                let text = self.call_checked(fi, vec![e], span)?;
                self.expect(Types::STRING, &text, span)?;
                return Ok(text);
            }
            let n = self.name(t);
            if matches!(self.types.kind(t), TyKind::Fn(..)) {
                return self.err(span, format!("cannot turn a function ({n}) into text"));
            }
            if let Some(h) = self.secret_hint(t) {
                return self.err(span, format!("cannot turn a {n} into text: {h}"));
            }
            return self.err(
                span,
                format!("cannot turn a {n} into text: it does not implement trait 'Show'; add `impl Show for {n} {{ fn to_string(self) -> String = ... }}`"),
            );
        }
        Ok(TExpr {
            kind: TExprKind::ToStr(Box::new(e)),
            ty: Types::STRING,
            span,
        })
    }

    /// What the function being checked may not see of type `adt`: its
    /// hidden insides, if it belongs to another package.
    /// The prelude's `Duration` (an `Int` of nanoseconds once checked), or
    /// `Int` in a program without the prelude's.
    fn duration_ty(&mut self) -> Ty {
        let prelude = format!("{}Duration", crate::PRELUDE_PREFIX);
        match self
            .g
            .type_names
            .get(&prelude)
            .or_else(|| self.g.type_names.get("Duration"))
        {
            Some(&adt) if self.g.newtypes.contains(&adt) => {
                self.types.intern(TyKind::Adt(adt, Vec::new()))
            }
            _ => Types::INT,
        }
    }

    /// What builtin `b` takes: a `Duration` where the host takes
    /// nanoseconds.
    pub(crate) fn builtin_params(&mut self, b: Builtin) -> Vec<Ty> {
        let mut params = b.params();
        if matches!(b, Builtin::ClockSleep | Builtin::SetDeadline) {
            let last = params.len() - 1;
            params[last] = self.duration_ty();
        }
        params
    }

    fn foreign_insides(&self, adt: usize) -> Option<&Insides> {
        self.g.insides.get(&adt).filter(|ins| {
            if ins.prelude {
                !self.decl.prelude
            } else {
                ins.package != self.decl.package
            }
        })
    }

    /// An error if constructor `name` of `adt` is hidden here: the enum is
    /// opaque and belongs to another package.
    fn check_ctor_visible(&self, adt: usize, name: &str, span: Span) -> Result<(), CompileError> {
        match self.foreign_insides(adt) {
            Some(ins) if ins.opaque => {
                let owner = &self.g.adts[adt].name;
                self.err(
                    span,
                    format!("'{name}' is a constructor of '{owner}', which is opaque: it is hidden outside its package {:?}; use the package's functions", ins.package),
                )
            }
            _ => Ok(()),
        }
    }

    fn known(&mut self, ty: Ty, span: Span) -> Result<Ty, CompileError> {
        let ty = self.settled(ty);
        if matches!(self.types.kind(ty), TyKind::Var(_)) {
            let why = self.undecided(ty);
            return self.err(
                span,
                format!("the type of this value must be known here{why}; add a type annotation"),
            );
        }
        Ok(ty)
    }

    fn resolve(&mut self, t: &TypeExpr) -> Result<Ty, CompileError> {
        resolve_type(
            self.types,
            &self.g.adts,
            &self.g.type_names,
            &self.decl.package,
            &self.decl.generics,
            &self.decl.effect_params,
            &self.type_args,
            t,
        )
    }

    /// Fresh type arguments for ADT `adt`, plus its type applied to them.
    fn instantiate_adt(&mut self, adt: usize) -> (Vec<Ty>, Ty) {
        let caps = has_effect_param(&self.g.adts[adt]);
        let n = self.g.adts[adt].params.len();
        let args: Vec<Ty> = (0..n)
            .map(|i| {
                if caps && i == n - 1 {
                    self.eff_var()
                } else {
                    self.fresh()
                }
            })
            .collect();
        let ty = self.types.intern(TyKind::Adt(adt, args.clone()));
        (args, ty)
    }

    // ------------------------------------------------------ scopes

    /// `inner?`, as `{ let t = inner; match t { Ok(v) => v, Err(e) => return Err(e) } }`
    /// (or with `Some` / `None`). The match is checked like one in the source.
    fn try_expr(&mut self, inner: &Expr, span: Span) -> Result<TExpr, CompileError> {
        self.try_then(inner, span, None)
    }

    /// `inner?`, and with `then`, an arm whose pattern takes apart what
    /// `?` gives: `match inner { Ok(pattern) => body, Err(?e) => return
    /// Err(?e) }`, the `?` and the `match` in one.
    fn try_then(
        &mut self,
        inner: &Expr,
        span: Span,
        then: Option<&Arm>,
    ) -> Result<TExpr, CompileError> {
        let value = self.expr(inner)?;
        let ty = self.known(value.ty, span)?;
        let ret = self.shallow(self.cur.ret);
        let (adt, args) = match self.types.kind(ty) {
            TyKind::Adt(a, xs) if *a == RESULT || *a == OPTION => (*a, xs.clone()),
            _ => {
                let n = self.name(ty);
                return self.err(span, format!("`?` needs a Result or an Option, found {n}"));
            }
        };
        let ret_args = match self.types.kind(ret) {
            TyKind::Adt(a, xs) if *a == adt => Some(xs.clone()),
            _ => None,
        };
        let Some(ret_args) = ret_args else {
            let (what, wanted) = if adt == RESULT {
                let e = self.name(args[1]);
                ("an Err", format!("a Result[_, {e}]"))
            } else {
                ("None", "an Option".to_string())
            };
            let r = self.name(ret);
            return self.err(
                span,
                format!(
                    "`?` may return {what}, so the function must return {wanted}; it returns {r}"
                ),
            );
        };
        if adt == RESULT && !self.unify(args[1], ret_args[1]) {
            let (e, r) = (self.name(args[1]), self.name(ret));
            return self.err(
                span,
                format!("`?` passes on an error of type {e}, but the function returns {r}"),
            );
        }
        self.cur.scopes.push(HashMap::new());
        let tmp = self.declare("?tried", ty, false, span);
        let set = TExpr {
            kind: TExprKind::SetLocal(tmp, Box::new(value)),
            ty: Types::UNIT,
            span,
        };
        let ex = |kind| Expr { kind, span };
        let pat = |kind| Pattern { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.to_string()));
        let (got, body) = match then {
            Some(arm) => (arm.pat.clone(), arm.body.clone()),
            None => (pat(PatternKind::Bind("?v".into())), var("?v")),
        };
        let (ok, bad) = if adt == RESULT {
            (
                pat(PatternKind::Ctor("Ok".into(), vec![got])),
                (
                    pat(PatternKind::Ctor(
                        "Err".into(),
                        vec![pat(PatternKind::Bind("?e".into()))],
                    )),
                    ex(ExprKind::Ctor("Err".into(), vec![var("?e")])),
                ),
            )
        } else {
            (
                pat(PatternKind::Ctor("Some".into(), vec![got])),
                (
                    pat(PatternKind::Ctor("None".into(), Vec::new())),
                    ex(ExprKind::Ctor("None".into(), Vec::new())),
                ),
            )
        };
        let arms = vec![
            Arm {
                pat: ok,
                guard: None,
                body,
                span,
            },
            Arm {
                pat: bad.0,
                guard: None,
                body: ex(ExprKind::Return(Some(Box::new(bad.1)))),
                span,
            },
        ];
        let m = self.expr(&ex(ExprKind::Match(Box::new(var("?tried")), arms)));
        self.cur.scopes.pop();
        let m = m?;
        let ty = m.ty;
        Ok(TExpr {
            kind: TExprKind::Block(vec![set], Some(Box::new(m))),
            ty,
            span,
        })
    }

    /// `for p in xs { body }`. Over a channel, a loop of receives; over a
    /// list, a map or a range, the loop below, with the iterated value in
    /// the variable `?for`:
    ///
    /// ```text
    /// var ?rest = ?for                  // a map: ?for.entries()
    /// var ?going = true
    /// while ?going {
    ///   match ?rest {
    ///     Cons(p, ?tail) => { ?rest = ?tail; body; () }
    ///     Nil => ?going = false
    ///   }
    /// }
    /// ```
    ///
    /// and for a range, `var ?i = ?for.start; let ?end = ?for.end; while ?i <
    /// ?end { let p = ?i; ?i = ?i + 1; body; () }`: the end is read once, as an
    /// array's length is. A range written there (`a..b`) is not made: its
    /// ends go into `?from` and `?to`, and there is no `?for`.
    fn for_expr(
        &mut self,
        pat: &Pattern,
        iter: &Expr,
        body: &Block,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        fn irrefutable(p: &Pattern) -> bool {
            match &p.kind {
                PatternKind::Wild | PatternKind::Bind(_) => true,
                PatternKind::Ctor(name, subs) => is_tuple(name) && subs.iter().all(irrefutable),
                PatternKind::Struct(_, fields) => fields.iter().all(|(_, p, _)| irrefutable(p)),
                _ => false,
            }
        }
        if !irrefutable(pat) {
            return self.err(
                pat.span,
                "a `for` pattern must match every element: a name, `_`, or a tuple or struct pattern of those; match on the element in the body instead",
            );
        }
        let value = self.expr(iter)?;
        let ty = self.known(value.ty, iter.span)?;
        let kind = match self.types.kind(ty) {
            TyKind::Adt(a, xs) if *a == CHAN => Some(("chan", xs[0])),
            TyKind::Adt(a, _) => match prelude_name(&self.g.adts[*a].name) {
                "List" => Some(("list", ty)),
                "Array" if *a == ARRAY => Some(("array", ty)),
                "Bytes" if *a == BYTES => Some(("array", ty)),
                "Map" | "SortedMap" => Some(("map", ty)),
                "Slice" if self.g.adts[*a].name == self.slice_name() => Some(("slice", ty)),
                "Range" => Some(("range", ty)),
                _ => None,
            },
            _ => None,
        };
        let Some((kind, elem)) = kind else {
            let n = self.name(ty);
            return self.err(
                iter.span,
                format!(
                    "`for` iterates over a list, an array, a slice, a map, a range (`0..n`) or a channel, found {n}"
                ),
            );
        };
        let ex = |kind| Expr { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.to_string()));
        let wrap = |b: &Block| -> Expr {
            ex(ExprKind::Block(Block {
                stmts: vec![Stmt::Expr(ex(ExprKind::Block(b.clone())))],
                tail: Some(Box::new(ex(ExprKind::Unit))),
                span,
            }))
        };
        if kind == "chan" {
            if self.in_contract {
                return self.err(span, "channels are not allowed in contracts");
            }
            self.require(Effects::one(Effect::Spawn), "for", span)?;
            let tmps = [
                self.new_local(ty, None, span),
                self.new_local(Types::INT, None, span),
            ];
            self.cur.scopes.push(HashMap::new());
            let (name, body) = match &pat.kind {
                PatternKind::Bind(n) => (n.clone(), body.clone()),
                _ => {
                    // `for (a, b) in ch { body }`: `match ?item { (a, b) => body }`.
                    let arm = Arm {
                        pat: pat.clone(),
                        guard: None,
                        body: wrap(body),
                        span,
                    };
                    let m = ex(ExprKind::Match(Box::new(var("?item")), vec![arm]));
                    (
                        "?item".to_string(),
                        Block {
                            stmts: Vec::new(),
                            tail: Some(Box::new(m)),
                            span,
                        },
                    )
                }
            };
            let v = self.declare(&name, elem, false, span);
            let body = self.loop_body(&body);
            self.cur.scopes.pop();
            return Ok(TExpr {
                kind: TExprKind::ForChan {
                    chan: Box::new(value),
                    var: v,
                    tmps,
                    body: Box::new(body?),
                },
                ty: Types::UNIT,
                span,
            });
        }
        let mk = |kind| Pattern { kind, span };
        let let_ = |name: &str, mutable: bool, value: Expr| Stmt::Let {
            name: name.to_string(),
            mutable,
            ty: None,
            value,
            span,
        };
        let assign =
            |name: &str, value: Expr| ex(ExprKind::Assign(name.to_string(), Box::new(value)));
        let block = |stmts: Vec<Stmt>, tail: Expr| Block {
            stmts,
            tail: Some(Box::new(tail)),
            span,
        };
        // `for i in a..b`: the two ends go into variables, and no `Range` is
        // made.
        let literal = kind == "range"
            && matches!(&value.kind, TExprKind::Alloc { fields, .. } if fields.len() == 2);
        let looped = if kind != "list" {
            // A map's entries are an array, in key order.
            let over = if kind == "map" { "?entries" } else { "?for" };
            let field = |f: &str| ex(ExprKind::Field(Box::new(var("?for")), f.to_string()));
            let method = |m: &str, args: Vec<Expr>| {
                ex(ExprKind::Method(Box::new(var(over)), m.to_string(), args))
            };
            // A range counts from `start` to `end`; an array from 0 to its
            // length, and each element is `?get(?i)`.
            let (start, end, at) = if literal {
                (var("?from"), var("?to"), var("?i"))
            } else if kind == "range" {
                (field("start"), field("end"), var("?i"))
            } else if kind == "slice" {
                // A slice's own `len()` and `at(i)`: the index is in range.
                (
                    ex(ExprKind::Int(0)),
                    method("len", Vec::new()),
                    method("at", vec![var("?i")]),
                )
            } else {
                (
                    ex(ExprKind::Int(0)),
                    method("len", Vec::new()),
                    method("?get", vec![var("?i")]),
                )
            };
            let step = ex(ExprKind::Binary(
                BinOp::Add,
                Box::new(var("?i")),
                Box::new(ex(ExprKind::Int(1))),
            ));
            // `let p = ?i`, as a match so that `_` works too.
            let arm = Arm {
                pat: pat.clone(),
                guard: None,
                body: wrap(body),
                span,
            };
            let each = block(
                vec![Stmt::Expr(assign("?i", step))],
                ex(ExprKind::Match(Box::new(var("?at")), vec![arm])),
            );
            let each = Block {
                stmts: std::iter::once(let_("?at", false, at))
                    .chain(each.stmts)
                    .collect(),
                ..each
            };
            // The end is read once: what is walked does not change.
            let cond = ex(ExprKind::Binary(
                BinOp::Lt,
                Box::new(var("?i")),
                Box::new(var("?end")),
            ));
            let entries = (kind == "map").then(|| {
                let_(
                    "?entries",
                    false,
                    ex(ExprKind::Method(
                        Box::new(var("?for")),
                        "entries".into(),
                        Vec::new(),
                    )),
                )
            });
            block(
                entries
                    .into_iter()
                    .chain([let_("?i", true, start), let_("?end", false, end)])
                    .collect(),
                ex(ExprKind::While(Box::new(cond), Vec::new(), each)),
            )
        } else {
            // The list's own constructors: `Cons` and `Nil`, or the
            // prelude's under their prefixed names.
            let list_adt = match self.types.kind(ty) {
                TyKind::Adt(a, _) => Some(*a),
                _ => None,
            };
            let ctor = |short: &str| -> String {
                let variants = match list_adt.map(|a| &self.g.adts[a].kind) {
                    Some(AdtKind::Enum { variants }) => variants.as_slice(),
                    _ => &[],
                };
                variants
                    .iter()
                    .map(|v| v.name.clone())
                    .find(|n| prelude_name(n) == short)
                    .unwrap_or_else(|| short.to_string())
            };
            let list = var("?for");
            let cons = Arm {
                pat: mk(PatternKind::Ctor(
                    ctor("Cons"),
                    vec![pat.clone(), mk(PatternKind::Bind("?tail".into()))],
                )),
                guard: None,
                body: ex(ExprKind::Block(block(
                    vec![Stmt::Expr(assign("?rest", var("?tail")))],
                    wrap(body),
                ))),
                span,
            };
            let nil = Arm {
                pat: mk(PatternKind::Ctor(ctor("Nil"), Vec::new())),
                guard: None,
                body: assign("?going", ex(ExprKind::Bool(false))),
                span,
            };
            let step = ex(ExprKind::Match(Box::new(var("?rest")), vec![cons, nil]));
            block(
                vec![
                    let_("?rest", true, list),
                    let_("?going", true, ex(ExprKind::Bool(true))),
                ],
                ex(ExprKind::While(
                    Box::new(var("?going")),
                    Vec::new(),
                    block(Vec::new(), step),
                )),
            )
        };
        self.cur.scopes.push(HashMap::new());
        let set = |local, value: TExpr| TExpr {
            kind: TExprKind::SetLocal(local, Box::new(value)),
            ty: Types::UNIT,
            span,
        };
        let sets = match value.kind {
            TExprKind::Alloc { mut fields, .. } if literal => {
                let to = fields.pop().expect("a range's end");
                let from = fields.pop().expect("a range's start");
                let a = self.declare("?from", Types::INT, false, span);
                let b = self.declare("?to", Types::INT, false, span);
                vec![set(a, from), set(b, to)]
            }
            _ => {
                let tmp = self.declare("?for", ty, false, span);
                vec![set(tmp, value)]
            }
        };
        let looped = self.block(&looped);
        self.cur.scopes.pop();
        let looped = looped?;
        Ok(TExpr {
            kind: TExprKind::Block(sets, Some(Box::new(looped))),
            ty: Types::UNIT,
            span,
        })
    }

    /// The body of a loop, in which `break` and `continue` refer to it.
    /// `while cond invariant inv decreases m { body }`. The clauses are checked
    /// at run time, and `ayu check --verify` recognizes the checks:
    ///
    /// ```text
    /// ?started = false
    /// while { assert(inv); cond } {
    ///   ?m = m; assert(?m >= 0 && (!?started || ?m < ?prev)); ?prev = ?m; ?started = true
    ///   body
    /// }
    /// ```
    ///
    /// Each invariant holds whenever the condition is tested: on entry, and
    /// after each pass or `continue`.
    fn while_expr(
        &mut self,
        cond: &Expr,
        contracts: &[Contract],
        body: &Block,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let mk = |kind, ty, span| TExpr { kind, ty, span };
        let mut checks = Vec::new();
        let mut measure = None;
        for c in contracts {
            self.in_contract = true;
            let e = self.expr(&c.expr);
            self.in_contract = false;
            let e = e?;
            match c.kind {
                ContractKind::Invariant => {
                    self.expect(Types::BOOL, &e, c.expr.span)?;
                    let site = self
                        .sites
                        .id(SiteKind::Invariant, &self.decl.name, &c.text, c.span);
                    checks.push(mk(
                        TExprKind::Assert {
                            site,
                            cond: Box::new(e),
                            values: Vec::new(),
                        },
                        Types::UNIT,
                        c.span,
                    ));
                }
                _ => {
                    if measure.is_some() {
                        return self.err(c.span, "a loop has at most one `decreases` clause");
                    }
                    self.expect(Types::INT, &e, c.expr.span)?;
                    let site = self
                        .sites
                        .id(SiteKind::Decreases, &self.decl.name, &c.text, c.span);
                    measure = Some((site, e, c.span));
                }
            }
        }
        let cond_span = cond.span;
        let mut cond = self.expr(cond)?;
        self.expect(Types::BOOL, &cond, span)?;
        if !checks.is_empty() {
            cond = mk(
                TExprKind::Block(checks, Some(Box::new(cond))),
                Types::BOOL,
                cond_span,
            );
        }
        let mut body = self.loop_body(body)?;
        let Some((site, m, at)) = measure else {
            return Ok(mk(
                TExprKind::While(Box::new(cond), Box::new(body)),
                Types::UNIT,
                span,
            ));
        };
        let cur = self.new_local(Types::INT, None, at);
        let prev = self.new_local(Types::INT, None, at);
        let started = self.new_local(Types::BOOL, None, at);
        let local = |i, ty| mk(TExprKind::Local(i), ty, at);
        let set = |i, e: TExpr| mk(TExprKind::SetLocal(i, Box::new(e)), Types::UNIT, at);
        let bin = |op, l, r| {
            mk(
                TExprKind::Binary(op, Box::new(l), Box::new(r)),
                Types::BOOL,
                at,
            )
        };
        let ok = bin(
            BinOp::And,
            bin(
                BinOp::Ge,
                local(cur, Types::INT),
                mk(TExprKind::Int(0), Types::INT, at),
            ),
            bin(
                BinOp::Or,
                mk(
                    TExprKind::Unary(UnOp::Not, Box::new(local(started, Types::BOOL))),
                    Types::BOOL,
                    at,
                ),
                bin(BinOp::Lt, local(cur, Types::INT), local(prev, Types::INT)),
            ),
        );
        let check = vec![
            set(cur, m),
            mk(
                TExprKind::Assert {
                    site,
                    cond: Box::new(ok),
                    values: Vec::new(),
                },
                Types::UNIT,
                at,
            ),
            set(prev, local(cur, Types::INT)),
            set(started, mk(TExprKind::Bool(true), Types::BOOL, at)),
        ];
        let body_span = body.span;
        let body_ty = body.ty;
        body = mk(
            TExprKind::Block(check, Some(Box::new(body))),
            body_ty,
            body_span,
        );
        let start = set(started, mk(TExprKind::Bool(false), Types::BOOL, at));
        let lp = mk(
            TExprKind::While(Box::new(cond), Box::new(body)),
            Types::UNIT,
            span,
        );
        Ok(mk(
            TExprKind::Block(vec![start], Some(Box::new(lp))),
            Types::UNIT,
            span,
        ))
    }

    fn loop_body(&mut self, body: &Block) -> Result<TExpr, CompileError> {
        self.cur.loops.push(self.cur.school_depth);
        let body = self.block(body);
        self.cur.loops.pop();
        body
    }

    /// `t.1` on a tuple: `match t { (_, x, ..) => x }`.
    /// `id.0`, the value a newtype wraps: `match id { UserId(?element) =>
    /// ?element }`, which [`erase_newtypes`] makes `id` itself.
    fn newtype_field(
        &mut self,
        obj: TExpr,
        oty: Ty,
        adt: usize,
        field: &str,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let n = self.name(oty);
        if field != "0" {
            return self.err(
                span,
                format!("'{n}' is a newtype; `.0` reads the value it wraps, and it has no field '{field}'"),
            );
        }
        if let Some(ins) = self.foreign_insides(adt)
            && ins.opaque
        {
            let package = ins.package.clone();
            return self.err(
                span,
                format!("'{n}' is opaque, so the value it wraps is hidden outside its package {package:?}; use its methods"),
            );
        }
        self.cur.scopes.push(HashMap::new());
        let tmp = self.declare("?newtype", obj.ty, false, span);
        let set = TExpr {
            kind: TExprKind::SetLocal(tmp, Box::new(obj)),
            ty: Types::UNIT,
            span,
        };
        let ex = |kind| Expr { kind, span };
        let pat = |kind| Pattern { kind, span };
        let arm = Arm {
            pat: pat(PatternKind::Ctor(
                self.g.adts[adt].name.clone(),
                vec![pat(PatternKind::Bind("?element".into()))],
            )),
            guard: None,
            body: ex(ExprKind::Var("?element".into())),
            span,
        };
        let m = self.expr(&ex(ExprKind::Match(
            Box::new(ex(ExprKind::Var("?newtype".into()))),
            vec![arm],
        )));
        self.cur.scopes.pop();
        let m = m?;
        let ty = m.ty;
        Ok(TExpr {
            kind: TExprKind::Block(vec![set], Some(Box::new(m))),
            ty,
            span,
        })
    }

    fn tuple_field(&mut self, obj: TExpr, field: &str, span: Span) -> Result<TExpr, CompileError> {
        let TyKind::Adt(adt, args) = self.types.kind(self.shallow(obj.ty)) else {
            unreachable!("a tuple is an enum")
        };
        let (adt, n) = (*adt, args.len());
        let Some(i) = field.parse::<usize>().ok().filter(|i| *i < n) else {
            let t = self.name(obj.ty);
            return self.err(
                span,
                format!(
                    "a tuple of type {t} has the fields 0 to {}, not '{field}'",
                    n - 1
                ),
            );
        };
        self.cur.scopes.push(HashMap::new());
        let tmp = self.declare("?tuple", obj.ty, false, span);
        let set = TExpr {
            kind: TExprKind::SetLocal(tmp, Box::new(obj)),
            ty: Types::UNIT,
            span,
        };
        let ex = |kind| Expr { kind, span };
        let pat = |kind| Pattern { kind, span };
        let subs = (0..n)
            .map(|j| {
                pat(if j == i {
                    PatternKind::Bind("?element".into())
                } else {
                    PatternKind::Wild
                })
            })
            .collect();
        let arm = Arm {
            pat: pat(PatternKind::Ctor(self.g.adts[adt].name.clone(), subs)),
            guard: None,
            body: ex(ExprKind::Var("?element".into())),
            span,
        };
        let m = self.expr(&ex(ExprKind::Match(
            Box::new(ex(ExprKind::Var("?tuple".into()))),
            vec![arm],
        )));
        self.cur.scopes.pop();
        let m = m?;
        let ty = m.ty;
        Ok(TExpr {
            kind: TExprKind::Block(vec![set], Some(Box::new(m))),
            ty,
            span,
        })
    }

    /// For a fallible builtin, `{ let v = call; if failed() { Err(error()) } else { Ok(v) } }`;
    /// other calls are returned as they are.
    /// `sleep(d)`: `{ sleep(d); if cancelled() { Err("cancelled") } else
    /// { Ok(()) } }`. The host's sleep ends early when the task is cancelled.
    fn sleep_result(&mut self, call: TExpr, span: Span) -> TExpr {
        let e = |kind, ty| TExpr { kind, ty, span };
        let (cancel, ty) = self.cancellable(Types::UNIT, span);
        let ok = e(
            TExprKind::Alloc {
                tmp: cancel.result,
                tag: Some(0),
                fields: vec![e(TExprKind::Unit, Types::UNIT)],
            },
            ty,
        );
        let pick = e(
            TExprKind::If(
                Box::new(e(TExprKind::Cancelled(false), Types::BOOL)),
                cancel.err,
                Some(Box::new(ok)),
            ),
            ty,
        );
        e(TExprKind::Block(vec![call], Some(Box::new(pick))), ty)
    }

    fn net_result(&mut self, b: Builtin, call: TExpr, span: Span) -> TExpr {
        if b == Builtin::ClockSleep {
            return self.sleep_result(call, span);
        }
        if !b.fallible() {
            return call;
        }
        let e = |kind, ty| TExpr { kind, ty, span };
        let ok_ty = call.ty;
        let (set, value) = if ok_ty == Types::UNIT {
            (call, e(TExprKind::Unit, Types::UNIT))
        } else {
            let v = self.new_local(ok_ty, None, span);
            (
                e(TExprKind::SetLocal(v, Box::new(call)), Types::UNIT),
                e(TExprKind::Local(v), ok_ty),
            )
        };
        let ty = self
            .types
            .intern(TyKind::Adt(RESULT, vec![ok_ty, Types::STRING]));
        let make = |this: &mut Self, tag: i32, field: TExpr| {
            if tag == 1 {
                return this.make_err(ty, field, None, span);
            }
            TExpr {
                kind: TExprKind::Alloc {
                    tmp: this.new_local(ty, None, span),
                    tag: Some(tag),
                    fields: vec![field],
                },
                ty,
                span,
            }
        };
        let ok = make(self, 0, value);
        let failed = e(
            TExprKind::Call(Callee::Builtin(Builtin::NetFailed), Vec::new()),
            Types::BOOL,
        );
        let error = e(
            TExprKind::Call(Callee::Builtin(Builtin::NetError), Vec::new()),
            Types::STRING,
        );
        let err = make(self, 1, error);
        let pick = e(
            TExprKind::If(Box::new(failed), Box::new(err), Some(Box::new(ok))),
            ty,
        );
        e(TExprKind::Block(vec![set], Some(Box::new(pick))), ty)
    }

    /// Parameter types for checking a call's arguments: a function type with
    /// capability variables (`fn(T) -> U with e`) accepts a function with any
    /// capabilities, from which [`Self::bind_effects`] infers the variables.
    /// The open set names the callee's variables, only so that an error shows
    /// the type as the callee's signature writes it (`with e`).
    fn open_params(&mut self, params: &[Ty]) -> Vec<Ty> {
        params
            .iter()
            .map(|p| {
                self.types.map_effects(*p, &|e| {
                    if e.has_vars() {
                        e.concrete().union(Effects::open(e))
                    } else {
                        e
                    }
                })
            })
            .collect()
    }

    /// After a call's arguments are checked: binds each capability variable of
    /// function `fi` to the capabilities of the functions passed for it,
    /// wherever the variable is in a parameter's type (`with e` of the
    /// parameter, or of a function it takes or returns), checks each argument
    /// against its parameter with the variables bound, and returns what the
    /// call needs and its return type with the variables bound.
    fn bind_effects(
        &mut self,
        fi: usize,
        params: &[Ty],
        args: &[TExpr],
        ret: Ty,
    ) -> Result<(Effects, Ty), CompileError> {
        let none = [Effects::NONE; crate::effects::MAX_VARS];
        self.bind_effects_with(fi, params, args, ret, none)
    }

    /// [`Self::bind_effects`], the variables starting from `pre`: what the
    /// call's expected type gives them.
    fn bind_effects_with(
        &mut self,
        fi: usize,
        params: &[Ty],
        args: &[TExpr],
        ret: Ty,
        pre: [Effects; crate::effects::MAX_VARS],
    ) -> Result<(Effects, Ty), CompileError> {
        let sig = &self.g.sigs[fi];
        let declared = if observes_only(sig.decl) {
            Effects::NONE
        } else {
            sig.effects
        };
        let mut bound = pre;
        for (p, a) in params.iter().zip(args) {
            self.fix_wider(*p, a.ty, a.span);
        }
        for (p, a) in params.iter().zip(args) {
            self.collect_bounds(*p, a.ty, &mut bound);
        }
        // A variable that is what a struct given here stands for, whose own
        // is open (`Routes[_]`), is that open variable: the functions given
        // for it are added to it. One that only the result has
        // (`fn routes[e]() -> Routes[e]`) is a new open variable.
        let mut links = [None; crate::effects::MAX_VARS];
        for (p, a) in params.iter().zip(args) {
            self.eff_links(*p, a.ty, &mut links);
        }
        let span = args.first().map(|a| a.span).unwrap_or_default();
        for v in 0..crate::effects::MAX_VARS {
            if links[v].is_none()
                && bound[v].is_empty()
                && self.has_eff_param(ret, v)
                && !params
                    .iter()
                    .any(|p| self.writes_effects(*p, &|e| e.vars().any(|x| x == v)))
            {
                let t = self.eff_var();
                links[v] = self.open_eff_var(t);
            }
        }
        for v in 0..crate::effects::MAX_VARS {
            let Some(ev) = links[v] else { continue };
            self.add_lower(ev, bound[v], span);
            // A call that needs the variable fixes it.
            if declared.vars().any(|x| x == v) {
                let t = self.types.intern(TyKind::Var(ev));
                self.freeze(t);
                links[v] = None;
            }
            let t = self.types.intern(TyKind::Var(ev));
            match self.types.kind(self.shallow(t)).clone() {
                TyKind::Eff(e) => bound[v] = bound[v].union(e),
                _ => bound[v] = self.eff_vars[&ev].0,
            }
        }
        let subst = |e: Effects| e.vars().fold(e.concrete(), |acc, v| acc.union(bound[v]));
        for (p, a) in params.iter().zip(args) {
            if !self.writes_effects(*p, &|e| e.has_vars()) {
                continue;
            }
            let want = self.link_effects(*p, &links, &subst);
            if !self.sub(a.ty, want) {
                let (w, h) = (self.name(want), self.name(a.ty));
                return self.err(
                    a.span,
                    format!("type mismatch: expected {w}, found {h}, with the capability variables of '{}' bound to what this call gives them; a function type written without `with` is pure", as_called(&self.g.sigs[fi].decl.name)),
                );
            }
        }
        let needed = subst(declared);
        let ret = self.link_effects(ret, &links, &subst);
        Ok((needed, ret))
    }

    /// Adds to `bound` what the capability variables in `want` stand for in
    /// `have`, a value's type of the same shape. `want` is read as the callee
    /// writes it, here and in the two functions below: what its type
    /// parameters stand for in this call may name the caller's own capability
    /// variables, which have the same numbers.
    fn collect_bounds(
        &mut self,
        want: Ty,
        have: Ty,
        bound: &mut [Effects; crate::effects::MAX_VARS],
    ) {
        let have = self.shallow(have);
        match (self.types.kind(want).clone(), self.types.kind(have).clone()) {
            (TyKind::Fn(wp, wr, we), TyKind::Fn(hp, hr, he)) if wp.len() == hp.len() => {
                let extra = he.minus(we.concrete()).closed();
                for v in we.vars() {
                    bound[v] = bound[v].union(extra);
                }
                for (w, h) in wp.iter().zip(&hp) {
                    self.collect_bounds(*w, *h, bound);
                }
                self.collect_bounds(wr, hr, bound);
            }
            (TyKind::Adt(a, ws), TyKind::Adt(b, hs)) if a == b => {
                for (w, h) in ws.iter().zip(&hs) {
                    self.collect_bounds(*w, *h, bound);
                }
            }
            // What a struct's capability variable is (`Routes[e]` given a
            // `Routes[Net]`).
            (TyKind::Eff(we), TyKind::Eff(he)) => {
                let extra = he.minus(we.concrete()).closed();
                for v in we.vars() {
                    bound[v] = bound[v].union(extra);
                }
            }
            _ => {}
        }
    }

    /// A struct whose capability variable no one has fixed, given where the
    /// callee wants some capabilities beside its own variable
    /// (`Routes[Net, e]` given a `Routes[_]`): fixed to what it holds and
    /// those, so that `e` is the rest.
    fn fix_wider(&mut self, want: Ty, have: Ty, span: Span) {
        let have = self.shallow(have);
        match (self.types.kind(want).clone(), self.types.kind(have).clone()) {
            (TyKind::Eff(we), TyKind::Var(h))
                if we.has_vars() && !we.concrete().is_empty() && self.eff_vars.contains_key(&h) =>
            {
                self.add_lower(h, we.concrete(), span);
                self.freeze(have);
            }
            (TyKind::Adt(a, ws), TyKind::Adt(b, hs)) if a == b => {
                for (w, h) in ws.iter().zip(&hs) {
                    self.fix_wider(*w, *h, span);
                }
            }
            _ => {}
        }
    }

    /// The capability variables of a callee that stand for a struct's
    /// capability variable no one has fixed yet (`Routes[e]` given a
    /// `Routes[_]`): the open variable each is linked to.
    fn eff_links(&self, want: Ty, have: Ty, links: &mut [Option<u32>; crate::effects::MAX_VARS]) {
        let have = self.shallow(have);
        match (self.types.kind(want), self.types.kind(have)) {
            (TyKind::Eff(we), TyKind::Var(h)) if self.eff_vars.contains_key(h) => {
                if *we == Effects::var(we.vars().next().unwrap_or(0)) && we.has_vars() {
                    let v = we.vars().next().unwrap_or(0);
                    links[v].get_or_insert(*h);
                }
            }
            (TyKind::Adt(a, ws), TyKind::Adt(b, hs)) if a == b => {
                for (w, h) in ws.clone().iter().zip(hs.clone().iter()) {
                    self.eff_links(*w, *h, links);
                }
            }
            (TyKind::Fn(wp, wr, _), TyKind::Fn(hp, hr, _)) if wp.len() == hp.len() => {
                let (wp, hp, wr, hr) = (wp.clone(), hp.clone(), *wr, *hr);
                for (w, h) in wp.iter().zip(&hp) {
                    self.eff_links(*w, *h, links);
                }
                self.eff_links(wr, hr, links);
            }
            _ => {}
        }
    }

    /// `ty` with a capability variable that is exactly a struct's (`Eff(e)`)
    /// replaced by the open variable it is linked to, and the others by
    /// what `subst` makes of them.
    fn link_effects(
        &mut self,
        ty: Ty,
        links: &[Option<u32>; crate::effects::MAX_VARS],
        subst: &dyn Fn(Effects) -> Effects,
    ) -> Ty {
        match self.types.kind(ty).clone() {
            TyKind::Eff(e) => {
                if e.has_vars()
                    && e == Effects::var(e.vars().next().unwrap_or(0))
                    && let Some(v) = links[e.vars().next().unwrap_or(0)]
                {
                    return self.types.intern(TyKind::Var(v));
                }
                self.types.intern(TyKind::Eff(subst(e)))
            }
            TyKind::Adt(a, xs) => {
                let xs = xs
                    .iter()
                    .map(|x| self.link_effects(*x, links, subst))
                    .collect();
                self.types.intern(TyKind::Adt(a, xs))
            }
            TyKind::Fn(ps, r, e) => {
                let ps = ps
                    .iter()
                    .map(|x| self.link_effects(*x, links, subst))
                    .collect();
                let r = self.link_effects(r, links, subst);
                self.types.intern(TyKind::Fn(ps, r, subst(e)))
            }
            _ => ty,
        }
    }

    /// Whether `ty` has exactly the capability variable `v` as what a
    /// struct's stands for (`Routes[e]`).
    fn has_eff_param(&self, ty: Ty, v: usize) -> bool {
        match self.types.kind(ty) {
            TyKind::Eff(e) => *e == Effects::var(v),
            TyKind::Adt(_, xs) => xs.iter().any(|x| self.has_eff_param(*x, v)),
            TyKind::Fn(ps, r, _) => ps.iter().chain([r]).any(|x| self.has_eff_param(*x, v)),
            _ => false,
        }
    }

    /// Whether some function type in `ty` has capabilities that `f` picks.
    fn mentions_effects(&self, ty: Ty, f: &dyn Fn(Effects) -> bool) -> bool {
        match self.types.kind(self.shallow(ty)) {
            TyKind::Fn(ps, r, e) => {
                f(*e) || ps.iter().chain([r]).any(|t| self.mentions_effects(*t, f))
            }
            TyKind::Eff(e) => f(*e),
            TyKind::Adt(_, xs) => xs.iter().any(|t| self.mentions_effects(*t, f)),
            _ => false,
        }
    }

    /// [`Self::mentions_effects`] of a type as it is written: not of what its
    /// type parameters stand for.
    fn writes_effects(&self, ty: Ty, f: &dyn Fn(Effects) -> bool) -> bool {
        match self.types.kind(ty) {
            TyKind::Fn(ps, r, e) => {
                f(*e) || ps.iter().chain([r]).any(|t| self.writes_effects(*t, f))
            }
            TyKind::Eff(e) => f(*e),
            TyKind::Adt(_, xs) => xs.iter().any(|t| self.writes_effects(*t, f)),
            _ => false,
        }
    }

    /// Whether a value of type `have` fits where `want` is expected: the same
    /// type, except that a function may need fewer capabilities, and take a
    /// function that needs more. An open set (capabilities a call infers)
    /// fits any.
    fn sub(&mut self, have: Ty, want: Ty) -> bool {
        let (have, want) = (self.shallow(have), self.shallow(want));
        if have == want {
            return true;
        }
        match (self.types.kind(have).clone(), self.types.kind(want).clone()) {
            (TyKind::Fn(hp, hr, he), TyKind::Fn(wp, wr, we)) if hp.len() == wp.len() => {
                (we.is_open() || he.closed().minus(we).is_empty())
                    && wp.iter().zip(&hp).all(|(w, h)| self.sub(*w, *h))
                    && self.sub(hr, wr)
            }
            (TyKind::Adt(a, hs), TyKind::Adt(b, ws)) if a == b => hs
                .iter()
                .zip(&ws)
                .all(|(h, w)| self.sub(*h, *w) && self.sub(*w, *h)),
            _ => self.unify(have, want),
        }
    }

    /// Whether `ty` implements trait `ti`, one without type parameters: a
    /// type parameter by its bounds, a type by an impl. Types not yet known
    /// pass (they are checked once the function is instantiated).
    fn implements(&self, ty: Ty, ti: usize) -> bool {
        match self.types.kind(ty) {
            TyKind::Param(j) => self
                .bounds
                .get(*j as usize)
                .is_some_and(|b| b.iter().any(|a| a.trait_ == ti)),
            TyKind::Var(_) => true,
            _ => Head::of(self.types, ty).is_some_and(|h| self.g.impls_of.contains_key(&(ti, h))),
        }
    }

    /// Whether `f` succeeds; the solution of the inference variables stays
    /// as it was.
    fn trying(&mut self, f: impl FnOnce(&mut Self) -> bool) -> bool {
        let saved = self.vars.clone();
        let ok = f(self);
        self.vars = saved;
        ok
    }

    fn unify_all(&mut self, a: &[Ty], b: &[Ty]) -> bool {
        a.iter().zip(b).all(|(x, y)| self.unify(*x, *y))
    }

    /// Unifies impl `k` with the type `ty` and the trait's arguments
    /// `args`; the impl's type arguments, if it fits.
    fn fit_impl(&mut self, k: usize, ty: Ty, args: &[Ty]) -> Option<Vec<Ty>> {
        let imp = &self.g.impls[k];
        let (n, self_ty, iargs) = (imp.generics, imp.self_ty, imp.args.clone());
        let fresh: Vec<Ty> = (0..n).map(|_| self.fresh()).collect();
        let st = self.types.subst(self_ty, &fresh);
        if !self.unify(st, ty) {
            return None;
        }
        let iargs: Vec<Ty> = iargs.iter().map(|a| self.types.subst(*a, &fresh)).collect();
        self.unify_all(&iargs, args).then_some(fresh)
    }

    /// The impls of trait `ti` for `ty` that fit the arguments `args`.
    fn fitting_impls(&mut self, ti: usize, ty: Ty, args: &[Ty]) -> Vec<usize> {
        let Some(head) = Head::of(self.types, ty) else {
            return Vec::new();
        };
        let all = self
            .g
            .impls_of
            .get(&(ti, head))
            .cloned()
            .unwrap_or_default();
        all.into_iter()
            .filter(|&k| self.trying(|c| c.fit_impl(k, ty, args).is_some()))
            .collect()
    }

    /// The arguments of the bounds of trait `ti` on the function's type
    /// parameters whose type is `ty`, in this instance, that fit `args`.
    fn fitting_bounds(&mut self, ti: usize, ty: Ty, args: &[Ty]) -> Vec<Vec<Ty>> {
        let mut found: Vec<Vec<Ty>> = Vec::new();
        for (j, bounds) in self.bounds.clone().iter().enumerate() {
            let Some(&t) = self.type_args.get(j) else {
                continue;
            };
            let here = self.types.intern(TyKind::Param(j as u32));
            if t != ty && here != ty {
                continue;
            }
            for b in bounds.iter().filter(|b| b.trait_ == ti) {
                let a: Vec<Ty> = b
                    .args
                    .iter()
                    .map(|x| self.types.subst(*x, &self.type_args))
                    .collect();
                if !found.contains(&a) && self.trying(|c| c.unify_all(&a, args)) {
                    found.push(a);
                }
            }
        }
        found
    }

    /// How `ty` implements the generic trait `ti` with the arguments `args`,
    /// which may still be open: by a bound of the function's type parameter
    /// or by an impl. Where exactly one way fits, `args` are unified with
    /// its arguments, so a call's type arguments can follow from its bounds.
    /// In an instance, a bound of the type parameter `ty` stands for decides
    /// between the impls (`x.hole()`, with `x: H` and `H: Hole[Part]`).
    fn fit(&mut self, ty: Ty, ti: usize, args: &[Ty]) -> Fit {
        let ty = self.zonk(ty);
        let shown = |c: &mut Self, a: &[Ty]| {
            let app = TraitApp {
                trait_: ti,
                args: a.to_vec(),
            };
            show_trait(c.types, &c.g.adts, &c.g.traits, &c.decl.generics, &app)
        };
        match self.types.kind(ty) {
            TyKind::Var(_) => Fit::Unknown,
            TyKind::Param(_) => {
                let found = self.fitting_bounds(ti, ty, args);
                match found.as_slice() {
                    [] => Fit::No,
                    [one] => {
                        let one = one.clone();
                        self.unify_all(&one, args);
                        Fit::One
                    }
                    _ => Fit::Many(found.iter().map(|a| (shown(self, a), None)).collect()),
                }
            }
            _ => {
                if self.concrete
                    && let [one] = self.fitting_bounds(ti, ty, args).as_slice()
                {
                    let one = one.clone();
                    self.unify_all(&one, args);
                }
                match self.fitting_impls(ti, ty, args).as_slice() {
                    [] => Fit::No,
                    [k] => {
                        self.fit_impl(*k, ty, args);
                        Fit::One
                    }
                    ks => Fit::Many(
                        ks.iter()
                            .map(|&k| {
                                let i = &self.g.impls[k];
                                (i.shown.clone(), Some(i.span.line))
                            })
                            .collect(),
                    ),
                }
            }
        }
    }

    /// Decides what the bounds of `fi` on generic traits say about the type
    /// arguments `targs` of a call: the first bound that does not hold, and
    /// how, and the number of bounds that decide nothing yet. One bound may
    /// decide what another needs, in whatever order the function lists them,
    /// so they are read again as long as that number falls.
    fn bound_fits(&mut self, fi: usize, targs: &[Ty]) -> (Option<(usize, TraitApp, Fit)>, usize) {
        let bounds = self.g.sigs[fi].bounds.clone();
        self.solve_bounds(&bounds, targs, 0)
    }

    /// The same for `bounds`, those of a function or of an impl.
    fn solve_bounds(
        &mut self,
        bounds: &[Vec<TraitApp>],
        targs: &[Ty],
        depth: usize,
    ) -> (Option<(usize, TraitApp, Fit)>, usize) {
        let mut left = usize::MAX;
        loop {
            let mut open = 0;
            let mut unclear = None;
            for (i, traits) in bounds.iter().enumerate() {
                for b in traits {
                    if self.g.traits[b.trait_].generics.is_empty() {
                        continue;
                    }
                    let args: Vec<Ty> =
                        b.args.iter().map(|a| self.types.subst(*a, targs)).collect();
                    let fit = self.fit(targs[i], b.trait_, &args);
                    match fit {
                        Fit::One => open += self.follow(targs[i], b.trait_, &args, depth),
                        Fit::Unknown => open += 1,
                        Fit::No | Fit::Many(_) => {
                            let never = matches!(fit, Fit::No);
                            let app = TraitApp {
                                trait_: b.trait_,
                                args: args.iter().map(|a| self.zonk(*a)).collect(),
                            };
                            if never {
                                return (Some((i, app, fit)), open);
                            }
                            open += 1;
                            unclear.get_or_insert((i, app, fit));
                        }
                    }
                }
            }
            if open == 0 || open >= left {
                return (unclear, open);
            }
            left = open;
        }
    }

    /// Decides what the bounds of the impl by which `ty` implements the
    /// generic trait `ti` say: `impl[T: Item[R], R] Args[R] for Box[T]`. The
    /// number of those that decide nothing yet. (One that cannot hold is
    /// [`Self::unmet_inside`]'s.)
    fn follow(&mut self, ty: Ty, ti: usize, args: &[Ty], depth: usize) -> usize {
        // (A type that holds itself in a larger one has no end.)
        if depth > 16 {
            return 0;
        }
        let ty = self.zonk(ty);
        let [k] = self.fitting_impls(ti, ty, args)[..] else {
            return 0;
        };
        let bounds = self.g.impls[k].bounds.clone();
        if bounds.iter().flatten().all(|b| b.args.is_empty()) {
            return 0;
        }
        match self.fit_impl(k, ty, args) {
            Some(targs) => self.solve_bounds(&bounds, &targs, depth + 1).1,
            None => 0,
        }
    }

    /// `ty` implements the trait of `app` by an impl that asks something of
    /// its own type parameters: `impl[T: Name] Name for List[T]`. The first
    /// type in it that lacks what is asked, at any depth, and that trait.
    fn unmet_inside(&mut self, ty: Ty, app: &TraitApp, depth: usize) -> Option<(Ty, TraitApp)> {
        let [k] = self.fitting_impls(app.trait_, ty, &app.args)[..] else {
            return None;
        };
        let bounds = self.g.impls[k].bounds.clone();
        // (A type that holds itself in a larger one has no end.)
        if depth > 16 || bounds.iter().all(Vec::is_empty) {
            return None;
        }
        let targs = self.fit_impl(k, ty, &app.args)?;
        if let (Some((i, app, Fit::No)), _) = self.solve_bounds(&bounds, &targs, depth) {
            return Some((self.zonk(targs[i]), app));
        }
        for (i, traits) in bounds.iter().enumerate() {
            let t = self.zonk(targs[i]);
            if matches!(self.types.kind(t), TyKind::Var(_)) {
                continue;
            }
            for b in traits {
                // What holds a `PII` or a `Secret` has its own error.
                if personal::pii_free(self.g) == Some(b.trait_) {
                    continue;
                }
                let args: Vec<Ty> = b
                    .args
                    .iter()
                    .map(|a| self.types.subst(*a, &targs))
                    .collect();
                let app = TraitApp {
                    trait_: b.trait_,
                    args: args.iter().map(|a| self.zonk(*a)).collect(),
                };
                if app.args.is_empty() && !self.implements(t, app.trait_) {
                    return Some((t, app));
                }
                if let Some(found) = self.unmet_inside(t, &app, depth + 1) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// The error for what [`Self::unmet_inside`] found in the type argument
    /// `args[i]` of a call, whose bound is `app`.
    fn inside_error<T>(
        &mut self,
        fi: usize,
        args: &[Ty],
        i: usize,
        app: &TraitApp,
        (lacks, asked): (Ty, TraitApp),
        span: Span,
    ) -> Result<T, CompileError> {
        let callee = &self.g.sigs[fi].decl;
        let n = self.name(lacks);
        if let Some(m) =
            markup_value_error(&callee.name, &n).or_else(|| for_input_error(&callee.name, &n))
        {
            return self.err(span, m);
        }
        let who = match &callee.owner {
            Some(o) => format!("the method '{}'", o.method),
            None => format!("'{}'", callee.name),
        };
        let param = &callee.generics[i];
        let whole = self.name(args[i]);
        let shown = |app: &TraitApp| {
            show_trait(
                self.types,
                &self.g.adts,
                &self.g.traits,
                &self.decl.generics,
                app,
            )
        };
        let (tr, outer) = (shown(&asked), shown(app));
        let hint = match self.secret_hint(lacks) {
            Some(h) => format!(": {h}"),
            None => self.unmet_hint(asked.trait_, &tr, lacks),
        };
        self.err(
            span,
            format!(
                "type {n} does not implement trait '{tr}', so {whole} does not implement '{outer}', which {who} needs for {param}{hint}"
            ),
        )
    }

    /// What to do where type `on` does not implement trait `ti`, written
    /// `tr`, and what the trait's doc comment says first.
    fn unmet_hint(&mut self, ti: usize, tr: &str, on: Ty) -> String {
        let n = self.name(on);
        let t = &self.g.traits[ti];
        let outside = |name: &str, prelude: bool| {
            let path = name.rsplit_once(['.', ':']).map_or("", |(path, _)| path);
            prelude || path.starts_with("std/") || crate::parser::is_remote(path)
        };
        // An impl belongs with the trait or with the type: where neither is
        // the program's, it has no place to write one.
        let theirs = match self.types.kind(on) {
            TyKind::Adt(a, _) => {
                let name = &self.g.adts[*a].name;
                outside(name, self.g.prelude_types.contains(a))
                    || BUILT_IN_TYPES.contains(&name.as_str())
            }
            _ => true,
        };
        let how = match self.types.kind(on) {
            TyKind::Param(_) => {
                format!("; add the bound to this function's type parameter: `[{n}: {tr}]`")
            }
            // (No impl can be for one.)
            TyKind::Fn(..) => String::new(),
            _ if theirs && outside(&t.name, t.prelude) => String::new(),
            _ => format!("; add `impl {tr} for {n} {{ ... }}`"),
        };
        if t.about.is_empty() {
            how
        } else {
            format!("{how} ('{}': {})", t.name, t.about)
        }
    }

    /// The error for a bound on a generic trait that a call's type argument
    /// does not meet, or meets more than one way.
    fn bound_error<T>(
        &mut self,
        fi: usize,
        args: &[Ty],
        i: usize,
        app: &TraitApp,
        fit: Fit,
        span: Span,
    ) -> Result<T, CompileError> {
        let n = self.name(args[i]);
        let callee = &self.g.sigs[fi].decl;
        let who = match &callee.owner {
            Some(o) => format!("the method '{}'", o.method),
            None => format!("'{}'", callee.name),
        };
        let param = callee.generics[i].clone();
        let tr = show_trait(
            self.types,
            &self.g.adts,
            &self.g.traits,
            &self.decl.generics,
            app,
        );
        let name = &self.g.traits[app.trait_].name;
        match fit {
            Fit::Many(ways) => {
                let listed: Vec<String> = ways
                    .iter()
                    .map(|(w, line)| match line {
                        Some(l) => format!("'{w}' (line {l})"),
                        None => format!("'{w}'"),
                    })
                    .collect();
                let first = &ways[0].0;
                let call = match &callee.owner {
                    Some(o) => format!("the method '{}'", o.method),
                    None => format!("the call of '{}'", callee.name),
                };
                self.err(
                    span,
                    format!(
                        "{call} is ambiguous: type {n} implements trait '{name}' more than one way ({}); say which with a type annotation, or call it from a function bounded by the one you mean, such as `[T: {first}]`",
                        listed.join(", ")
                    ),
                )
            }
            _ if markup_value_error(&callee.name, &n).is_some() => {
                let m = markup_value_error(&callee.name, &n).unwrap_or_default();
                self.err(span, m)
            }
            _ if for_input_error(&callee.name, &n).is_some() => {
                let m = for_input_error(&callee.name, &n).unwrap_or_default();
                self.err(span, m)
            }
            _ => {
                let hint = self.unmet_hint(app.trait_, &tr, args[i]);
                self.err(
                    span,
                    format!("type {n} does not implement trait '{tr}', which {who} needs for {param}{hint}"),
                )
            }
        }
    }

    /// A call of a generic trait's own method, once the type it is called
    /// on is known: the function of the impl it means, with that impl's
    /// type arguments (a default stays the trait's function).
    fn dispatch(&mut self, fi: usize, args: Vec<Ty>) -> (usize, Vec<Ty>) {
        let Some(ti) = self.g.sigs[fi].of_trait else {
            return (fi, args);
        };
        let n = self.g.traits[ti].generics.len();
        if n == 0 || Head::of(self.types, args[0]).is_none() {
            return (fi, args);
        }
        let Some(method) = self.g.sigs[fi]
            .decl
            .owner
            .as_ref()
            .map(|o| o.method.clone())
        else {
            return (fi, args);
        };
        let [k] = self.fitting_impls(ti, args[0], &args[1..=n])[..] else {
            return (fi, args);
        };
        let Some(fresh) = self.fit_impl(k, args[0], &args[1..=n]) else {
            return (fi, args);
        };
        let Some(&(_, target)) = self.g.impls[k].methods.iter().find(|(m, _)| *m == method) else {
            return (fi, args);
        };
        if target == fi || self.g.sigs[target].decl.generics.len() != fresh.len() {
            return (fi, args);
        }
        let targs = fresh.iter().map(|t| self.zonk(*t)).collect();
        (target, targs)
    }

    /// Adds a call of `fi` with the type arguments `targs` to those to
    /// instantiate, and infers what its bounds decide now, so that the rest
    /// of the body sees it (`x.hole()`, with `x: H` and `H: Hole[Part]`, is
    /// a `Part`); returns its index.
    /// The body of a function a test mocks, in place of its own (see
    /// [`MockOp`]): `if slot holds f { f(params) } else { real(params) }`,
    /// where `real` is its own body, the function's instance of one type
    /// argument. So whoever calls it, and however (by name, as a value, in
    /// a task), the replacement runs while there is one; and what the
    /// compiler works out of a function's body (the range of what it
    /// returns, the arguments it only borrows) is of this one.
    fn mock_guard(&mut self, k: u32) -> TExpr {
        let span = self.decl.body.span;
        let ret = self.cur.ret;
        let params = self.params.clone();
        let effects = self.g.sigs[self.fi].effects;
        let fty = self.types.intern(TyKind::Fn(params.clone(), ret, effects));
        let x = |kind, ty| TExpr { kind, ty, span };
        let args = || -> Vec<TExpr> {
            params
                .iter()
                .enumerate()
                .map(|(i, t)| x(TExprKind::Local(i as u32), *t))
                .collect()
        };
        let real = self.push_call(self.fi, vec![Types::UNIT], span);
        let tmp = self.new_local(fty, None, span);
        let replaced = TExprKind::CallClosure {
            callee: Box::new(x(TExprKind::Mock(MockOp::Get(k), Vec::new()), fty)),
            args: args(),
            tmp,
        };
        x(
            TExprKind::If(
                Box::new(x(
                    TExprKind::Mock(MockOp::IsSet(k), Vec::new()),
                    Types::BOOL,
                )),
                Box::new(x(replaced, ret)),
                Some(Box::new(x(
                    TExprKind::Call(Callee::Pending(real), args()),
                    ret,
                ))),
            ),
            ret,
        )
    }

    /// `mock(target, replacement)` (SPEC §12.2): from here to the end of
    /// the test's run, a call of `target` calls `replacement`, which has
    /// its type; a call of `target` written in `replacement` calls the
    /// real one.
    fn mock_call(&mut self, args: &[Expr], span: Span) -> Result<TExpr, CompileError> {
        let [target, replacement] = args else {
            return self.err(
                span,
                "mock takes the function to replace and what replaces it: `mock(send_mail, fn(to, body) { ... })`",
            );
        };
        self.require(Effects::one(Effect::Test), "mock", span)?;
        if let ExprKind::Var(n) = &target.kind
            && self.var_visible(n)
        {
            return self.err(
                target.span,
                format!("'{n}' is a variable: a test mocks a function it names, not one a variable holds"),
            );
        }
        let Some(fi) = mock_target(self.g, self.decl, target).filter(|&fi| self.visible(fi)) else {
            let what = match &target.kind {
                ExprKind::Var(n) if Builtin::ALL.iter().any(|b| b.source_name() == n) => {
                    format!("'{n}' is built into the language, which a test does not mock")
                }
                _ => "mock's first argument names the function to replace, the program's own or a `pub` one of another package: `mock(send_mail, ...)` or `mock(Client.send, ...)`".to_string(),
            };
            return self.err(target.span, what);
        };
        let sig = &self.g.sigs[fi];
        if let Err(why) = mockable(sig) {
            let name = prelude_name(&sig.decl.name).to_string();
            return self.err(target.span, format!("'{name}' {why}"));
        }
        let fty = self
            .types
            .intern(TyKind::Fn(sig.params.clone(), sig.ret, sig.effects));
        let outer = self.mock_real.replace(fi);
        let checked = self.expr_with(replacement, Some(fty));
        self.mock_real = outer;
        let replacement_t = checked?;
        self.expect(fty, &replacement_t, replacement.span)?;
        let Some(&k) = self.g.mocks.get(&fi) else {
            // In a build without tests, where nothing calls it.
            debug_assert!(!self.g.mocking);
            return Ok(TExpr {
                kind: TExprKind::Block(Vec::new(), None),
                ty: Types::UNIT,
                span,
            });
        };
        Ok(TExpr {
            kind: TExprKind::Mock(MockOp::Set(k), vec![replacement_t]),
            ty: Types::UNIT,
            span,
        })
    }

    fn push_call(&mut self, fi: usize, targs: Vec<Ty>, span: Span) -> usize {
        if self.concrete
            && let Some(before) = self.decided.get(&(self.fi, span, fi)).cloned()
        {
            for (t, b) in targs.iter().zip(before) {
                let b = self.types.subst(b, &self.type_args);
                self.unify(*t, b);
            }
        }
        // The real function a mock replaces, called from the replacement:
        // its instance of one type argument, which no other has.
        let targs = if self.mock_real == Some(fi) && targs.is_empty() {
            vec![Types::UNIT]
        } else {
            targs
        };
        self.bound_fits(fi, &targs);
        self.pending.push((fi, targs, span));
        self.pending.len() - 1
    }

    /// The method `name` of values of type `ty`: from an impl or a trait's
    /// default, or for a type parameter, from the traits it is bounded by.
    fn find_method(&self, ty: Ty, name: &str) -> Option<usize> {
        let fi = match self.types.kind(ty) {
            TyKind::Param(j) => self.bound_fn(*j as usize, name)?,
            _ => self
                .g
                .methods
                .get(&(Head::of(self.types, ty)?, name.to_string()))?
                .pick(),
        };
        let has_self = self.g.sigs[fi]
            .decl
            .owner
            .as_ref()
            .is_some_and(|o| o.has_self);
        has_self.then_some(fi)
    }

    /// The function `name` of a trait the type parameter `j` is bounded by.
    fn bound_fn(&self, j: usize, name: &str) -> Option<usize> {
        self.bounds.get(j)?.iter().find_map(|b| {
            self.g.traits[b.trait_]
                .methods
                .iter()
                .find(|(m, _)| m == name)
                .map(|(_, fi)| *fi)
        })
    }

    /// `Type.name(args)`: an associated function (one without `self`), and
    /// the type it is called on when that is a type parameter (`T.make(n)`
    /// with `T: Make`, or `Self.make(n)` in a trait): the trait's function,
    /// with `Self` bound to it, until the parameter is a concrete type.
    fn assoc_fn(&self, type_name: &str, name: &str) -> Option<(usize, SelfType)> {
        let (fi, param) = match self.decl.generics.iter().position(|g| g == type_name) {
            Some(j) => {
                let ty = *self.type_args.get(j)?;
                let fi = match self.types.kind(ty) {
                    TyKind::Param(p) => self.bound_fn(*p as usize, name)?,
                    _ => self
                        .g
                        .methods
                        .get(&(Head::of(self.types, ty)?, name.to_string()))?
                        .pick(),
                };
                (fi, SelfType::Ty(ty))
            }
            None => {
                let head = match type_name {
                    "Int" => Head::Int,
                    "Float" => Head::Float,
                    "Float32" => Head::Float32,
                    "Char" => Head::Char,
                    "Bool" => Head::Bool,
                    "String" => Head::Str,
                    _ => Head::Adt(*find(&self.g.type_names, &self.decl.package, type_name)?),
                };
                (
                    self.g.methods.get(&(head, name.to_string()))?.pick(),
                    SelfType::Head(head),
                )
            }
        };
        let has_self = self.g.sigs[fi]
            .decl
            .owner
            .as_ref()
            .is_some_and(|o| o.has_self);
        (!has_self).then_some((fi, param))
    }

    /// A call of the user function `fi` with checked arguments (an operator
    /// turned into a method call: `a == b` is `a.eq(b)`).
    fn call_checked(
        &mut self,
        fi: usize,
        all: Vec<TExpr>,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let targs = self.type_args(fi, span);
        let sig = &self.g.sigs[fi];
        let (sparams, sret) = (sig.params.clone(), sig.ret);
        let params: Vec<Ty> = sparams
            .iter()
            .map(|p| self.types.subst(*p, &targs))
            .collect();
        let ret = self.types.subst(sret, &targs);
        for (p, a) in self.open_params(&params).iter().zip(&all) {
            self.expect(*p, a, span)?;
        }
        let (needed, ret) = self.bind_effects(fi, &params, &all, ret)?;
        let name = self.g.sigs[fi].decl.name.clone();
        self.require(needed, &name, span)?;
        self.note_send(Some(fi), &name, needed, &params, ret, span);
        let slot = self.push_call(fi, targs, span);
        Ok(TExpr {
            kind: TExprKind::Call(Callee::Pending(slot), all),
            ty: ret,
            span,
        })
    }

    // ------------------------------------------------------ template literals

    /// The traits `Template` and `Hole`: the prelude's, or a program's own
    /// of those names (which replace them, as any name of the prelude), if
    /// they have the prelude's shape.
    fn template_traits(&self) -> Option<TemplateTraits> {
        let of = |name: &str, method: &str, params: usize| {
            let ti = *self.g.trait_names.get(name)?;
            let (_, fi) = *self.g.traits[ti]
                .methods
                .iter()
                .find(|(m, _)| m == method)?;
            let sig = &self.g.sigs[fi];
            // A literal gives `from_template` and its kin arrays.
            let arrays = name != "Template"
                || sig
                    .params
                    .iter()
                    .all(|p| matches!(self.types.kind(*p), TyKind::Adt(ARRAY, _)));
            (self.g.traits[ti].generics.len() == 1 && sig.params.len() == params && arrays)
                .then_some((ti, fi))
        };
        let (template, from_template) = of("Template", "from_template", 2)?;
        let named = of("Template", "from_template_named", 3).map(|(_, fi)| fi);
        // Only the prelude's trait is given an error's provenance.
        let errors = of("Template", "from_template_errors", 4)
            .filter(|&(ti, _)| provenance::gives_provenance(self.g, ti))
            .map(|(_, fi)| fi);
        let (hole, hole_fn) = of("Hole", "hole", 1)?;
        Some(TemplateTraits {
            template,
            from_template,
            named,
            errors,
            hole,
            hole_fn,
        })
    }

    /// Whether `fi` is the prelude's `from_template`, or an impl's.
    fn is_from_template(&self, fi: usize) -> bool {
        let Some(tt) = self.template_traits() else {
            return false;
        };
        fi == tt.from_template
            || tt.named == Some(fi)
            || tt.errors == Some(fi)
            || self
                .g
                .impls
                .iter()
                .any(|i| i.trait_ == tt.template && i.methods.iter().any(|(_, f)| *f == fi))
    }

    /// Whether the function being checked is in an `impl Template[...]`
    /// block, which may call `from_template` itself.
    fn in_template_impl(&self) -> bool {
        let Some(tt) = self.template_traits() else {
            return false;
        };
        // The trait's own default, `from_template_named`.
        if self.g.traits[tt.template]
            .methods
            .iter()
            .any(|(_, f)| *f == self.fi)
        {
            return true;
        }
        let block = |fi: usize| self.g.sigs[fi].decl.owner.as_ref().map(|o| o.impl_span);
        let mine = block(self.fi);
        self.g.impls.iter().any(|i| {
            i.trait_ == tt.template
                && i.methods
                    .iter()
                    .any(|(_, f)| *f == self.fi || (mine.is_some() && block(*f) == mine))
        })
    }

    /// `t"a ${x} b"`: `R.from_template(["a ", " b"], [x.hole()])`, where `R`
    /// is the type expected here; with the prelude's trait,
    /// `R.from_template_named(["a ", " b"], [x.hole()], ["x"])`, whose
    /// default is the former. `R` is not known yet (an annotation, a
    /// parameter or what the body does with the value decides it), so the
    /// calls go through the traits' own functions, and `check_templates`
    /// decides which impls they mean once the body is checked. The holes are
    /// evaluated left to right.
    fn template_lit(
        &mut self,
        pieces: &[String],
        holes: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let Some(tt) = self.template_traits() else {
            return self.err(
                span,
                "a t\"...\" literal needs the prelude's traits Template and Hole, but this program defines a trait of one of those names in another shape; rename it",
            );
        };
        let targs = self.type_args(tt.from_template, span);
        let (ty, part) = (targs[0], targs[1]);
        let origins = self.hole_origins.take();
        let origin = |i: usize| origins.as_ref().map_or(&holes[i], |o| &o[i]);
        let mut parts = Vec::with_capacity(holes.len());
        let mut hole_tys = Vec::with_capacity(holes.len());
        // Each hole's provenance, when it is an error (SPEC §5).
        let mut errors = Vec::with_capacity(holes.len());
        for (i, h) in holes.iter().enumerate() {
            let mut x = self.expr(h)?;
            errors.push(if tt.named.is_some() && tt.errors.is_some() {
                self.hole_provenance(origin(i), &mut x)
            } else {
                None
            });
            hole_tys.push((x.ty, h.span));
            // Not `push_call`: what a hole becomes is decided by `R`, not by
            // the impls its type happens to have.
            self.pending.push((tt.hole_fn, vec![x.ty, part], h.span));
            parts.push(TExpr {
                kind: TExprKind::Call(Callee::Pending(self.pending.len() - 1), vec![x]),
                ty: part,
                span: h.span,
            });
        }
        let texts = pieces
            .iter()
            .map(|p| TExpr {
                kind: TExprKind::Str(p.clone()),
                ty: Types::STRING,
                span,
            })
            .collect();
        let texts = self.array_of(texts, Types::STRING, span);
        let parts = self.array_of(parts, part, span);
        let mut args = vec![texts, parts];
        let callee = match tt.named {
            Some(named) => {
                let names = (0..holes.len())
                    .map(|i| TExpr {
                        kind: TExprKind::Str(hole_name(origin(i)).unwrap_or_default()),
                        ty: Types::STRING,
                        span,
                    })
                    .collect();
                args.push(self.array_of(names, Types::STRING, span));
                match tt.errors {
                    Some(with_errors) if errors.iter().any(Option::is_some) => {
                        let steps = self.prov().expect("a provenance was found").steps;
                        let mut items = Vec::with_capacity(errors.len());
                        for e in errors {
                            items.push(match e {
                                Some(e) => e,
                                None => self.no_provenance(span).expect("a provenance"),
                            });
                        }
                        args.push(self.array_of(items, steps, span));
                        with_errors
                    }
                    _ => named,
                }
            }
            None => tt.from_template,
        };
        self.pending.push((callee, targs, span));
        self.templates.push(PendingTemplate {
            pieces: pieces.to_vec(),
            holes: hole_tys,
            ty,
            part,
            span,
        });
        Ok(TExpr {
            kind: TExprKind::Call(Callee::Pending(self.pending.len() - 1), args),
            ty,
            span,
        })
    }

    // ------------------------------------------------- debug runs (§12.12)

    /// The prelude's trait `Detailed`, unless the program has a trait of
    /// its own by that name (which drops the prelude's, and the helpers
    /// that use it).
    fn detailed_trait(&self) -> Option<usize> {
        self.prelude_fn("detailed_some")?;
        self.g.trait_names.get("Detailed").copied()
    }

    /// Whether `ty`, a type known here, implements `Detailed`.
    fn is_detailed(&mut self, ty: Ty) -> bool {
        let Some(ti) = self.detailed_trait() else {
            return false;
        };
        let ty = self.zonk(ty);
        !matches!(self.types.kind(ty), TyKind::Var(_))
            && self.implements(ty, ti)
            && self.find_method(ty, "detailed").is_some()
    }

    /// What a debug run writes for `value` (of type `ty`) where a release run
    /// writes its `Show`: its `detailed()`, or, for an `Option` or a `Result`,
    /// that of the value in a `Some` or the error in an `Err`. `None` if the
    /// type offers no such text.
    fn detailed_text(
        &mut self,
        value: TExpr,
        ty: Ty,
        span: Span,
    ) -> Result<Option<TExpr>, CompileError> {
        let ty = self.zonk(ty);
        if self.is_detailed(ty) {
            let fi = self.find_method(ty, "detailed").expect("a Detailed type");
            return self.call_checked(fi, vec![value], span).map(Some);
        }
        let helper = match self.types.kind(ty).clone() {
            TyKind::Adt(OPTION, args) if self.is_detailed(args[0]) => "detailed_some",
            TyKind::Adt(RESULT, args)
                if self.is_detailed(args[1])
                    && self.find_method(args[0], "to_string").is_some() =>
            {
                "detailed_err"
            }
            _ => return Ok(None),
        };
        let fi = self.prelude_fn(helper).expect("the prelude's helpers");
        self.call_checked(fi, vec![value], span).map(Some)
    }

    /// `debug_text` in a debug run, else `text`.
    fn if_debug(&self, debug_text: TExpr, text: TExpr, span: Span) -> TExpr {
        let ty = text.ty;
        TExpr {
            kind: TExprKind::If(
                Box::new(TExpr {
                    kind: TExprKind::DebugOutput,
                    ty: Types::BOOL,
                    span,
                }),
                Box::new(debug_text),
                Some(Box::new(text)),
            ),
            ty,
            span,
        }
    }

    /// `log_info(t"... ${e} ...")` (or `log_debug`, `log_warn`,
    /// `log_error`) where a hole is `Detailed`: the call, and in a debug run
    /// the same call with `e.detailed()` in that hole instead (SPEC §12.12).
    /// Each run evaluates each hole once, and the attributes keep their
    /// names and the error's provenance. The program never holds the
    /// detailed message: it goes from the literal to the host. `None` for
    /// any other call, checked as usual.
    fn log_detailed(
        &mut self,
        call: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Result<TExpr, CompileError>> {
        const LOGS: [&str; 4] = ["log_debug", "log_info", "log_warn", "log_error"];
        if self.in_log_detail || !LOGS.contains(&name) || self.var_visible(name) {
            return None;
        }
        let fi = self.find_fn(name)?;
        if !self.g.sigs[fi].decl.prelude {
            return None;
        }
        let [arg] = args else { return None };
        let ExprKind::TemplateLit(pieces, holes) = &arg.kind else {
            return None;
        };
        self.detailed_trait()?;
        self.in_log_detail = true;
        let r = self.log_detailed_call(call, name, arg, pieces, holes, span);
        self.in_log_detail = false;
        self.hole_origins = None;
        Some(r)
    }

    fn log_detailed_call(
        &mut self,
        call: &Expr,
        name: &str,
        arg: &Expr,
        pieces: &[String],
        holes: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let plain = self.expr(call)?;
        let hole_tys: Vec<Ty> = match self.templates.last() {
            Some(t) if t.span == arg.span => t.holes.iter().map(|(ty, _)| *ty).collect(),
            _ => return Ok(plain),
        };
        let detailed: Vec<bool> = hole_tys.iter().map(|t| self.is_detailed(*t)).collect();
        if !detailed.contains(&true) {
            return Ok(plain);
        }
        let debug_holes = holes
            .iter()
            .zip(&detailed)
            .map(|(h, &d)| match d {
                true => Expr {
                    kind: ExprKind::Method(Box::new(h.clone()), "detailed".into(), Vec::new()),
                    span: h.span,
                },
                false => h.clone(),
            })
            .collect();
        let debug_call = Expr {
            kind: ExprKind::Call(
                name.to_string(),
                vec![Expr {
                    kind: ExprKind::TemplateLit(pieces.to_vec(), debug_holes),
                    span: arg.span,
                }],
            ),
            span,
        };
        self.hole_origins = Some(holes.to_vec());
        let debug = self.expr(&debug_call)?;
        Ok(self.if_debug(debug, plain, span))
    }

    /// `[a, b, c]` of `items`, already checked: an array literal, as
    /// [`Self::array_literal`] makes one, its elements evaluated in order.
    fn array_of(&mut self, items: Vec<TExpr>, elem: Ty, span: Span) -> TExpr {
        let ty = self.types.intern(TyKind::Adt(ARRAY, vec![elem]));
        // Where the array is while its elements are written.
        let tmps = if items.is_empty() {
            Vec::new()
        } else {
            vec![self.new_local(ty, None, span)]
        };
        let mut all = Vec::with_capacity(items.len() + 1);
        all.push(TExpr {
            kind: TExprKind::Int(items.len() as i64),
            ty: Types::INT,
            span,
        });
        all.extend(items);
        TExpr {
            kind: TExprKind::ArrayOp(ArrayOp::New, all, tmps),
            ty,
            span,
        }
    }

    /// An array literal, `[a, b, c]`: `ArrayOp::New` with the capacity and
    /// then each element, one node however many there are, so that a long
    /// literal is as flat as it is written.
    fn array_literal(&mut self, items: &[Expr], span: Span) -> Result<TExpr, CompileError> {
        let elem = self.fresh();
        let mut all = Vec::with_capacity(items.len());
        for item in items {
            let mut checked = self.args("[", &[elem], std::slice::from_ref(item), item.span)?;
            all.push(checked.pop().expect("one argument"));
        }
        Ok(self.array_of(all, elem, span))
    }

    /// Decides each template literal's type, now that the body is checked:
    /// it must implement `Template[P]` for one `P`, and each hole's type
    /// `Hole[P]`.
    fn check_templates(&mut self) -> Result<(), CompileError> {
        let Some(tt) = self.template_traits() else {
            return Ok(());
        };
        for k in 0..self.templates.len() {
            let (ty, part, span) = {
                let t = &self.templates[k];
                (t.ty, t.part, t.span)
            };
            let ty = self.zonk(ty);
            let n = self.name(ty);
            match self.types.kind(ty) {
                TyKind::Var(_) => {
                    return self.err(
                        span,
                        "cannot tell which type this t\"...\" literal makes; add a type annotation, such as `let q: Sql = t\"...\"`, or use it where a type is expected",
                    );
                }
                TyKind::Str => {
                    return self.err(
                        span,
                        "a t\"...\" literal makes a value of a type that implements Template, not a String; for text use \"...\"",
                    );
                }
                _ => {}
            }
            match self.fit(ty, tt.template, &[part]) {
                Fit::One | Fit::Unknown => {}
                Fit::No => {
                    let hint = if matches!(self.types.kind(ty), TyKind::Param(_)) {
                        format!(
                            "add the bound to this function's type parameter: `[{n}: Template[P], P]`"
                        )
                    } else {
                        format!("add `impl Template[P] for {n} {{ ... }}`, or use \"...\" for text")
                    };
                    return self.err(
                        span,
                        format!(
                            "type {n} does not implement trait 'Template', which a t\"...\" literal makes a value of; {hint}"
                        ),
                    );
                }
                Fit::Many(ways) => {
                    let listed: Vec<String> = ways.iter().map(|(w, _)| format!("'{w}'")).collect();
                    return self.err(
                        span,
                        format!(
                            "type {n} implements trait 'Template' more than one way ({}); a t\"...\" literal needs exactly one, which decides what its holes become",
                            listed.join(", ")
                        ),
                    );
                }
            }
            let part = self.zonk(part);
            for (hty, hspan) in self.templates[k].holes.clone() {
                let Some(hty) = self.missing_hole(tt, hty, part, 0) else {
                    continue;
                };
                let h = self.name(hty);
                let p = self.name(part);
                let why = format!(
                    "type {h} does not implement trait 'Hole[{p}]', which a hole of a t\"...\" literal of type {n} needs"
                );
                if let Some(hint) = self.secret_hint(hty) {
                    return self.err(hspan, format!("{why}: {hint}"));
                }
                let hint = if matches!(self.types.kind(hty), TyKind::Param(_)) {
                    format!("add the bound to this function's type parameter: `[{h}: Hole[{p}]]`")
                } else {
                    format!("add `impl Hole[{p}] for {h} {{ ... }}`")
                };
                return self.err(hspan, format!("{why}; {hint}"));
            }
        }
        Ok(())
    }

    /// The type that lacks `Hole[part]` in a hole of type `hty`: `hty`
    /// itself, or one a bound of the impl that fits it needs
    /// (`Secret[Int]` in `Option[Secret[Int]]`, through `impl[T: Hole[P]]
    /// Hole[P] for Option[T]`), so that the error is at the hole and not in
    /// the impl.
    fn missing_hole(&mut self, tt: TemplateTraits, hty: Ty, part: Ty, depth: usize) -> Option<Ty> {
        let hty = self.zonk(hty);
        match self.fit(hty, tt.hole, &[part]) {
            Fit::No | Fit::Many(_) => return Some(hty),
            Fit::One if depth < 8 => {}
            _ => return None,
        }
        let [k] = self.fitting_impls(tt.hole, hty, &[part])[..] else {
            return None;
        };
        let fi = self.g.impls[k].methods.first()?.1;
        let targs = self.fit_impl(k, hty, &[part])?;
        for (i, traits) in self.g.sigs[fi].bounds.clone().iter().enumerate() {
            for b in traits.iter().filter(|b| b.trait_ == tt.hole) {
                let (Some(&t), [p]) = (targs.get(i), b.args.as_slice()) else {
                    continue;
                };
                let p = self.types.subst(*p, &targs);
                if let Some(missing) = self.missing_hole(tt, t, p, depth + 1) {
                    return Some(missing);
                }
            }
        }
        None
    }

    /// Whether a comparison of values of type `ty` goes through a trait
    /// (`Ord`): it is not a number or a character.
    fn by_trait(&mut self, ty: Ty) -> bool {
        let t = self.shallow(ty);
        matches!(
            self.types.kind(t),
            TyKind::Adt(..) | TyKind::Param(_) | TyKind::Str | TyKind::Bool | TyKind::Unit
        )
    }

    /// Whether `+`, `-` and `*` (and unary `-`) on a value of this type go
    /// through the traits `Add`, `Sub`, `Mul` and `Neg`: a struct or enum
    /// (`BigInt`, `Decimal`), or a type parameter bounded by them.
    /// Whether `ty` is a `Float`, a `Float32`, or a float literal's type.
    fn floating(&self, ty: Ty) -> bool {
        let t = self.shallow(ty);
        t == Types::FLOAT || t == Types::FLOAT32 || self.float_literal(t)
    }

    fn by_operator_trait(&mut self, ty: Ty) -> bool {
        let t = self.shallow(ty);
        matches!(self.types.kind(t), TyKind::Adt(..) | TyKind::Param(_))
    }

    /// The function `name` refers to in the function being checked.
    fn find_fn(&self, name: &str) -> Option<usize> {
        self.g
            .find_fn(self.decl, name)
            .filter(|&fi| self.visible(fi))
    }

    /// Whether the function being checked may call `fi`: the prelude's
    /// functions without `pub` are its own (SPEC §4).
    fn visible(&self, fi: usize) -> bool {
        let d = self.g.sigs[fi].decl;
        !d.prelude || d.public || self.decl.prelude
    }

    /// The prelude function `name`.
    fn prelude_fn(&self, name: &str) -> Option<usize> {
        self.g.prelude_fn(name)
    }

    /// The prelude function `name`, which `what` calls. A program that has a
    /// trait `Ord` or `Eq` of its own leaves out what compares with the
    /// prelude's (see `add_prelude`).
    fn needs_prelude_fn(&self, name: &str, what: &str, span: Span) -> Result<usize, CompileError> {
        self.prelude_fn(name).map_or_else(
            || {
                self.err(
                    span,
                    format!("{what} needs the prelude's '{name}', which is left out because this program defines a trait that the prelude's uses (`Ord` or `Eq`); give that trait another name"),
                )
            },
            Ok,
        )
    }

    /// The type of an arithmetic operation or comparison: Float or Char if
    /// either side is, else Int.
    fn numeric(&mut self, lhs: &TExpr, rhs: &TExpr) -> Ty {
        let (l, r) = (self.shallow(lhs.ty), self.shallow(rhs.ty));
        for t in [Types::FLOAT, Types::FLOAT32] {
            if l == t || r == t {
                return t;
            }
        }
        // Float literals alone: what they are is decided together, later.
        if self.float_literal(l) {
            return l;
        }
        if self.float_literal(r) {
            return r;
        }
        if l == Types::CHAR || r == Types::CHAR {
            return Types::CHAR;
        }
        Types::INT
    }

    /// `obj.method(args)` as a call of the prelude function `name(obj, args)`.
    /// An array primitive on an `Array[T]` or `Bytes` (whose elements are
    /// `Int`s that must be bytes): `len`, `at`, `set`, `push` and `pop`,
    /// which check their index (and byte) against a `requires` site of
    /// their own, and the forms that only trap: `?get`, `?set`, `?push`,
    /// `?pop` (the prelude's `raw_get` and the like, and what the type
    /// checker's loops use), and `string` (`raw_string` on `Bytes`).
    fn array_primitive(
        &mut self,
        obj: TExpr,
        ty: Ty,
        elem: Ty,
        primitive: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let bytes = matches!(self.types.kind(ty), TyKind::Adt(a, _) if *a == BYTES);
        let mut site = |name: &str, text: &str| self.sites.id(SiteKind::Requires, name, text, span);
        let op = match primitive {
            "len" => ArrayOp::Len,
            "at" => ArrayOp::Get(site("at", "0 <= index < len()")),
            "set" if bytes => ArrayOp::Set(site("set", "0 <= index < len() && 0 <= byte <= 255")),
            "set" => ArrayOp::Set(site("set", "0 <= index < len()")),
            "?get" => ArrayOp::Get(0),
            "?take" => ArrayOp::Take,
            "?set" => ArrayOp::Set(0),
            "push" if bytes => ArrayOp::Push(site("push", "0 <= byte <= 255")),
            "push" | "?push" => ArrayOp::Push(0),
            "pop" | "?pop" => ArrayOp::Pop,
            "string" if bytes => ArrayOp::RawString,
            "string_range" if bytes => ArrayOp::RawStringRange,
            "json_unescape" if bytes => ArrayOp::JsonUnescape,
            "scan" if bytes => ArrayOp::Scan,
            "mask" if bytes => ArrayOp::Mask,
            "skip_space" if bytes => ArrayOp::SkipSpace,
            "utf8" if bytes => ArrayOp::Utf8,
            "json_places" if bytes => ArrayOp::JsonPlaces,
            "json_tape" if bytes => ArrayOp::JsonTape,
            "word" if bytes => ArrayOp::Word(site("raw_word", "0 <= index && index + 8 <= len()")),
            // The same for programs, under a name of its own in a failure.
            "word_at" if bytes => {
                ArrayOp::Word(site("word_at", "0 <= index && index + 8 <= len()"))
            }
            "append" if bytes => {
                ArrayOp::Append(site("raw_append", "0 <= from <= to <= other.len()"))
            }
            "append_str" if bytes => {
                ArrayOp::AppendStr(site("raw_append_str", "0 <= from <= to <= text.len()"))
            }
            "append_word" if bytes => {
                ArrayOp::AppendWord(site("raw_append_word", "0 <= count <= 8"))
            }
            "fill" => ArrayOp::Fill,
            _ => unreachable!("not an array primitive: {primitive}"),
        };
        let (params, ret): (Vec<Ty>, Ty) = match op {
            ArrayOp::Len => (vec![], Types::INT),
            ArrayOp::Get(_) | ArrayOp::Take | ArrayOp::TakeAt(_) => (vec![Types::INT], elem),
            ArrayOp::Set(_) => (vec![Types::INT, elem], ty),
            ArrayOp::Push(_) => (vec![elem], ty),
            ArrayOp::Pop => (vec![], ty),
            ArrayOp::RawString => (vec![], Types::STRING),
            ArrayOp::RawStringRange | ArrayOp::JsonUnescape => {
                (vec![Types::INT, Types::INT], Types::STRING)
            }
            ArrayOp::Scan => (vec![Types::INT; 5], Types::INT),
            ArrayOp::Mask => (vec![Types::INT; 3], Types::INT),
            ArrayOp::SkipSpace => (vec![Types::INT], Types::INT),
            ArrayOp::Utf8 => (vec![Types::INT, Types::INT], Types::BOOL),
            ArrayOp::JsonPlaces => (vec![], ty),
            ArrayOp::JsonTape => (
                vec![],
                self.types.intern(TyKind::Adt(ARRAY, vec![Types::INT])),
            ),
            ArrayOp::Word(_) => (vec![Types::INT], Types::INT),
            ArrayOp::Append(_) => (vec![ty, Types::INT, Types::INT], ty),
            ArrayOp::AppendStr(_) => (vec![Types::STRING, Types::INT, Types::INT], ty),
            ArrayOp::AppendWord(_) => (vec![Types::INT, Types::INT], ty),
            ArrayOp::Fill => (vec![Types::INT, elem], ty),
            ArrayOp::New | ArrayOp::FromString => unreachable!("not a method"),
        };
        let mut all = vec![obj];
        all.extend(self.args(primitive, &params, args, span)?);
        let tmp_types: Vec<Ty> = match op {
            ArrayOp::Len => vec![],
            ArrayOp::Get(_) | ArrayOp::Take | ArrayOp::TakeAt(_) => vec![ty, Types::INT],
            ArrayOp::Set(_) => vec![ty, Types::INT, elem],
            ArrayOp::Push(_) => vec![ty, elem],
            ArrayOp::RawString => vec![ty, Types::STRING],
            ArrayOp::RawStringRange | ArrayOp::JsonUnescape => {
                vec![ty, Types::INT, Types::INT, Types::STRING]
            }
            ArrayOp::Append(_) => vec![ty, ty, Types::INT, Types::INT],
            ArrayOp::AppendStr(_) => vec![ty, Types::STRING, Types::INT, Types::INT],
            ArrayOp::AppendWord(_) => vec![ty, Types::INT, Types::INT],
            ArrayOp::Fill => vec![ty, Types::INT, elem],
            ArrayOp::Pop
            | ArrayOp::New
            | ArrayOp::FromString
            | ArrayOp::Scan
            | ArrayOp::Mask
            | ArrayOp::SkipSpace
            | ArrayOp::Utf8 => vec![ty],
            ArrayOp::Word(_) => vec![ty, Types::INT],
            ArrayOp::JsonPlaces => vec![ty, ty, Types::INT],
            ArrayOp::JsonTape => vec![
                ty,
                ty,
                Types::INT,
                self.types.intern(TyKind::Adt(ARRAY, vec![Types::INT])),
            ],
        };
        let tmps = tmp_types
            .into_iter()
            .map(|t| self.new_local(t, None, span))
            .collect();
        Ok(TExpr {
            kind: TExprKind::ArrayOp(op, all, tmps),
            ty: ret,
            span,
        })
    }

    /// `Array.new()`, `Array.with_capacity(n)` and `Array.filled(n, x)`, and
    /// the same of `Bytes`.
    fn array_assoc(
        &mut self,
        adt: usize,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let capacity = match method {
            "new" => {
                self.args(method, &[], args, span)?;
                TExpr {
                    kind: TExprKind::Int(0),
                    ty: Types::INT,
                    span,
                }
            }
            "with_capacity" => self.args(method, &[Types::INT], args, span)?.remove(0),
            "filled" => {
                let name = if adt == BYTES {
                    "filled_bytes"
                } else {
                    "filled_array"
                };
                let of = &self.g.adts[adt].name;
                self.needs_prelude_fn(name, &format!("`{of}.filled`"), span)?;
                let name = format!("{}{name}", crate::PRELUDE_PREFIX);
                let call = Expr {
                    kind: ExprKind::Call(name, args.to_vec()),
                    span,
                };
                return self.expr(&call);
            }
            _ => {
                let n = &self.g.adts[adt].name;
                return self.err(
                    span,
                    format!("`{n}` has no function '{method}'; it has new(), with_capacity(n) and filled(n, x)"),
                );
            }
        };
        let ty = if adt == BYTES {
            self.types.intern(TyKind::Adt(BYTES, Vec::new()))
        } else {
            let elem = self.fresh();
            self.types.intern(TyKind::Adt(ARRAY, vec![elem]))
        };
        Ok(TExpr {
            kind: TExprKind::ArrayOp(ArrayOp::New, vec![capacity], Vec::new()),
            ty,
            span,
        })
    }

    fn prelude_method(
        &mut self,
        name: &str,
        obj: TExpr,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let fi = self.prelude_fn(name).expect("a prelude function");
        self.call_method(fi, obj, method, args, span)
    }

    /// `obj.method(args)` as a call of the function `fi(obj, args)`.
    fn call_method(
        &mut self,
        fi: usize,
        obj: TExpr,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let targs = self.type_args(fi, span);
        let sig = &self.g.sigs[fi];
        let (sparams, sret) = (sig.params.clone(), sig.ret);
        let params: Vec<Ty> = sparams
            .iter()
            .map(|p| self.types.subst(*p, &targs))
            .collect();
        let ret = self.types.subst(sret, &targs);
        let open = self.open_params(&params);
        self.expect(open[0], &obj, span)?;
        let args = self.labelled_args(fi, 1, method, args, span)?;
        let mut all = vec![obj];
        all.extend(self.args(method, &open[1..], &args, span)?);
        let (needed, ret) = self.bind_effects(fi, &params, &all, ret)?;
        self.require(needed, method, span)?;
        self.note_send(Some(fi), method, needed, &params, ret, span);
        let slot = self.push_call(fi, targs, span);
        Ok(TExpr {
            kind: TExprKind::Call(Callee::Pending(slot), all),
            ty: ret,
            span,
        })
    }

    fn select_expr(
        &mut self,
        arms: &[SelectArm],
        default: Option<&Expr>,
        cancelled: Option<&Expr>,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        if self.in_contract {
            return self.err(span, "channels are not allowed in contracts");
        }
        if arms.is_empty() {
            return self.err(span, "a select needs at least one `ch.recv()` arm");
        }
        self.require(Effects::one(Effect::Spawn), "select", span)?;
        let mut ty = Types::NEVER;
        let mut tarms = Vec::new();
        for arm in arms {
            let chan = self.expr(&arm.chan)?;
            let cty = self.known(chan.ty, arm.chan.span)?;
            let elem = match self.types.kind(cty) {
                TyKind::Adt(a, xs) if *a == CHAN => xs[0],
                _ => {
                    let n = self.name(cty);
                    return self.err(
                        arm.chan.span,
                        format!("a select arm receives from a channel, found {n}"),
                    );
                }
            };
            let ch = self.new_local(cty, None, arm.span);
            let n = self.new_local(Types::INT, None, arm.span);
            self.cur.scopes.push(HashMap::new());
            let value = match &arm.bind {
                Some(name) => self.declare(name, elem, false, arm.span),
                None => self.new_local(elem, None, arm.span),
            };
            let body = self.expr(&arm.body);
            self.cur.scopes.pop();
            let body = body?;
            ty = self.join(ty, body.ty, arm.body.span)?;
            tarms.push(TSelectArm {
                closed: arm.closed,
                chan,
                tmps: [ch, value, n],
                body,
            });
        }
        let mut other = |this: &mut Self, d: Option<&Expr>| -> Result<_, CompileError> {
            match d {
                Some(d) => {
                    let d = this.expr(d)?;
                    ty = this.join(ty, d.ty, d.span)?;
                    Ok(Some(Box::new(d)))
                }
                None => Ok(None),
            }
        };
        let cancelled = other(self, cancelled)?;
        let default = other(self, default)?;
        let tmps = [
            self.new_local(Types::BOOL, None, span),
            self.new_local(Types::BOOL, None, span),
        ];
        Ok(TExpr {
            kind: TExprKind::Select {
                arms: tarms,
                default,
                cancelled,
                tmps,
            },
            ty,
            span,
        })
    }

    /// `Some(value)` or `None` of type `Option[inner]`.
    fn option(&mut self, inner: Ty, value: Option<TExpr>, span: Span) -> TExpr {
        let ty = self.types.intern(TyKind::Adt(OPTION, vec![inner]));
        let tmp = self.new_local(ty, None, span);
        TExpr {
            kind: TExprKind::Alloc {
                tmp,
                tag: Some(value.is_some() as i32),
                fields: value.into_iter().collect(),
            },
            ty,
            span,
        }
    }

    /// The `String` methods done by helpers (see [`StrOp`]).
    fn string_method(
        &mut self,
        obj: TExpr,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let e = |kind, ty| TExpr { kind, ty, span };
        let local = |i: u32, ty| TExpr {
            kind: TExprKind::Local(i),
            ty,
            span,
        };
        let op = |op, args, ty| TExpr {
            kind: TExprKind::StrOp(op, args),
            ty,
            span,
        };
        Ok(match method {
            "find" | "contains" => {
                let mut all = vec![obj];
                all.extend(self.args(method, &[Types::STRING], args, span)?);
                let at = op(StrOp::Find, all, Types::INT);
                if method == "contains" {
                    let zero = e(TExprKind::Int(0), Types::INT);
                    return Ok(e(
                        TExprKind::Binary(BinOp::Ge, Box::new(at), Box::new(zero)),
                        Types::BOOL,
                    ));
                }
                // { let i = find(s, p); if i < 0 { None } else { Some(i) } }
                let i = self.new_local(Types::INT, None, span);
                let set = e(TExprKind::SetLocal(i, Box::new(at)), Types::UNIT);
                let neg = e(
                    TExprKind::Binary(
                        BinOp::Lt,
                        Box::new(local(i, Types::INT)),
                        Box::new(e(TExprKind::Int(0), Types::INT)),
                    ),
                    Types::BOOL,
                );
                let none = self.option(Types::INT, None, span);
                let some = self.option(Types::INT, Some(local(i, Types::INT)), span);
                let ty = none.ty;
                let pick = e(
                    TExprKind::If(Box::new(neg), Box::new(none), Some(Box::new(some))),
                    ty,
                );
                e(TExprKind::Block(vec![set], Some(Box::new(pick))), ty)
            }
            "starts_with" | "ends_with" => {
                let mut all = vec![obj];
                all.extend(self.args(method, &[Types::STRING], args, span)?);
                let kind = if method == "starts_with" {
                    StrOp::StartsWith
                } else {
                    StrOp::EndsWith
                };
                op(kind, all, Types::BOOL)
            }
            "substring" => {
                let mut all = vec![obj];
                all.extend(self.args(method, &[Types::INT, Types::INT], args, span)?);
                op(StrOp::Slice, all, Types::STRING)
            }
            "trim" => {
                self.args(method, &[], args, span)?;
                op(StrOp::Trim, vec![obj], Types::STRING)
            }
            _ => unreachable!("not a string helper method: {method}"),
        })
    }

    /// `measure { body }`: asks how many times to run `body`, runs it that
    /// many times, using and dropping its value each time, and says it is
    /// done. Only the loop is between the two, so only it is measured.
    fn measure(&mut self, body: &Expr, span: Span) -> Result<TExpr, CompileError> {
        if !self.decl.is_bench() {
            return self.err(
                span,
                "`measure` belongs in a `bench \"name\" { ... }` block: it is the part `ayu bench` times",
            );
        }
        if self.in_contract || self.cur.closure.is_some() || !self.cur.loops.is_empty() {
            return self.err(
                span,
                "`measure` goes directly in the bench block, not in a loop or a function value: it runs its body as many times as `ayu bench` asks",
            );
        }
        if std::mem::replace(&mut self.measured, true) {
            return self.err(
                span,
                "a bench block has one `measure`; write another bench for another measurement",
            );
        }
        let mk = |kind, ty| TExpr { kind, ty, span };
        let (n, i) = (
            self.new_local(Types::INT, None, span),
            self.new_local(Types::INT, None, span),
        );
        // The body is in a loop: `break` and `continue` in it would be this loop's.
        self.cur.loops.push(self.cur.school_depth);
        let body = self.expr(body);
        self.cur.loops.pop();
        let body = body?;
        let local = |l| mk(TExprKind::Local(l), Types::INT);
        let set = |l, e| mk(TExprKind::SetLocal(l, Box::new(e)), Types::UNIT);
        let bin = |op, l, r, ty| mk(TExprKind::Binary(op, Box::new(l), Box::new(r)), ty);
        let next = bin(
            BinOp::Add,
            local(i),
            mk(TExprKind::Int(1), Types::INT),
            Types::INT,
        );
        let round = mk(
            TExprKind::Block(
                vec![
                    set(i, next),
                    mk(TExprKind::Bench(BenchOp::Keep, vec![body]), Types::UNIT),
                ],
                None,
            ),
            Types::UNIT,
        );
        let more = bin(BinOp::Lt, local(i), local(n), Types::BOOL);
        Ok(mk(
            TExprKind::Block(
                vec![
                    set(i, mk(TExprKind::Int(0), Types::INT)),
                    set(
                        n,
                        mk(TExprKind::Bench(BenchOp::Start, Vec::new()), Types::INT),
                    ),
                    mk(
                        TExprKind::While(Box::new(more), Box::new(round)),
                        Types::UNIT,
                    ),
                ],
                Some(Box::new(mk(
                    TExprKind::Bench(BenchOp::Stop, Vec::new()),
                    Types::UNIT,
                ))),
            ),
            Types::UNIT,
        ))
    }

    /// A struct value built of `fields`, passed to the function that checks
    /// its invariants where it has some: `{ let a = ...; let b = ...;
    /// invariant S(a, b); S { a, b } }`. The values are passed, not the
    /// struct's fields, which the verifier reads as meeting the invariants.
    fn checked(
        &mut self,
        adt: usize,
        ty: Ty,
        fields: Vec<TExpr>,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let alloc = |this: &mut Self, fields| {
            let tmp = this.new_local(ty, None, span);
            TExpr {
                kind: TExprKind::Alloc {
                    tmp,
                    tag: None,
                    fields,
                },
                ty,
                span,
            }
        };
        let Some(check) = self.g.invariants.get(&adt).cloned() else {
            return Ok(alloc(self, fields));
        };
        let ex = |kind| Expr { kind, span };
        self.cur.scopes.push(HashMap::new());
        let mut stmts = Vec::new();
        let mut args = Vec::new();
        let mut values = Vec::new();
        for (i, v) in fields.into_iter().enumerate() {
            let name = format!("?field {i}");
            let (vty, vspan) = (v.ty, v.span);
            let l = self.declare(&name, vty, false, vspan);
            stmts.push(TExpr {
                kind: TExprKind::SetLocal(l, Box::new(v)),
                ty: Types::UNIT,
                span: vspan,
            });
            args.push(ex(ExprKind::Var(name)));
            values.push(TExpr {
                kind: TExprKind::Local(l),
                ty: vty,
                span: vspan,
            });
        }
        let call = self.expr(&ex(ExprKind::Call(check, args)));
        self.cur.scopes.pop();
        stmts.push(call?);
        let value = alloc(self, values);
        Ok(TExpr {
            kind: TExprKind::Block(stmts, Some(Box::new(value))),
            ty,
            span,
        })
    }

    fn new_local(&mut self, ty: Ty, name: Option<&str>, span: Span) -> u32 {
        self.cur.local_types.push(ty);
        self.cur.local_info.push((name.map(str::to_string), span));
        self.cur.local_mutable.push(false);
        (self.cur.local_types.len() - 1) as u32
    }

    fn declare(&mut self, name: &str, ty: Ty, mutable: bool, span: Span) -> u32 {
        let index = self.new_local(ty, Some(name), span);
        self.cur.local_mutable[index as usize] = mutable;
        self.cur
            .scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), LocalVar { index, ty, mutable });
        index
    }

    /// Whether a variable `name` is in scope here or in an enclosing
    /// function, without capturing it.
    fn var_visible(&self, name: &str) -> bool {
        let has = |f: &Frame| f.scopes.iter().any(|s| s.contains_key(name));
        has(&self.cur) || self.outer.iter().any(has)
    }

    fn lookup(&mut self, name: &str, span: Span) -> Result<LocalVar, CompileError> {
        self.find_var(name, span)?
            .ok_or_else(|| CompileError::new(span, format!("unknown variable '{name}'")))
    }

    /// Finds a variable in scope. A variable of an enclosing function is
    /// captured by every closure between it and here.
    fn find_var(&mut self, name: &str, span: Span) -> Result<Option<LocalVar>, CompileError> {
        let find = |f: &Frame| f.scopes.iter().rev().find_map(|s| s.get(name)).cloned();
        if let Some(v) = find(&self.cur) {
            return Ok(Some(v));
        }
        let Some(k) = (0..self.outer.len())
            .rev()
            .find(|k| find(&self.outer[*k]).is_some())
        else {
            return Ok(None);
        };
        let mut v = find(&self.outer[k]).unwrap();
        if v.mutable {
            return self.err(
                span,
                format!("a closure cannot use the `var` '{name}': closures capture values, so changes would not be shared; copy it with `let` first, or pass it as an argument"),
            );
        }
        // Each copy is declared where the variable is, so that a use inside
        // the closure leads to the declaration (`ayu lsp`).
        let declared = self.outer[k]
            .local_info
            .get(v.index as usize)
            .map_or(span, |(_, s)| *s);
        for j in k + 1..self.outer.len() {
            v = self.outer[j].capture(name, &v, declared);
        }
        Ok(Some(self.cur.capture(name, &v, declared)))
    }

    // ------------------------------------------------------ expressions

    fn block(&mut self, b: &Block) -> Result<TExpr, CompileError> {
        self.cur.scopes.push(HashMap::new());
        let result = self.block_inner(b);
        self.cur.scopes.pop();
        result
    }

    fn block_inner(&mut self, b: &Block) -> Result<TExpr, CompileError> {
        let mut stmts = Vec::new();
        let mut diverges = false;
        for s in &b.stmts {
            let t = match s {
                Stmt::Let {
                    name,
                    mutable,
                    ty,
                    value,
                    span,
                } => {
                    let annotated = ty.as_ref().map(|t| self.resolve(t)).transpose()?;
                    let mut value = self.expr_with(value, annotated)?;
                    let ty = match annotated {
                        Some(t) => {
                            self.expect(t, &value, *span)?;
                            t
                        }
                        None => value.ty,
                    };
                    if crate::tags::says_type(s) {
                        continue;
                    }
                    let shallow = self.shallow(ty);
                    if shallow == Types::UNIT || shallow == Types::NEVER {
                        let n = self.name(ty);
                        return self.err(*span, format!("cannot bind a value of type {n}"));
                    }
                    // Declared after the initializer, so `let x = x + 1` refers to the outer x.
                    let idx = self.declare(name, ty, *mutable, *span);
                    // `let e2 = e` keeps an error's provenance (SPEC §5).
                    if !*mutable {
                        self.alias_companion(idx, &mut value);
                    }
                    TExpr {
                        kind: TExprKind::SetLocal(idx, Box::new(value)),
                        ty: Types::UNIT,
                        span: *span,
                    }
                }
                // A hole standing as a statement is code run for its effect.
                Stmt::Expr(e) if matches!(e.kind, ExprKind::Hole(_)) => {
                    let t = self.expr(e)?;
                    self.expect(Types::UNIT, &t, e.span)?;
                    t
                }
                Stmt::Expr(e) => {
                    let t = self.expr(e)?;
                    // An error must not pass unnoticed.
                    if let TyKind::Adt(RESULT, _) = self.types.kind(self.shallow(t.ty)) {
                        let n = self.name(t.ty);
                        return self.err(
                            e.span,
                            format!("this {n} is ignored, so an error would pass unnoticed; handle it (`?`, `match`), or discard it with `let _ = ...`"),
                        );
                    }
                    t
                }
            };
            diverges |= self.shallow(t.ty) == Types::NEVER;
            stmts.push(t);
        }
        let tail = match &b.tail {
            Some(e) => Some(Box::new(self.expr(e)?)),
            None => None,
        };
        let ty = match &tail {
            _ if diverges => Types::NEVER,
            Some(t) => t.ty,
            None => Types::UNIT,
        };
        Ok(TExpr {
            kind: TExprKind::Block(stmts, tail),
            ty,
            span: b.span,
        })
    }

    fn expr(&mut self, e: &Expr) -> Result<TExpr, CompileError> {
        let span = e.span;
        let (kind, ty) = match &e.kind {
            // A call of a function declared with labels has dropped them
            // (`labelled_args`), so this one labels an argument of a call
            // that takes its arguments by position.
            ExprKind::Labelled(label, _) => {
                return self.err(
                    span,
                    format!("`{label}:` labels an argument, but this call takes its arguments by position: only a function declared with labelled parameters (after `*`) takes labels, a variant whose declaration names its fields takes them, and a function value or a builtin takes none"),
                );
            }
            ExprKind::Int(n) => (TExprKind::Int(*n), Types::INT),
            // A `Float`, or a `Float32` where one is expected (SPEC §4).
            ExprKind::Float(x) => {
                let t = self.fresh();
                if let TyKind::Var(v) = self.types.kind(t) {
                    self.float_literals.insert(*v);
                }
                (TExprKind::Float(*x), t)
            }
            ExprKind::Char(c) => (TExprKind::Char(*c), Types::CHAR),
            ExprKind::Bool(b) => (TExprKind::Bool(*b), Types::BOOL),
            ExprKind::Str(s) => (TExprKind::Str(s.clone()), Types::STRING),
            // `"a ${x} b"` is `"a " + x.show() + " b"`: a chain of `+`, as
            // deep as its parts are many. A long one is cut into chains of
            // at most `TEMPLATE_CHAIN` parts, each added to a local in turn.
            ExprKind::Template(parts) => {
                let acc = (parts.len() > TEMPLATE_CHAIN)
                    .then(|| self.new_local(Types::STRING, None, span));
                let local = |i| TExpr {
                    kind: TExprKind::Local(i),
                    ty: Types::STRING,
                    span,
                };
                let mut stmts = Vec::new();
                let mut out: Option<TExpr> = None;
                for (i, p) in parts.iter().enumerate() {
                    let part = self.expr(p)?;
                    let part = self.stringify(part, p.span)?;
                    if let Some(acc) = acc
                        && i > 0
                        && i % TEMPLATE_CHAIN == 0
                    {
                        let chain = out.take().expect("a part");
                        stmts.push(TExpr {
                            kind: TExprKind::SetLocal(acc, Box::new(chain)),
                            ty: Types::UNIT,
                            span,
                        });
                        out = Some(local(acc));
                    }
                    out = Some(match out {
                        None => part,
                        Some(chain) => TExpr {
                            kind: TExprKind::Binary(BinOp::Add, Box::new(chain), Box::new(part)),
                            ty: Types::STRING,
                            span,
                        },
                    });
                }
                let out = out.unwrap_or(TExpr {
                    kind: TExprKind::Str(String::new()),
                    ty: Types::STRING,
                    span,
                });
                if stmts.is_empty() {
                    (out.kind, Types::STRING)
                } else {
                    (TExprKind::Block(stmts, Some(Box::new(out))), Types::STRING)
                }
            }
            ExprKind::TemplateLit(pieces, holes) => return self.template_lit(pieces, holes, span),
            ExprKind::Unit => (TExprKind::Unit, Types::UNIT),
            ExprKind::Var(name) => return self.var_expr(name, None, span),
            ExprKind::Lambda {
                params,
                ret,
                effects,
                body,
            } => {
                return self.lambda(params, ret.as_ref(), effects, body, None, span);
            }
            ExprKind::Apply(f, args) => {
                let callee = self.expr(f)?;
                return self.call_closure(callee, "this function value", args, span);
            }
            ExprKind::Assign(name, value) => {
                let value = if puts_a_part(value) {
                    self.part_put(value)?
                } else {
                    self.expr(value)?
                };
                let v = self.lookup(name, span)?;
                if !v.mutable {
                    return self.err(
                        span,
                        format!("cannot assign to '{name}' because it was declared with `let`; use `var` to make it mutable"),
                    );
                }
                let (index, ty) = (v.index, v.ty);
                self.expect(ty, &value, span)?;
                (TExprKind::SetLocal(index, Box::new(value)), Types::UNIT)
            }
            ExprKind::Unary(op, operand) => {
                let operand = self.expr(operand)?;
                if *op == UnOp::Neg && self.by_operator_trait(operand.ty) {
                    // `-a` is `a.neg()`, by `Neg`.
                    let t = self.known(operand.ty, span)?;
                    let Some(fi) = self.find_method(t, "neg") else {
                        let n = self.name(t);
                        let fix = if matches!(self.types.kind(t), TyKind::Param(_)) {
                            format!("bound the type parameter: `[{n}: Neg]`")
                        } else {
                            format!("add `impl Neg for {n} {{ fn neg(self) -> {n} = ... }}`")
                        };
                        return self.err(
                            span,
                            format!("unary `-` needs type {n} to implement trait 'Neg'; {fix}"),
                        );
                    };
                    return self.call_checked(fi, vec![operand], span);
                }
                let ty = match op {
                    UnOp::Neg if self.floating(operand.ty) => operand.ty,
                    UnOp::Neg => Types::INT,
                    UnOp::Not => Types::BOOL,
                };
                self.expect(ty, &operand, span)?;
                // `-x` overflows for the smallest Int; `-1` cannot.
                if *op == UnOp::Neg
                    && ty == Types::INT
                    && !matches!(operand.kind, TExprKind::Int(_))
                {
                    self.sites
                        .id(SiteKind::Overflow, &self.decl.name, "-", span);
                }
                (TExprKind::Unary(*op, Box::new(operand)), ty)
            }
            ExprKind::Binary(op, lhs, rhs) => {
                let lhs = self.expr(lhs)?;
                let rhs = self.expr(rhs)?;
                let ty = match op {
                    BinOp::Add if self.shallow(lhs.ty) == Types::STRING => {
                        self.expect(Types::STRING, &rhs, span)?;
                        Types::STRING
                    }
                    BinOp::Add | BinOp::Sub | BinOp::Mul if self.by_operator_trait(lhs.ty) => {
                        // `a + b` is `a.add(b)`, by `Add` (`Sub`, `Mul` likewise).
                        let (trait_, method) = match op {
                            BinOp::Add => ("Add", "add"),
                            BinOp::Sub => ("Sub", "sub"),
                            _ => ("Mul", "mul"),
                        };
                        let t = self.known(lhs.ty, span)?;
                        let Some(fi) = self.find_method(t, method) else {
                            let n = self.name(t);
                            let fix = if matches!(self.types.kind(t), TyKind::Param(_)) {
                                format!("bound the type parameter: `[{n}: {trait_}]`")
                            } else {
                                format!(
                                    "add `impl {trait_} for {n} {{ fn {method}(self, other: {n}) -> {n} = ... }}`"
                                )
                            };
                            return self.err(
                                span,
                                format!(
                                    "`{}` needs type {n} to implement trait '{trait_}'; {fix}",
                                    op.symbol()
                                ),
                            );
                        };
                        self.expect(lhs.ty, &rhs, span)?;
                        return self.call_checked(fi, vec![lhs, rhs], span);
                    }
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem
                        if self.numeric(&lhs, &rhs) == Types::CHAR =>
                    {
                        return self.err(
                            span,
                            "a Char has no arithmetic; use `c.to_int()` and `n.to_char()`",
                        );
                    }
                    BinOp::Rem
                        if {
                            let t = self.numeric(&lhs, &rhs);
                            self.floating(t)
                        } =>
                    {
                        return self.err(
                            span,
                            "`%` works on Int only; for Float use `x - (x / y).trunc() * y`",
                        );
                    }
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                        // Int or Float, the same on both sides: Ayu never converts implicitly.
                        let t = self.numeric(&lhs, &rhs);
                        self.expect(t, &lhs, span)?;
                        self.expect(t, &rhs, span)?;
                        // An Int divisor of 0 is a failure at this site (codegen finds it by
                        // the operator's position).
                        if t == Types::INT && matches!(op, BinOp::Div | BinOp::Rem) {
                            self.sites
                                .id(SiteKind::Divide, &self.decl.name, op.symbol(), span);
                        }
                        // So is a result beyond 64 bits (`MIN / -1` included). A divisor
                        // written as a positive literal cannot overflow.
                        let positive = matches!(rhs.kind, TExprKind::Int(n) if n > 0);
                        if t == Types::INT && !(positive && matches!(op, BinOp::Div | BinOp::Rem)) {
                            self.sites
                                .id(SiteKind::Overflow, &self.decl.name, op.symbol(), span);
                        }
                        t
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge if self.by_trait(lhs.ty) => {
                        // `a < b` is `a.compare(b) < 0`, by `Ord`.
                        self.expect(lhs.ty, &rhs, span)?;
                        let t = self.known(lhs.ty, span)?;
                        let Some(fi) = self.find_method(t, "compare") else {
                            let n = self.name(t);
                            return self.err(
                                span,
                                format!("`{}` needs type {n} to implement trait 'Ord'; add `impl Ord for {n} {{ fn compare(self, other: {n}) -> Int = ... }}` (negative, zero or positive)", op.symbol()),
                            );
                        };
                        let cmp = self.call_checked(fi, vec![lhs, rhs], span)?;
                        self.expect(Types::INT, &cmp, span)?;
                        let zero = TExpr {
                            kind: TExprKind::Int(0),
                            ty: Types::INT,
                            span,
                        };
                        return Ok(TExpr {
                            kind: TExprKind::Binary(*op, Box::new(cmp), Box::new(zero)),
                            ty: Types::BOOL,
                            span,
                        });
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        let t = self.numeric(&lhs, &rhs);
                        self.expect(t, &lhs, span)?;
                        self.expect(t, &rhs, span)?;
                        Types::BOOL
                    }
                    BinOp::Eq | BinOp::Ne => {
                        self.expect(lhs.ty, &rhs, span)?;
                        let t = self.known(lhs.ty, span)?;
                        if t != Types::INT
                            && t != Types::FLOAT
                            && t != Types::FLOAT32
                            && t != Types::CHAR
                            && t != Types::BOOL
                            && t != Types::STRING
                        {
                            // `a == b` is `a.eq(b)`, by `Eq`.
                            let Some(fi) = self.find_method(t, "eq") else {
                                let n = self.name(t);
                                if matches!(self.types.kind(t), TyKind::Fn(..)) {
                                    return self
                                        .err(span, format!("functions cannot be compared ({n})"));
                                }
                                return self.err(
                                    span,
                                    format!("`{}` needs type {n} to implement trait 'Eq'; add `impl Eq for {n} {{ fn eq(self, other: {n}) -> Bool = ... }}`", op.symbol()),
                                );
                            };
                            let eq = self.call_checked(fi, vec![lhs, rhs], span)?;
                            self.expect(Types::BOOL, &eq, span)?;
                            if *op == BinOp::Eq {
                                return Ok(eq);
                            }
                            return Ok(TExpr {
                                kind: TExprKind::Unary(UnOp::Not, Box::new(eq)),
                                ty: Types::BOOL,
                                span,
                            });
                        }
                        Types::BOOL
                    }
                    BinOp::And | BinOp::Or => {
                        self.expect(Types::BOOL, &lhs, span)?;
                        self.expect(Types::BOOL, &rhs, span)?;
                        Types::BOOL
                    }
                };
                (TExprKind::Binary(*op, Box::new(lhs), Box::new(rhs)), ty)
            }
            ExprKind::Spawn(name, args) => {
                if self.in_contract {
                    return self.err(span, "`spawn` is not allowed in contracts");
                }
                self.require(Effects::one(Effect::Spawn), "spawn", span)?;
                // Type it as the call it runs; that also checks the callee's capabilities.
                let call = Expr {
                    kind: ExprKind::Call(name.clone(), args.clone()),
                    span,
                };
                let call = self.expr(&call)?;
                let TExprKind::Call(callee @ (Callee::Pending(_) | Callee::Func(_)), args) =
                    call.kind
                else {
                    return self.err(
                        span,
                        format!("`spawn` runs functions defined in this program, and '{name}' is a builtin; wrap it in a function"),
                    );
                };
                let task = self.types.intern(TyKind::Adt(TASK, vec![call.ty]));
                let tmp = self.new_local(task, None, span);
                (TExprKind::Spawn { callee, args, tmp }, task)
            }
            ExprKind::Call(name, args) if name == "cancelled" => {
                self.args(name, &[], args, span)?;
                if self.in_contract {
                    return self.err(span, "`cancelled()` is not allowed in contracts");
                }
                self.require(Effects::one(Effect::Spawn), "cancelled", span)?;
                (TExprKind::Cancelled(true), Types::BOOL)
            }
            ExprKind::Call(name, args) if name == "chan" => {
                if self.in_contract {
                    return self.err(span, "channels are not allowed in contracts");
                }
                self.require(Effects::one(Effect::Spawn), "chan", span)?;
                let mut args = self.args(name, &[Types::INT], args, span)?;
                let text = format!("0 <= capacity <= {MAX_CHAN_CAPACITY}");
                let site = self.sites.id(SiteKind::Requires, "chan", &text, span);
                let elem = self.fresh();
                let ty = self.types.intern(TyKind::Adt(CHAN, vec![elem]));
                let cap = self.new_local(Types::INT, None, span);
                let tmp = self.new_local(ty, None, span);
                (
                    TExprKind::ChanNew {
                        capacity: Box::new(args.remove(0)),
                        site,
                        cap,
                        tmp,
                    },
                    ty,
                )
            }
            ExprKind::Method(obj, method, args)
                if method == crate::parser::INDEXED || method == crate::parser::ELEMENT_PUT =>
            {
                return self.element(obj, method, args, span);
            }
            ExprKind::Method(obj, method, args)
                if let Some(field) = method.strip_prefix(crate::parser::FIELD_PUT) =>
            {
                return self.field_put(obj, field, &args[0], span);
            }
            // A part's next value that asks the server, put in its field:
            // the answer comes back there.
            ExprKind::Method(obj, method, args)
                if method.starts_with("?with_")
                    && args.len() == 1
                    && !matches!(&args[0].kind, ExprKind::Call(n, _) if n == "std/html.asked_on")
                    && self.event_probe.is_none_or(|(d, _)| d < self.outer.len()) =>
            {
                return self.with_asking(e, obj, method, &args[0]);
            }
            ExprKind::Method(obj, method, args)
                if let ExprKind::Ctor(t, none) = &obj.kind
                    && none.is_empty()
                    && let Some(&adt) = find(&self.g.type_names, &self.decl.package, t)
                    && (adt == ARRAY || adt == BYTES) =>
            {
                return self.array_assoc(adt, method, args, span);
            }
            // `Type.name(...)` of a type without that function: not a value
            // to call a method on, unless it names a constructor of another
            // type too, or its own without fields, which is a value (a
            // newtype's has a field).
            ExprKind::Method(obj, method, _)
                if let ExprKind::Ctor(type_name, none) = &obj.kind
                    && none.is_empty()
                    && let Some(&adt) = find(&self.g.type_names, &self.decl.package, type_name)
                    && find(&self.g.ctors, &self.decl.package, type_name).is_none_or(
                        |&(a, _)| a == adt && self.ctor_arity(type_name).is_some_and(|n| n > 0),
                    )
                    && self.assoc_fn(type_name, method).is_none() =>
            {
                return self.err(span, format!("type {type_name} has no function '{method}'"));
            }
            ExprKind::Method(obj, method, args)
                if let ExprKind::Ctor(type_name, none) = &obj.kind
                    && none.is_empty()
                    && let Some((fi, on)) = self.assoc_fn(type_name, method) =>
            {
                self.check_method_visible(fi, span)?;
                if self.is_from_template(fi) && !self.in_template_impl() {
                    return self.err(
                        span,
                        "a Template value is made only by a t\"...\" literal, so that its text is what the program wrote; to build one from a String, use the package's own escape hatch (such as `db.unsafe_sql`)",
                    );
                }
                let mut targs: Vec<Ty> = (0..self.g.sigs[fi].decl.generics.len())
                    .map(|_| self.fresh())
                    .collect();
                // A trait's function (a default one, or one of a type
                // parameter's bound): its `Self` is the type it is called on.
                if self.g.sigs[fi]
                    .decl
                    .generics
                    .first()
                    .is_some_and(|g| g == "Self")
                {
                    targs[0] = match on {
                        SelfType::Ty(ty) => ty,
                        SelfType::Head(Head::Adt(a)) => self.instantiate_adt(a).1,
                        SelfType::Head(Head::Int) => Types::INT,
                        SelfType::Head(Head::Float) => Types::FLOAT,
                        SelfType::Head(Head::Float32) => Types::FLOAT32,
                        SelfType::Head(Head::Char) => Types::CHAR,
                        SelfType::Head(Head::Bool) => Types::BOOL,
                        SelfType::Head(Head::Str) => Types::STRING,
                        SelfType::Head(Head::Unit) => Types::UNIT,
                    };
                }
                let sig = &self.g.sigs[fi];
                let (sparams, sret) = (sig.params.clone(), sig.ret);
                let params: Vec<Ty> = sparams
                    .iter()
                    .map(|p| self.types.subst(*p, &targs))
                    .collect();
                let ret = self.types.subst(sret, &targs);
                let open = self.open_params(&params);
                let args = self.labelled_args(fi, 0, method, args, span)?;
                let all = self.args(method, &open, &args, span)?;
                let (needed, ret) = self.bind_effects(fi, &params, &all, ret)?;
                self.require(needed, method, span)?;
                self.note_send(Some(fi), method, needed, &params, ret, span);
                let slot = self.push_call(fi, targs, span);
                (TExprKind::Call(Callee::Pending(slot), all), ret)
            }
            // `T.name(args)` on a type parameter none of whose bounds has it.
            ExprKind::Method(obj, method, _)
                if let ExprKind::Ctor(t, none) = &obj.kind
                    && none.is_empty()
                    && self.decl.generics.contains(t) =>
            {
                let has = self
                    .g
                    .traits
                    .iter()
                    .find(|tr| tr.methods.iter().any(|(m, _)| m == method))
                    .map(|tr| tr.shown());
                let hint = match has {
                    Some(tr) => format!("; to call it, bound the type parameter: `[{t}: {tr}]`"),
                    None => String::new(),
                };
                return self.err(
                    span,
                    format!("type parameter {t} has no function '{method}'{hint}"),
                );
            }
            ExprKind::Method(obj, method, args) => {
                let obj = self.expr(obj)?;
                return self.method(obj, method, args, span);
            }
            ExprKind::Call(name, args) if name == "assert" || name == "assert_eq" => {
                if self.in_contract {
                    return self.err(span, format!("'{name}' is not allowed in contracts; a contract is already a condition"));
                }
                self.assert(name, args, span)?
            }
            // Whether two values are one: numbers and text by what they are,
            // anything else by where it is kept.
            ExprKind::Call(name, args)
                if (name == "std/browser.g_same"
                    || (name == "g_same"
                        && matches!(
                            self.decl.package.as_str(),
                            "std/browser" | "std/html" | "std/js"
                        )))
                    && args.len() == 2 =>
            {
                let (l, r) = (self.expr(&args[0])?, self.expr(&args[1])?);
                self.expect(l.ty, &r, span)?;
                (
                    TExprKind::Binary(BinOp::Eq, Box::new(l), Box::new(r)),
                    Types::BOOL,
                )
            }
            // Which operation is waited for: called again, it starts again.
            ExprKind::Call(name, args) if name == "std/browser.debounce" && args.len() == 2 => {
                let op = operation_name(&args[1], &self.decl.package);
                let mut args = args.clone();
                args.push(Expr {
                    kind: ExprKind::Str(op),
                    span,
                });
                return self.expr(&Expr {
                    kind: ExprKind::Call("std/browser.debounce_as".into(), args),
                    span,
                });
            }
            // The variable of a `$for`, for a part in its body.
            ExprKind::Call(name, args)
                if name == "std/html.each"
                    && let [list, body] = args.as_slice()
                    && let ExprKind::Lambda { params, .. } = &body.kind
                    && self.taken_from.last().is_none_or(|(_, (of, ..))| {
                        !matches!(&of.kind, ExprKind::Call(f, _) if f == "?row") || of.span != span
                    }) =>
            {
                let row = row_of(list, body, &self.decl.body, span);
                let from = (row, "Some".to_string(), 0, 1);
                self.taken_from.push((params[0].0.clone(), from));
                let each = self.expr(e);
                self.taken_from.pop();
                return each;
            }
            // What a page's function gives a part is of the page around it,
            // though the function gives the part's.
            ExprKind::Call(name, args) if name == OF_PAGE => {
                let ret = std::mem::replace(&mut self.cur.ret, Types::UNIT);
                let body = self.expr(&args[0]);
                self.cur.ret = ret;
                return body;
            }
            ExprKind::Call(name, args)
                if name == GIVES
                    && let [body, names, lists] = args.as_slice()
                    && let (ExprKind::List(names), ExprKind::List(lists)) =
                        (&names.kind, &lists.kind) =>
            {
                let known = self.taken_from.len();
                for n in names {
                    if let ExprKind::Var(n) = &n.kind {
                        let of = Expr {
                            kind: ExprKind::Call(GIVEN.into(), lists.clone()),
                            span,
                        };
                        self.taken_from.push((n.clone(), (of, "Some".into(), 0, 1)));
                    }
                }
                let body = self.expr(body);
                self.taken_from.truncate(known);
                return body;
            }
            // (See `placed`, which reads both where a part is put back.)
            ExprKind::Call(name, args) if name == crate::tags::KEY || name == crate::rows::OF => {
                return self.expr(&args[0]);
            }
            ExprKind::Call(name, _) if name == crate::tags::TELL => {
                return self.err(
                    span,
                    "a part tells something to the page it is placed in: place it in a function that has the page's value as a parameter and gives its html.Html".to_string(),
                );
            }
            // Markup put in a part whose page is drawn, and heard by no one
            // (`html.render(<Card>...</Card>)`).
            ExprKind::Call(name, args) if name == crate::tags::CONTENT => {
                let one = matches!(args[1].kind, ExprKind::Bool(true));
                let given = vec![args[2].clone(), put_nodes(&args[0], one)];
                let by = crate::parts::still(&args[1]);
                return self.expr(&Expr {
                    kind: ExprKind::Call(by.into(), given),
                    span,
                });
            }
            ExprKind::Call(name, args) if name == ONE_NODE => {
                return self.one_node(&args[0]);
            }
            // (See `place_tails`.)
            ExprKind::Call(name, args) if name == PLACED => {
                return match self.placed("", &args[0], span)? {
                    Some(e) => Ok(e),
                    None => self.expr(&args[0]),
                };
            }
            ExprKind::Call(name, args) if name == crate::js::GIVEN && args.len() == 1 => {
                return self.js_given(&args[0]);
            }
            ExprKind::Call(name, args) if name == crate::js::READ && args.len() == 1 => {
                let v = self.expr(&args[0])?;
                let ty = self.known(v.ty, span)?;
                let by = match self.js_copied(ty) {
                    Some(kind) => format!("std/js.read_{kind}"),
                    None => "std/js.read_data".into(),
                };
                let part = Expr {
                    kind: ExprKind::Var("?part".into()),
                    span,
                };
                return self.with_part(
                    v,
                    &Expr {
                        kind: ExprKind::Call(by, vec![part]),
                        span,
                    },
                );
            }
            ExprKind::Call(name, args)
                if name == "std/js.of"
                    && args.len() == 1
                    && !matches!(&args[0].kind, ExprKind::Call(n, _) if n.starts_with("std/js.")) =>
            {
                let given = vec![crate::js::given(args[0].clone())];
                return self.expr(&Expr {
                    kind: ExprKind::Call(name.clone(), given),
                    span,
                });
            }
            // What std/browser holds while an event runs, of a type its
            // own code keeps to (see `Builtin::DomPark`).
            ExprKind::Call(name, args)
                if matches!(
                    self.decl.package.as_str(),
                    "std/browser" | "std/html" | "std/js"
                ) && ((name == "dom_park" && args.len() == 1)
                    || (name == "dom_unpark" && args.is_empty())) =>
            {
                self.require(Effects::one(Effect::Dom), name, span)?;
                if name == "dom_park" {
                    let x = self.expr(&args[0])?;
                    (
                        TExprKind::Call(Callee::Builtin(Builtin::DomPark), vec![x]),
                        Types::UNIT,
                    )
                } else {
                    let ty = self.fresh();
                    (
                        TExprKind::Call(Callee::Builtin(Builtin::DomUnpark), Vec::new()),
                        ty,
                    )
                }
            }
            // An event's markup that calls something that needs `Dom` runs
            // when the event happens (`html.Do`).
            ExprKind::Ctor(name, args) | ExprKind::Call(name, args)
                if self.event_probe.is_none_or(|(d, _)| d < self.outer.len())
                    && let Some(depth) = event_markup(name, args) =>
            {
                return self.event(e, name, args, depth);
            }
            ExprKind::Call(name, args)
                if [
                    "std/html.nodes",
                    "std/html.on_typed",
                    "std/browser.listener",
                ]
                .contains(&name.as_str())
                    && args.len() == 1
                    && let Some(placed) = self.placed(name, &args[0], span)? =>
            {
                return Ok(placed);
            }
            ExprKind::Call(name, args) => {
                let expected = self.call_expected.take();
                // Reading a provenance, which only logs do (SPEC §5); a
                // program's own function of the name comes first.
                if matches!(name.as_str(), "error_trace" | "error_notes")
                    && self.find_fn(name).is_none()
                    && !self.var_visible(name)
                {
                    return self.err(span, provenance::only_in_logs(name));
                }
                if let Some(r) = self.provenance_call(name, args, span) {
                    return r;
                }
                if let Some(r) = self.log_detailed(e, name, args, span) {
                    return r;
                }
                if let Some(v) = self.find_var(name, span)? {
                    let callee = TExpr {
                        kind: TExprKind::Local(v.index),
                        ty: v.ty,
                        span,
                    };
                    return self.call_closure(callee, name, args, span);
                }
                if name == "mock" && self.find_fn(name).is_none() {
                    return self.mock_call(args, span);
                }
                if let Some(fi) = self.find_fn(name) {
                    let name = prelude_name(name);
                    if is_const(self.g.sigs[fi].decl) {
                        return self.err(
                            span,
                            format!("'{name}' is a constant: write `{name}`, without parentheses"),
                        );
                    }
                    let targs = self.type_args(fi, span);
                    let sig = &self.g.sigs[fi];
                    let (sparams, sret) = (sig.params.clone(), sig.ret);
                    let params: Vec<Ty> = sparams
                        .iter()
                        .map(|p| self.types.subst(*p, &targs))
                        .collect();
                    let ret = self.types.subst(sret, &targs);
                    // What the expected type gives the variables in the
                    // result (`let f: fn(..) with Stdio = same(twice)`)
                    // binds them before the arguments are checked.
                    let mut pre = [Effects::NONE; crate::effects::MAX_VARS];
                    if let Some(want) = expected {
                        self.collect_bounds(ret, want, &mut pre);
                    }
                    let params_pre: Vec<Ty> = params
                        .iter()
                        .map(|p| {
                            self.types.map_effects(*p, &|e| {
                                e.vars()
                                    .filter(|v| !pre[*v].is_empty())
                                    .fold(e, |acc, v| acc.minus(Effects::var(v)).union(pre[v]))
                            })
                        })
                        .collect();
                    let open = self.open_params(&params_pre);
                    let args = self.labelled_args(fi, 0, name, args, span)?;
                    let args = self.args(name, &open, &args, span)?;
                    let (needed, ret) = self.bind_effects_with(fi, &params, &args, ret, pre)?;
                    self.require(needed, name, span)?;
                    self.note_send(Some(fi), name, needed, &params, ret, span);
                    let slot = self.push_call(fi, targs, span);
                    (TExprKind::Call(Callee::Pending(slot), args), ret)
                } else if let Some(b) = Builtin::ALL
                    .iter()
                    .find(|b| b.receiver().is_none() && b.source_name() == name)
                {
                    // `print` and `eprint` take an Int, a Float or a Char (as
                    // text) or a String.
                    let mut b = *b;
                    if matches!(b, Builtin::Print | Builtin::Eprint)
                        && let [arg] = args.as_slice()
                    {
                        let mut arg = self.expr(arg)?;
                        let t = self.settled(arg.ty);
                        let text = [Types::FLOAT, Types::FLOAT32, Types::CHAR]
                            .into_iter()
                            .chain((b == Builtin::Eprint).then_some(Types::INT));
                        if text.into_iter().any(|x| x == t) {
                            arg = self.stringify(arg, span)?;
                        }
                        if b == Builtin::Print
                            && (t == Types::STRING
                                || t == Types::FLOAT
                                || t == Types::FLOAT32
                                || t == Types::CHAR)
                        {
                            b = Builtin::PrintStr;
                        }
                        self.expect(b.params()[0], &arg, span)?;
                        self.require(b.effect().map_or(Effects::NONE, Effects::one), name, span)?;
                        return Ok(TExpr {
                            kind: TExprKind::Call(Callee::Builtin(b), vec![arg]),
                            ty: b.ret(),
                            span,
                        });
                    }
                    // The attributes are JSON the prelude wrote, so that a
                    // log line is always one JSON object.
                    if b == Builtin::LogWrite && !self.decl.prelude {
                        return self.err(
                            span,
                            "'log_write' is the prelude's; log with log_info(t\"...\") (or log_debug, log_warn, log_error)",
                        );
                    }
                    if b.in_pieces() && !self.decl.prelude {
                        return self.err(
                            span,
                            format!(
                                "'{}' is the prelude's: the host opens and closes the file; call fold_chunks, fold_range, write_chunks, file_size or read_range",
                                b.source_name()
                            ),
                        );
                    }
                    if b.in_http_pieces() && !self.decl.prelude {
                        return self.err(
                            span,
                            format!(
                                "'{}' is the prelude's: the host holds the connection between calls; call a client's send_fold, get_fold or send_unfold (std/http)",
                                b.source_name()
                            ),
                        );
                    }
                    if b.effect() == Some(Effect::Log)
                        && b != Builtin::LogWrite
                        && !self.decl.prelude
                    {
                        return self.err(
                            span,
                            format!(
                                "'{}' is the prelude's; call set_tracing, set_trace_sampling or tracing",
                                b.source_name()
                            ),
                        );
                    }
                    if b.effect() == Some(Effect::Test) && !self.decl.prelude {
                        return self.err(
                            span,
                            format!(
                                "'{}' is the prelude's; call set_env, start_at, test_id, case_failed or test_once",
                                b.source_name()
                            ),
                        );
                    }
                    // The clock is read through `Time.now()` and `Instant.now()`.
                    if matches!(
                        b,
                        Builtin::StdinRead | Builtin::StdinTake | Builtin::IsTerminal
                    ) && !self.decl.prelude
                    {
                        return self.err(
                            span,
                            format!(
                                "'{}' is the prelude's; call read_line(), read_input(), stdin_is_terminal(), stdout_is_terminal() or stderr_is_terminal()",
                                b.source_name()
                            ),
                        );
                    }
                    if matches!(b, Builtin::ProcessRun | Builtin::ProcessTake)
                        && self.decl.package != "std/process"
                    {
                        return self.err(
                            span,
                            format!(
                                "'{}' is std/process's; import \"std/process\" and call process.run(cmd) or process.status(cmd)",
                                b.source_name()
                            ),
                        );
                    }
                    if matches!(
                        b,
                        Builtin::SignalListen
                            | Builtin::SignalNext
                            | Builtin::SignalClose
                            | Builtin::SignalCancelOnStop
                    ) && self.decl.package != "std/signal"
                    {
                        return self.err(
                            span,
                            format!(
                                "'{}' is std/signal's; import \"std/signal\" and call signal.listen(list) or signal.cancel_on_stop()",
                                b.source_name()
                            ),
                        );
                    }
                    if b == Builtin::TlsAccept && !self.decl.prelude {
                        return self.err(
                            span,
                            "'tls_accept' is the prelude's; call listener.accept_tls(chain, key)",
                        );
                    }
                    if b == Builtin::ConnPeer && !self.decl.prelude {
                        return self.err(
                            span,
                            "'conn_peer' is the prelude's; call peer_address(conn)",
                        );
                    }
                    if matches!(b, Builtin::RsaSign | Builtin::CryptoTake) && !self.decl.prelude {
                        return self.err(
                            span,
                            "'rsa_sign' is the prelude's; call rsa_sign_sha256(key, message), which takes the key as a Secret[Bytes]",
                        );
                    }
                    if matches!(
                        b,
                        Builtin::TermRaw
                            | Builtin::TermRead
                            | Builtin::TermTake
                            | Builtin::TermSize
                            | Builtin::TermWrite
                    ) && !self.decl.prelude
                        && !self.decl.package.starts_with("std/")
                    {
                        return self.err(
                            span,
                            format!(
                                "'{}' is the standard packages'; use std/term",
                                b.source_name()
                            ),
                        );
                    }
                    if b == Builtin::Crc32Update
                        && !self.decl.prelude
                        && !self.decl.package.starts_with("std/")
                    {
                        return self.err(
                            span,
                            "'crc32_update' is the standard packages'; call std/gzip's crc32(data)",
                        );
                    }
                    if b == Builtin::JsonValueEnd && self.decl.package != "std/json" {
                        return self.err(
                            span,
                            "'json_value_end' is std/json's; call json.parse or json.read",
                        );
                    }
                    if b == Builtin::RandomSecure && !self.decl.prelude {
                        return self.err(
                            span,
                            "'secure_bits' is the prelude's; call secure_bytes(n), which gives a Secret[Bytes]",
                        );
                    }
                    if b == Builtin::ClockUnique && !self.decl.prelude {
                        return self.err(
                            span,
                            "'unique_now_ns' is the prelude's; call Time.now_unique()",
                        );
                    }
                    if matches!(b, Builtin::ClockNow | Builtin::ClockMonotonic)
                        && !self.decl.prelude
                    {
                        let instead = if b == Builtin::ClockNow {
                            "Time.now()"
                        } else {
                            "Instant.now()"
                        };
                        return self.err(
                            span,
                            format!("'{}' is the prelude's; call {instead}", b.source_name()),
                        );
                    }
                    let params = self.builtin_params(b);
                    let args = self.args(name, &params, args, span)?;
                    // A log is written from any function, and only in a
                    // call of one that says `Log` (`log_level()`, SPEC §6.1).
                    if b != Builtin::LogWrite {
                        self.require(b.effect().map_or(Effects::NONE, Effects::one), name, span)?;
                    }
                    let call = TExpr {
                        kind: TExprKind::Call(Callee::Builtin(b), args),
                        ty: b.ret(),
                        span,
                    };
                    return Ok(self.net_result(b, call, span));
                } else if name == "log_level" {
                    // The level from which this call writes logs (4: none).
                    if !self.decl.prelude {
                        return self.err(
                            span,
                            "'log_level' is the prelude's: log_info and the others read it, to write a log only in a call of a function that says `Log`",
                        );
                    }
                    self.args(name, &[], args, span)?;
                    (TExprKind::LogLevel, Types::INT)
                } else if name == "hash_seed" {
                    // Only a `Map` reads it, to place its keys: a result
                    // that depended on it would differ from run to run.
                    if !self.decl.prelude {
                        return self.err(
                            span,
                            "'hash_seed' is the prelude's: a Map reads it to place its keys, and nothing a program computes may depend on it",
                        );
                    }
                    self.args(name, &[], args, span)?;
                    (TExprKind::HashSeed, Types::INT)
                } else if name == "?mutant" {
                    // Written only by `ayu test --mutate`, which builds the
                    // call; a program cannot spell the name.
                    let args = self.args(name, &[Types::INT], args, span)?;
                    let site = match args[0].kind {
                        TExprKind::Int(k) if (0..MAX_MUTANTS as i64).contains(&k) => k as u32,
                        _ => {
                            return self.err(
                                span,
                                format!(
                                    "'?mutant' takes a site from 0 to {}, written as a literal",
                                    MAX_MUTANTS - 1
                                ),
                            );
                        }
                    };
                    (TExprKind::Mutant(site), Types::BOOL)
                } else if name == "tz_data" {
                    if !self.decl.prelude {
                        return self.err(
                            span,
                            "'tz_data' is the prelude's: `Zone.named` and `Zone.find` read the time zones the program carries",
                        );
                    }
                    self.args(name, &[], args, span)?;
                    (TExprKind::TzData, Types::BYTES)
                } else {
                    if let Some(f) = name.strip_prefix("?with_") {
                        return self.err(
                            span,
                            format!("`with(...)` alone is of `self`, in the markup of a type that `derives With`; elsewhere say what it is a copy of: `x.with({f}: ...)`"),
                        );
                    }
                    // The names before the time types (SPEC §4).
                    let renamed = match name.as_str() {
                        "sleep_ms" => Some("sleep(Duration.ms(n))"),
                        "now_ms" => Some("Time.now()"),
                        _ => None,
                    };
                    if let Some(now) = renamed {
                        return self.err(
                            span,
                            format!("unknown function '{name}'; it is `{now}` now"),
                        );
                    }
                    if self.prelude_fn(name).is_some() {
                        return self.err(
                            span,
                            format!("unknown function '{name}': the prelude has one, but only for its own code"),
                        );
                    }
                    let why = hidden(name, |n| self.g.fn_names.contains_key(n));
                    return self.err(span, format!("unknown function '{name}'{why}"));
                }
            }
            ExprKind::Ctor(name, args)
                if name == "std/html.On"
                    && let Some(placed) = self.handled(args, span)? =>
            {
                return Ok(placed);
            }
            ExprKind::Ctor(name, args) => {
                if args.is_empty()
                    && let Some(n) = self.ctor_arity(name)
                    && n > 0
                {
                    return self.ctor_value(name, n, None, span);
                }
                let Some(&(adt, vi)) = find(&self.g.ctors, &self.decl.package, name) else {
                    if find(&self.g.type_names, &self.decl.package, name).is_some() {
                        return self.err(span, format!("'{name}' is a struct; create it with `{name} {{ field: value, ... }}`"));
                    }
                    let why = hidden(name, |n| self.g.ctors.contains_key(n));
                    return self.err(span, format!("unknown constructor '{name}'{why}"));
                };
                self.check_ctor_visible(adt, name, span)?;
                let (targs, ty) = self.instantiate_adt(adt);
                let AdtKind::Enum { variants } = &self.g.adts[adt].kind else {
                    unreachable!()
                };
                let fields = variants[vi].fields.clone();
                let names = variants[vi].names.clone();
                let params: Vec<Ty> = fields
                    .iter()
                    .map(|f| self.types.subst(*f, &targs))
                    .collect();
                // `Work(how: "fast")`: each label names the field in its place.
                // A variable of the field's own name names it too, as in a
                // struct literal: `Circle(center, r: 5)`.
                let labels: Vec<Option<&str>> = args
                    .iter()
                    .enumerate()
                    .map(|(i, a)| match (&a.kind, names.get(i)) {
                        (ExprKind::Var(v), Some(Some(n))) if v == n => Some(v.as_str()),
                        _ => crate::ast::label_of(a),
                    })
                    .collect();
                self.labels_as_declared(name, &names, &labels, span)?;
                for (i, a) in args.iter().enumerate() {
                    if let Some(label) = labels[i] {
                        self.field_label(name, &names, i, label, a.span)?;
                    }
                }
                let args = crate::ast::unlabelled(args);
                let mut fields = self.args(name, &params, &args, span)?;
                if adt == RESULT && vi == 1 {
                    let value = fields.pop().expect("Err has a field");
                    let made = self.make_err(ty, value, Some(&args[0]), span);
                    return Ok(made);
                }
                let tmp = self.new_local(ty, None, span);
                (
                    TExprKind::Alloc {
                        tmp,
                        tag: Some(vi as i32),
                        fields,
                    },
                    ty,
                )
            }
            ExprKind::List(items) => return self.array_literal(items, span),
            ExprKind::StructLit(name, inits) => {
                let adt = match find(&self.g.type_names, &self.decl.package, name) {
                    Some(&i) if matches!(self.g.adts[i].kind, AdtKind::Struct { .. }) => i,
                    _ => {
                        let why = hidden(name, |n| self.g.type_names.contains_key(n));
                        return self.err(span, format!("unknown struct '{name}'{why}"));
                    }
                };
                if let Some(ins) = self.foreign_insides(adt) {
                    let why = if ins.opaque {
                        "it is opaque".to_string()
                    } else {
                        format!("its field '{}' is private", ins.private[0])
                    };
                    return self.err(
                        span,
                        format!("'{name}' cannot be built outside its package {:?}: {why}; use a function of the package that makes one", ins.package),
                    );
                }
                let (targs, ty) = self.instantiate_adt(adt);
                let AdtKind::Struct { fields } = &self.g.adts[adt].kind else {
                    unreachable!()
                };
                let fields: Vec<(String, Ty)> = fields
                    .clone()
                    .into_iter()
                    .map(|(n, t)| (n, self.types.subst(t, &targs)))
                    .collect();
                let mut values: Vec<Option<TExpr>> = (0..fields.len()).map(|_| None).collect();
                for (fname, value, fspan) in inits {
                    let Some(i) = fields.iter().position(|(n, _)| n == fname) else {
                        return self.err(*fspan, format!("struct '{name}' has no field '{fname}'"));
                    };
                    self.sites.fields.push(FieldUse {
                        at: *fspan,
                        adt,
                        field: i,
                    });
                    if values[i].is_some() {
                        return self.err(*fspan, format!("field '{fname}' is given twice"));
                    }
                    let v = self.expr(value)?;
                    // A field with the struct's capability variable in it:
                    // what the value's functions need is added to it.
                    let want = match targs.last().and_then(|t| self.open_eff_var(*t)) {
                        Some(ev) if self.writes_effects(fields[i].1, &|e| e.has_vars()) => {
                            let mut bound = [Effects::NONE; crate::effects::MAX_VARS];
                            self.collect_bounds(fields[i].1, v.ty, &mut bound);
                            self.add_lower(ev, bound[0], value.span);
                            let least = self.eff_vars[&ev].0;
                            self.types.map_effects(fields[i].1, &|e| {
                                if e.vars().any(|x| x == 0) {
                                    e.minus(Effects::var(0)).union(least)
                                } else {
                                    e
                                }
                            })
                        }
                        _ => fields[i].1,
                    };
                    if !self.sub(v.ty, want) {
                        self.expect(want, &v, value.span)?;
                    }
                    values[i] = Some(v);
                }
                if let Some(i) = values.iter().position(Option::is_none) {
                    return self.err(span, format!("missing field '{}' in '{name}'", fields[i].0));
                }
                let fields = values.into_iter().map(Option::unwrap).collect();
                return self.checked(adt, ty, fields, span);
            }
            ExprKind::Field(obj, fname) if let Some(t) = self.type_named(obj) => {
                return self.method_value(&t, fname, None, span);
            }
            ExprKind::Field(obj, fname) => {
                let obj = self.expr(obj)?;
                let oty = self.known(obj.ty, span)?;
                if self.is_js_value(oty) {
                    return self.js_member(obj, fname, span);
                }
                let (adt, targs) = match self.types.kind(oty) {
                    TyKind::Adt(a, xs) => (*a, xs.clone()),
                    _ => {
                        let n = self.name(oty);
                        return self.err(span, format!("type {n} has no fields"));
                    }
                };
                if is_tuple(&self.g.adts[adt].name) {
                    return self.tuple_field(obj, fname, span);
                }
                if self.g.newtypes.contains(&adt) {
                    return self.newtype_field(obj, oty, adt, fname, span);
                }
                let fields = match &self.g.adts[adt].kind {
                    AdtKind::Struct { fields } => fields,
                    AdtKind::Enum { .. } => {
                        let n = self.name(oty);
                        return self.err(
                            span,
                            format!("'{n}' is an enum; use `match` to read its fields"),
                        );
                    }
                    AdtKind::Task | AdtKind::Chan | AdtKind::Handle | AdtKind::Array => {
                        let n = self.name(oty);
                        return self.err(
                            span,
                            format!("'{n}' has no fields; did you mean to call a method, as in `.{fname}()`?"),
                        );
                    }
                };
                let Some(i) = fields.iter().position(|(n, _)| n == fname) else {
                    let n = self.name(oty);
                    return self.err(span, format!("struct '{n}' has no field '{fname}'"));
                };
                // The name follows the dot.
                let at = Span {
                    col: span.col + 1,
                    ..span
                };
                self.sites.fields.push(FieldUse { at, adt, field: i });
                if let Some(ins) = self.foreign_insides(adt)
                    && (ins.opaque || ins.private.contains(fname))
                {
                    let (opaque, package) = (ins.opaque, ins.package.clone());
                    let n = self.name(oty);
                    let why = if opaque {
                        format!("'{n}' is opaque, so its fields are hidden")
                    } else {
                        format!("field '{fname}' of '{n}' is private")
                    };
                    return self.err(
                        span,
                        format!("{why} outside its package {package:?}; use its methods"),
                    );
                }
                let fty = fields[i].1;
                let targs = self.read_args(&targs);
                let ty = self.types.subst(fty, &targs);
                (
                    TExprKind::Load {
                        obj: Box::new(obj),
                        offset: SLOT * i as u32,
                        take: false,
                    },
                    ty,
                )
            }
            ExprKind::Block(b) => return self.block(b),
            ExprKind::If(cond, then, els) => {
                let cond = self.expr(cond)?;
                self.expect(Types::BOOL, &cond, span)?;
                let mut then = self.block(then)?;
                match els {
                    Some(els) => {
                        let mut els = self.expr(els)?;
                        els = self.js_let_go(els, then.ty);
                        then = self.js_let_go(then, els.ty);
                        let ty = self.join(then.ty, els.ty, span)?;
                        (
                            TExprKind::If(Box::new(cond), Box::new(then), Some(Box::new(els))),
                            ty,
                        )
                    }
                    None => {
                        then = self.js_let_go(then, Types::UNIT);
                        let t = self.shallow(then.ty);
                        if t != Types::UNIT && t != Types::NEVER && !self.unify(t, Types::UNIT) {
                            let n = self.name(t);
                            return self.err(
                                span,
                                format!("`if` without `else` must have type (), but this one has type {n}; add an `else` branch"),
                            );
                        }
                        (
                            TExprKind::If(Box::new(cond), Box::new(then), None),
                            Types::UNIT,
                        )
                    }
                }
            }
            ExprKind::While(cond, contracts, body) => {
                return self.while_expr(cond, contracts, body, span);
            }
            ExprKind::For(pat, iter, body) => return self.for_expr(pat, iter, body, span),
            ExprKind::Try(inner) => return self.try_expr(inner, span),
            ExprKind::Select {
                arms,
                default,
                cancelled,
            } => {
                return self.select_expr(arms, default.as_deref(), cancelled.as_deref(), span);
            }
            ExprKind::Hole(name) => {
                if self.in_contract {
                    return self.err(span, "holes are not allowed in contracts");
                }
                let id = self
                    .sites
                    .id(SiteKind::Hole, &self.decl.name, &format!("?{name}"), span);
                let ty = self.fresh();
                // The visible bindings in declaration order. A shadowed name appears once,
                // with its innermost binding.
                let mut visible: Vec<(&String, &LocalVar)> = Vec::new();
                for scope in self.cur.scopes.iter().rev() {
                    for (n, v) in scope {
                        if n != "_" && !visible.iter().any(|(b, _)| *b == n) {
                            visible.push((n, v));
                        }
                    }
                }
                visible.sort_by_key(|(_, v)| v.index);
                let bindings: Vec<(String, Ty, bool)> = visible
                    .into_iter()
                    .map(|(n, v)| (n.clone(), v.ty, v.mutable))
                    .collect();
                self.hole_list.push((name.clone(), span, ty, bindings));
                (TExprKind::Hole(id), ty)
            }
            ExprKind::Break | ExprKind::Continue => {
                let word = if matches!(e.kind, ExprKind::Break) {
                    "break"
                } else {
                    "continue"
                };
                match self.cur.loops.last() {
                    None => return self.err(span, format!("`{word}` outside a loop")),
                    Some(&depth) if depth < self.cur.school_depth => {
                        return self.err(
                            span,
                            format!("`{word}` cannot leave a `school` block, which must wait for its tasks"),
                        );
                    }
                    Some(_) => {}
                }
                let kind = if word == "break" {
                    TExprKind::Break
                } else {
                    TExprKind::Continue
                };
                (kind, Types::NEVER)
            }
            ExprKind::CaseRun {
                test,
                case,
                value,
                param,
            } => {
                let value = match (value, param) {
                    (Some(v), Some(p)) => {
                        let want = self.resolve(p)?;
                        let v = self.expr_with(v, Some(want))?;
                        self.expect(want, &v, v.span)?;
                        Some(Box::new(v))
                    }
                    (Some(v), None) => Some(Box::new(self.expr(v)?)),
                    (None, _) => None,
                };
                (
                    TExprKind::CaseRun {
                        test: *test,
                        case: *case,
                        value,
                    },
                    Types::UNIT,
                )
            }
            ExprKind::CaseValue(t) => (TExprKind::CaseValue, self.resolve(t)?),
            // `lower_cases` has made each a `CaseRun`.
            ExprKind::RunCase(_) => {
                return Err(CompileError::new(
                    span,
                    "`run case` is written only in a test's `each case`",
                ));
            }
            ExprKind::Return(_) if self.in_contract => {
                return self.err(span, "`return` is not allowed in contracts");
            }
            ExprKind::Return(_) if self.cur.school_depth > 0 => {
                return self.err(
                    span,
                    "`return` inside a `school` block is not supported yet; let the block end instead",
                );
            }
            ExprKind::Measure(body) => return self.measure(body, span),
            ExprKind::School(body, deadline) => {
                if self.in_contract {
                    return self.err(span, "`school` is not allowed in contracts");
                }
                let deadline = match deadline {
                    Some(ms) => {
                        let at = self.expr(ms)?;
                        let duration = self.duration_ty();
                        self.expect(duration, &at, ms.span)?;
                        // A deadline makes what runs depend on the time.
                        self.require(Effects::one(Effect::Clock), "school(deadline:)", ms.span)?;
                        Some(SchoolDeadline {
                            at: Box::new(TExpr {
                                kind: TExprKind::Call(
                                    Callee::Builtin(Builtin::ClockDeadline),
                                    vec![at],
                                ),
                                ty: Types::INT,
                                span: ms.span,
                            }),
                            tmps: [
                                self.new_local(Types::INT, None, span),
                                self.new_local(Types::INT, None, span),
                            ],
                        })
                    }
                    None => None,
                };
                self.cur.school_depth += 1;
                let body = self.expr(body);
                self.cur.school_depth -= 1;
                let body = body?;
                let list = self.new_local(Types::BOOL, None, span);
                let ty = body.ty;
                (
                    TExprKind::School {
                        body: Box::new(body),
                        list,
                        deadline,
                    },
                    ty,
                )
            }
            ExprKind::Return(value) => {
                let value = match value {
                    Some(v) => {
                        let tv = self.expr(v)?;
                        self.expect(self.cur.ret, &tv, v.span)?;
                        Some(Box::new(tv))
                    }
                    None if self.cur.ret == Types::UNIT => None,
                    // A closure whose result nothing has decided yet: a
                    // `return` without a value decides it is `()`.
                    None if matches!(
                        self.types.kind(self.shallow(self.cur.ret)),
                        TyKind::Var(_)
                    ) && self.unify(Types::UNIT, self.cur.ret) =>
                    {
                        None
                    }
                    None => {
                        let n = self.name(self.cur.ret);
                        return self.err(span, format!("expected a return value of type {n}"));
                    }
                };
                (TExprKind::Return(value), Types::NEVER)
            }
            // `let S { a, b } = f(x)?`, which is `match f(x)? { S { a, b }
            // => ... }`: the struct pattern goes into `?`'s own `Ok` arm, so
            // that a struct returned as its fields is never made (see
            // `codegen::unboxed_layout`).
            ExprKind::Match(scrut, arms)
                if let ExprKind::Try(inner) = &scrut.kind
                    && let [arm] = &arms[..]
                    && arm.guard.is_none()
                    && matches!(&arm.pat.kind, PatternKind::Struct(_, fields)
                    if fields.iter().all(|(_, p, _)| {
                        matches!(p.kind, PatternKind::Bind(_) | PatternKind::Wild)
                    })) =>
            {
                return self.try_then(inner, scrut.span, Some(arm));
            }
            ExprKind::Match(scrut, arms) => return self.match_expr(scrut, arms, span),
        };
        Ok(TExpr { kind, ty, span })
    }

    /// An event's markup, `e`, which is `name(args)`: checked as it is, and,
    /// if it calls something that needs `Dom` (at `depth` frames below this
    /// one: 0 for `onclick=${load(c)}`, 1 for the body of
    /// `oninput=${fn(s: String) { search(s) }}`), or a value that a function
    /// works out, checked again as what runs when the event happens.
    fn event(
        &mut self,
        e: &Expr,
        name: &str,
        args: &[Expr],
        depth: usize,
    ) -> Result<TExpr, CompileError> {
        let span = e.span;
        let closures = self.closures.len();
        let outer = self.event_probe.replace((self.outer.len() + depth, false));
        let first = self.expr(e);
        if name == "std/html.On"
            && let Ok(t) = &first
            && let Some(given) = self.html_message(t.ty, "Attr")
            && matches!(self.types.kind(given), TyKind::Fn(..))
            && let ExprKind::Str(event) = &args[0].kind
        {
            let instead = if event == "change" {
                "for what is chosen or typed, give the function to `oninput`, and for a checkbox, to `ayu:oncheck`"
            } else {
                "it says only that it happened, so write what the function gives in its place"
            };
            let given = self.name(given);
            return self.err(
                args[1].span,
                format!("on{event} takes a value, not a function ({given}): {instead}"),
            );
        }
        // `onclick=${oncancel()}`, which gives nothing: the part stays as it is.
        if name == "std/html.On"
            && let Ok(t) = &first
            && self.html_message(t.ty, "Attr") == Some(Types::UNIT)
            && let Some(page) = self.page_of()
            && page != Types::UNIT
            && let elems = self.elements_of(page)
            && let Some(now) = self
                .holders(&elems, span)
                .into_iter()
                .collect::<Option<Vec<_>>>()
            && now.len() == 1
        {
            self.event_probe = outer;
            self.closures.truncate(closures);
            let stays = Expr {
                kind: ExprKind::Block(Block {
                    stmts: vec![Stmt::Expr(args[1].clone())],
                    tail: Some(Box::new(Expr {
                        kind: ExprKind::Var(now[0].clone()),
                        span,
                    })),
                    span,
                }),
                span,
            };
            return self.expr(&Expr {
                kind: ExprKind::Ctor("std/html.On".into(), vec![args[0].clone(), stays]),
                span,
            });
        }
        let used = std::mem::replace(&mut self.event_probe, outer).is_some_and(|(_, u)| u);
        // Nor is a value worked out before anyone asks: a page of 10,000 rows,
        // each with a button that gives the list without the row, would make
        // 10,000 lists to be drawn.
        let mut works = false;
        if !used
            && name == "std/html.On"
            && let Ok(t) = &first
        {
            crate::verify::each_expr(t, &mut |e| {
                works |= matches!(e.kind, TExprKind::Call(..) | TExprKind::CallClosure { .. });
            });
        }
        if !used && !works {
            return first;
        }
        first?;
        self.closures.truncate(closures);
        let ex = |kind| Expr { kind, span };
        let text = |s: &str| ex(ExprKind::Str(s.to_string()));
        let then = match name {
            "std/html.On" if !used => ex(ExprKind::Ctor(
                "std/html.Late".to_string(),
                vec![
                    args[0].clone(),
                    ex(ExprKind::Lambda {
                        params: Vec::new(),
                        ret: None,
                        effects: Vec::new(),
                        body: Box::new(args[1].clone()),
                    }),
                ],
            )),
            "std/html.On" => ex(ExprKind::Ctor(
                "std/html.Do".to_string(),
                vec![
                    args[0].clone(),
                    text(""),
                    ex(ExprKind::Lambda {
                        params: vec![("?said".to_string(), None, span)],
                        ret: None,
                        effects: Vec::new(),
                        body: Box::new(args[1].clone()),
                    }),
                ],
            )),
            "std/html.OnInput" => ex(ExprKind::Ctor(
                "std/html.Do".to_string(),
                vec![text("input"), text(""), args[0].clone()],
            )),
            _ => {
                let to = match name {
                    "std/html.OnCheck" => "std/html.do_check",
                    "std/html.OnFile" => "std/html.do_file",
                    "std/html.on_form" => "std/html.do_form",
                    "std/html.on_key_event" => "std/html.do_key_event",
                    "std/html.on_pointer_event" => "std/html.do_pointer_event",
                    _ => "std/html.do_typed",
                };
                ex(ExprKind::Call(to.to_string(), args.to_vec()))
            }
        };
        self.expr(&then)
    }

    /// The value of `xs[i] = e` or `p.x = e`, whose `e` may not ask the
    /// server: its answer comes when the variable is no more.
    fn part_put(&mut self, value: &Expr) -> Result<TExpr, CompileError> {
        if self.event_probe.is_some_and(|(d, _)| d >= self.outer.len()) {
            return self.expr(value);
        }
        let outer = self.event_probe.replace((self.outer.len(), false));
        let put = self.expr(value);
        let used = std::mem::replace(&mut self.event_probe, outer).is_some_and(|(_, u)| u);
        if used {
            put?;
            let field = match &value.kind {
                ExprKind::Method(_, m, _) => m.strip_prefix(crate::parser::FIELD_PUT),
                _ => None,
            };
            let field = field.unwrap_or("f");
            return self.err(
                value.span,
                format!("what is assigned to a part of a variable cannot call what needs `Dom`, which may ask the server; write `x.with({field}: ...)` of a `let x`, whose type `derives With`: the answer comes back to the field"),
            );
        }
        put
    }

    /// `xs[i]`, and the value of `xs[i] = v`: `at` and `set` of a type that
    /// has elements by number.
    fn element(
        &mut self,
        obj: &Expr,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let put = method == crate::parser::ELEMENT_PUT;
        let obj = self.expr(obj)?;
        let oty = self.known(obj.ty, span)?;
        let head = match self.types.kind(oty) {
            TyKind::Adt(a, _) => self.g.adts[*a].name.clone(),
            _ => String::new(),
        };
        match head.as_str() {
            "Array" | "Bytes" => {}
            "Slice" if !put => {}
            "Slice" => {
                return self.err(
                    span,
                    "a Slice is read only, so its elements are not assigned; `to_array()` gives an Array of them",
                );
            }
            "Map" => {
                return self.err(
                    span,
                    "a Map has no `[]`: `m.get(k)` reads a key, which may not be there, and `m = m.insert(k, v)` sets one",
                );
            }
            _ => {
                let n = self.name(oty);
                return self.err(
                    span,
                    format!("type {n} has no `[]`: it is of an Array, a Slice and Bytes"),
                );
            }
        }
        self.method(obj, if put { "set" } else { "at" }, args, span)
    }

    /// The value of `p.f = v`: the struct with that field changed, its
    /// `where` checked.
    fn field_put(
        &mut self,
        obj: &Expr,
        field: &str,
        value: &Expr,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let of = self.expr(obj)?;
        let oty = self.known(of.ty, span)?;
        let n = self.name(oty);
        let TyKind::Adt(adt, targs) = self.types.kind(oty) else {
            return self.err(span, format!("type {n} has no fields to assign"));
        };
        let (adt, targs) = (*adt, targs.clone());
        let fields = match &self.g.adts[adt].kind {
            AdtKind::Struct { fields }
                if !is_tuple(&self.g.adts[adt].name) && !self.g.newtypes.contains(&adt) =>
            {
                fields.clone()
            }
            _ => {
                return self.err(
                    span,
                    format!("only a struct's fields are assigned, and '{n}' is not a struct with named fields; assign a new value"),
                );
            }
        };
        let Some(at) = fields.iter().position(|(f, _)| f == field) else {
            return self.err(span, format!("struct '{n}' has no field '{field}'"));
        };
        // The name follows the dot.
        self.sites.fields.push(FieldUse {
            at: Span {
                col: span.col + 1,
                ..span
            },
            adt,
            field: at,
        });
        if let Some(ins) = self.foreign_insides(adt) {
            let why = if ins.opaque {
                "it is opaque".to_string()
            } else {
                format!("its field '{}' is private", ins.private[0])
            };
            return self.err(
                span,
                format!("a field of '{n}' cannot be assigned outside its package {:?}: {why}; use a function of the package that gives a changed one", ins.package),
            );
        }
        // Read again for each field: a variable, or one made for it.
        let mut stmts = Vec::new();
        let from = match of.kind {
            TExprKind::Local(l) => l,
            _ => {
                let l = self.new_local(oty, None, span);
                stmts.push(TExpr {
                    kind: TExprKind::SetLocal(l, Box::new(of)),
                    ty: Types::UNIT,
                    span,
                });
                l
            }
        };
        let targs = self.read_args(&targs);
        let mut values = Vec::new();
        for (i, (_, fty)) in fields.iter().enumerate() {
            let ty = self.types.subst(*fty, &targs);
            if i == at {
                let v = self.expr(value)?;
                if !self.sub(v.ty, ty) {
                    self.expect(ty, &v, value.span)?;
                }
                values.push(v);
                continue;
            }
            let obj = TExpr {
                kind: TExprKind::Local(from),
                ty: oty,
                span,
            };
            values.push(TExpr {
                kind: TExprKind::Load {
                    obj: Box::new(obj),
                    offset: SLOT * i as u32,
                    take: false,
                },
                ty,
                span,
            });
        }
        let new = self.checked(adt, oty, values, span)?;
        if stmts.is_empty() {
            return Ok(new);
        }
        Ok(TExpr {
            kind: TExprKind::Block(stmts, Some(Box::new(new))),
            ty: oty,
            span,
        })
    }

    /// `x.with(f: e)`, `e` asking the server (it calls something that needs
    /// `Dom`): checked again as `{ let ?x = x; ?x.with_f(html.asked_on(?x,
    /// fn() { e }, fn(s) { Some(s.f) }, fn(s, c) { s.with_f(c) }, "f")) }`,
    /// so the answer comes back to the field.
    fn with_asking(
        &mut self,
        e: &Expr,
        obj: &Expr,
        method: &str,
        arg: &Expr,
    ) -> Result<TExpr, CompileError> {
        let span = e.span;
        let closures = self.closures.len();
        let outer = self.event_probe.replace((self.outer.len(), false));
        let first = self.expr(e);
        let used = std::mem::replace(&mut self.event_probe, outer).is_some_and(|(_, u)| u);
        if !used {
            return first;
        }
        first?;
        self.closures.truncate(closures);
        let field = method.strip_prefix("?with_").unwrap_or(method).to_string();
        let ex = |kind| Expr { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.to_string()));
        let lambda = |params: &[&str], body: Expr| {
            ex(ExprKind::Lambda {
                params: params.iter().map(|p| (p.to_string(), None, span)).collect(),
                ret: None,
                effects: Vec::new(),
                body: Box::new(body),
            })
        };
        let get = lambda(
            &["?s"],
            ex(ExprKind::Ctor(
                "Some".into(),
                vec![ex(ExprKind::Field(Box::new(var("?s")), field.clone()))],
            )),
        );
        let set = lambda(
            &["?s", "?c"],
            ex(ExprKind::Method(
                Box::new(var("?s")),
                method.to_string(),
                vec![var("?c")],
            )),
        );
        let asked = ex(ExprKind::Call(
            "std/html.asked_on".into(),
            vec![
                var("?x"),
                lambda(&[], arg.clone()),
                get,
                set,
                ex(ExprKind::Str(field)),
            ],
        ));
        let then = ex(ExprKind::Block(Block {
            stmts: vec![Stmt::Let {
                name: "?x".into(),
                mutable: false,
                ty: None,
                value: obj.clone(),
                span,
            }],
            tail: Some(Box::new(ex(ExprKind::Method(
                Box::new(var("?x")),
                method.to_string(),
                vec![asked],
            )))),
            span,
        }));
        self.expr(&then)
    }

    /// Notes a call that may ask the server while an event runs: one that
    /// needs `Dom` and gives a value, of the program's own (std/browser's and
    /// std/html's give theirs back where they belong), and `browser.fetch`
    /// and `html.asked_on`, whose answers come back to the type of their
    /// first or last argument's value.
    fn note_send(
        &mut self,
        fi: Option<usize>,
        name: &str,
        needed: Effects,
        params: &[Ty],
        ret: Ty,
        span: Span,
    ) {
        // (std/browser and std/html carry what an event asks themselves.)
        if !needed.contains(Effect::Dom)
            || self.event_probe.is_some_and(|(d, _)| d == self.outer.len())
            || self.decl.package.starts_with("std/")
        {
            return;
        }
        let decl = fi.map(|f| self.g.sigs[f].decl);
        let mut sure = false;
        let to = match decl {
            // (The value `done` or `op` gives, by its place in the parameters.)
            Some(d)
                if d.package == "std/browser"
                    && let Some(at) = match d.name.trim_start_matches("std/browser.") {
                        "fetch" => Some(2),
                        "run" | "after" | "debounce" | "debounce_as" => Some(1),
                        // (A method: its first is the clipboard.)
                        "std/browser:Clipboard.write_text" => Some(2),
                        _ => None,
                    } =>
            {
                sure = true;
                match self.types.kind(self.shallow(params[at])).clone() {
                    TyKind::Fn(_, r, _) => r,
                    _ => return,
                }
            }
            Some(d) if d.name == "std/html.asked_on" => params[0],
            // (What `src/parts.rs` writes keeps what a page worked out.)
            Some(d)
                if d.name
                    .rsplit('.')
                    .next()
                    .is_some_and(|n| n.starts_with("ayu_kept")) =>
            {
                return;
            }
            Some(d) if matches!(d.package.as_str(), "std/browser" | "std/html" | "std/js") => {
                return;
            }
            // What it asks for with an operation it is given (`later(Part.load)`,
            // `rows.map(fn(r) { r.save() })`) comes back to the operation's part.
            _ => {
                let library = decl.is_some_and(|d| d.package.starts_with("std/") || d.prelude);
                for p in params {
                    let TyKind::Fn(ps, r, may) = self.types.kind(self.shallow(*p)).clone() else {
                        continue;
                    };
                    let asks = may.contains(Effect::Dom) || may.has_vars();
                    let steps = ps.first().is_some_and(|p| self.zonk(*p) == self.zonk(r));
                    if asks || steps && !library {
                        let of_one = steps && !library;
                        self.cur.sends.push(Send {
                            to: r,
                            span,
                            name: name.to_string(),
                            given: !of_one,
                            sure: false,
                            takes: ps,
                        });
                    }
                }
                if library {
                    return;
                }
                ret
            }
        };
        self.cur.sends.push(Send {
            to,
            span,
            name: name.to_string(),
            given: false,
            sure,
            takes: params.to_vec(),
        });
    }

    /// Checks that what this body asks of the server comes back to `ret`,
    /// the type of its own value: the answer to a part's request finds its
    /// way back through where the part's value is put (`x.with_f(x.f.load())`,
    /// or `${p.f.view()}`), and nowhere else.
    fn sends_checked(&mut self, ret: Ty) -> Result<(), CompileError> {
        let ret = self.zonk(ret);
        let sends = std::mem::take(&mut self.cur.sends);
        // (A generic function's instances are those of its own check.)
        if self.concrete && !self.decl.generics.is_empty() {
            return Ok(());
        }
        for send in sends {
            let Send {
                span, name, given, ..
            } = send;
            let to = self.zonk(send.to);
            let part = match self.types.kind(to) {
                // `fn later[S](op: fn(S) -> S with Dom)`: a call of it is one
                // that asks for what `op` is of.
                TyKind::Param(..) => !self
                    .params
                    .iter()
                    .any(|p| matches!(self.types.kind(*p), TyKind::Fn(_, r, _) if *r == to)),
                TyKind::Var(_) | TyKind::Never => false,
                // (A test's page, or an app: they hold what they ask. And what
                // is drawn is no part: it may be given what is put in it. Nor is
                // JavaScript's.)
                TyKind::Adt(i, _)
                    if matches!(
                        self.g.adts[*i].name.as_str(),
                        "std/browser.Trial" | "std/browser.App" | "std/html.Html" | "std/js.Value"
                    ) =>
                {
                    false
                }
                _ => {
                    self.holds_part(to)
                        || send.sure
                        || to != Types::UNIT && send.takes.iter().any(|t| self.zonk(*t) == to)
                }
            };
            if !part {
                continue;
            }
            let name = name.trim_start_matches("std/");
            // Who calls this function sees that it asks by the type it gives:
            // a part, or what it was given.
            if to == ret
                && send.sure
                && self.cur.closure.is_none()
                && !self.holds_part(to)
                && !matches!(self.types.kind(to), TyKind::Param(..))
                && !self.params.contains(&to)
            {
                let t = self.name(to);
                return self.err(
                    span,
                    format!("'{name}' comes back later to the {t} it gives, and this function is given no {t} to come back to: ask in an operation, a function that takes a {t} and gives the next one"),
                );
            }
            if to != ret {
                let (t, r) = (self.name(to), self.name(ret));
                if given {
                    return self.err(
                        span,
                        format!("'{name}' is given a function that gives a {t}, and what it asks of the server comes back later to that {t}: here, where a {r} is given, it has no way back. Ask in an operation of the type that holds the {t}, whose answer gives its next value"),
                    );
                }
                return self.err(
                    span,
                    format!("'{name}' comes back later to the {t} it gives: here, where a {r} is given, it has no way back. Put that {t} in its place, as in `x.with(field: x.field.load())`, or call it where a {t} is given"),
                );
            }
        }
        Ok(())
    }

    /// Whether `ty` is a part, which is a struct of the program (a type of a
    /// standard package, an `App` that `main` gives, is none), or a tuple
    /// with one: a part and what it was given.
    fn holds_part(&self, ty: Ty) -> bool {
        let TyKind::Adt(i, args) = self.types.kind(ty) else {
            return false;
        };
        let adt = &self.g.adts[*i];
        if prelude_name(&adt.name).starts_with("Tuple") {
            return args.iter().any(|t| self.holds_part(*t));
        }
        matches!(adt.kind, AdtKind::Struct { .. }) && !adt.name.starts_with("std/")
    }

    /// Checks that this function declares every capability in `needed`.
    fn require(&mut self, needed: Effects, callee: &str, span: Span) -> Result<(), CompileError> {
        if self.in_contract && !needed.is_empty() {
            return self.err(
                span,
                format!("contracts may only call pure functions, but '{callee}' needs {needed}"),
            );
        }
        // A step of an app that the server draws, with no page to change
        // (std/browser's `pages`).
        let mut needed = needed;
        if self.decl.name == "std/browser:unshown" {
            needed = needed.minus(Effects::one(Effect::Dom));
        }
        // An event's markup that needs `Dom` runs when the event happens:
        // its check goes on, and it is checked again as a function.
        if let Some((depth, used)) = &mut self.event_probe
            && *depth == self.outer.len()
            && needed.contains(Effect::Dom)
        {
            *used = true;
            needed = needed.minus(Effects::one(Effect::Dom));
            if needed.is_empty() {
                return Ok(());
            }
        }
        if let Some(cx) = &mut self.cur.closure {
            match cx.allowed {
                None => cx.used = cx.used.union(needed),
                Some(allowed) => {
                    let missing = needed.minus(allowed);
                    if !missing.is_empty() && cx.written {
                        return self.err(
                            span,
                            format!("calling '{callee}' needs the capability {missing}, which this closure's header does not allow; change its clause to `with {}`", allowed.union(missing)),
                        );
                    }
                    if !missing.is_empty()
                        && let Some(fi) = self.mock_real
                    {
                        let target = prelude_name(&self.g.sigs[fi].decl.name);
                        return self.err(
                            span,
                            format!("calling '{callee}' needs the capability {missing}, which '{target}' does not have: what replaces a function may do only what it may"),
                        );
                    }
                    if !missing.is_empty() {
                        return self.err(
                            span,
                            format!("calling '{callee}' needs the capability {missing}, which this closure's type does not allow; add `with {}` to the function type it is passed as", allowed.union(missing)),
                        );
                    }
                }
            }
            return Ok(());
        }
        self.used_effects = self.used_effects.union(needed);
        let missing = needed.minus(self.effects);
        let fname = &self.decl.name;
        // Only a page has `Dom`, and a page runs the app that `main` returns
        // (SPEC §10.4): another `main` would draw nothing, and say nothing.
        if fname == "main"
            && needed.contains(Effect::Dom)
            && !matches!(&self.decl.ret, Some(TypeExpr::Named(n, _, _)) if n == "std/browser.App")
        {
            return self.err(
                span,
                format!("'{callee}' runs only in a browser (it needs the capability Dom), where `main` returns the app: `pub fn main() -> browser.App[State] with Dom`, built with `ayu build --target web`"),
            );
        }
        // A page is not there yet while its `main` runs, and cannot wait.
        if fname == "main"
            && needed.contains(Effect::Net)
            && matches!(&self.decl.ret, Some(TypeExpr::Named(n, _, _)) if n == "std/browser.App")
        {
            return self.err(
                span,
                format!("'{callee}' waits for a server (it needs the capability Net), which the `main` of a page cannot do; start it in `opened` or an event, with `browser.run`"),
            );
        }
        if fname == "main"
            && needed.contains(Effect::Spawn)
            && matches!(&self.decl.ret, Some(TypeExpr::Named(n, _, _)) if n == "std/browser.App")
        {
            return self.err(
                span,
                format!("'{callee}' needs the capability Spawn, and the `main` of a page cannot wait for a task; do it in a job, with `browser.run`"),
            );
        }
        if missing.is_empty() {
            return Ok(());
        }
        // `fn make() -> fn() -> Int with Stdio`: the clause is the returned
        // function's.
        let returned = self.decl.effects.is_empty()
            && matches!(&self.decl.ret, Some(TypeExpr::Fn { effects, .. }) if !effects.is_empty());
        let fix = if returned {
            format!(
                "the `with` after `-> fn(...)` is the returned function's; for '{fname}' itself, put the function type in parentheses: `-> (fn(...) -> T) with {missing}`"
            )
        } else if self.effects.is_empty() {
            format!("add `with {missing}` to the signature of '{fname}'")
        } else {
            format!(
                "change its clause to `with {}`",
                self.effects.union(missing)
            )
        };
        self.err(
            span,
            format!("calling '{callee}' needs the capability {missing}, which '{fname}' does not declare; {fix}"),
        )
    }

    /// `assert(cond)` and `assert_eq(left, right)`. Neither needs a capability:
    /// like a failed contract, a failed assertion stops the program.
    fn assert(
        &mut self,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<(TExprKind, Ty), CompileError> {
        let local = |l: u32, ty: Ty| TExpr {
            kind: TExprKind::Local(l),
            ty,
            span,
        };
        if name == "assert" {
            let mut args = self.args(name, &[Types::BOOL], args, span)?;
            let site = self
                .sites
                .id(SiteKind::Assert, &self.decl.name, "assert", span);
            let cond = Box::new(args.remove(0));
            return Ok((
                TExprKind::Assert {
                    site,
                    cond,
                    values: Vec::new(),
                },
                Types::UNIT,
            ));
        }
        let t = self.fresh();
        let args = self.args(name, &[t, t], args, span)?;
        let t = self.known(t, span)?;
        let primitive = [
            Types::INT,
            Types::FLOAT,
            Types::CHAR,
            Types::BOOL,
            Types::STRING,
        ]
        .contains(&t);
        // Other types compare by `Eq`, and show their values by `Show`: the
        // site then says `shown` (the values are their text), or `unshown`.
        let (eq, show) = if primitive {
            (None, None)
        } else {
            let Some(eq) = self.find_method(t, "eq") else {
                let n = self.name(t);
                return self.err(
                    span,
                    format!("assert_eq needs type {n} to implement trait 'Eq'; add `impl Eq for {n} {{ fn eq(self, other: {n}) -> Bool = ... }}`"),
                );
            };
            // Shown by a `to_string` of `self` alone.
            let show = self
                .find_method(t, "to_string")
                .filter(|&fi| self.g.sigs[fi].params.len() == 1);
            (Some(eq), show)
        };
        let ty_name = match (eq, show) {
            (None, _) => self.name(t),
            (Some(_), Some(_)) => "shown".to_string(),
            (Some(_), None) => "unshown".to_string(),
        };
        let site = self
            .sites
            .id(SiteKind::AssertEq, &self.decl.name, &ty_name, span);
        // Evaluate each side once, into a temporary.
        let mut stmts = Vec::new();
        let mut temps = Vec::new();
        for a in args {
            let l = self.new_local(t, None, span);
            stmts.push(TExpr {
                kind: TExprKind::SetLocal(l, Box::new(a)),
                ty: Types::UNIT,
                span,
            });
            temps.push(l);
        }
        let cond = match eq {
            None => TExpr {
                kind: TExprKind::Binary(
                    BinOp::Eq,
                    Box::new(local(temps[0], t)),
                    Box::new(local(temps[1], t)),
                ),
                ty: Types::BOOL,
                span,
            },
            Some(fi) => {
                let all = vec![local(temps[0], t), local(temps[1], t)];
                self.call_checked(fi, all, span)?
            }
        };
        let values = match (eq, show) {
            (None, _) => temps.iter().map(|l| local(*l, t)).collect(),
            (Some(_), Some(fi)) => {
                let mut out = Vec::new();
                for l in &temps {
                    let shown = self.call_checked(fi, vec![local(*l, t)], span)?;
                    // A debug run shows the sides' detailed text (SPEC §12.12).
                    out.push(match self.detailed_text(local(*l, t), t, span)? {
                        Some(detailed) => self.if_debug(detailed, shown, span),
                        None => shown,
                    });
                }
                out
            }
            (Some(_), None) => Vec::new(),
        };
        let check = TExpr {
            kind: TExprKind::Assert {
                site,
                cond: Box::new(cond),
                values,
            },
            ty: Types::UNIT,
            span,
        };
        Ok((TExprKind::Block(stmts, Some(Box::new(check))), Types::UNIT))
    }

    fn args(
        &mut self,
        name: &str,
        params: &[Ty],
        args: &[Expr],
        span: Span,
    ) -> Result<Vec<TExpr>, CompileError> {
        if params.len() != args.len() {
            return self.err(
                span,
                format!(
                    "'{name}' takes {} argument(s), but {} were given",
                    params.len(),
                    args.len()
                ),
            );
        }
        let mut out = Vec::with_capacity(args.len());
        for (arg, pty) in args.iter().zip(params) {
            let a = self.expr_with(arg, Some(*pty))?;
            // A value whose type is not known yet (a lambda's parameter
            // without a type) gets the parameter's with no capabilities
            // where a call would infer them: nothing says what it needs.
            if matches!(self.types.kind(self.shallow(a.ty)), TyKind::Var(_))
                && self.mentions_effects(*pty, &|e| e.is_open())
            {
                let pure = self.types.map_effects(*pty, &|e| {
                    if e.is_open() { e.concrete() } else { e }
                });
                self.unify(pure, a.ty);
            }
            self.expect(*pty, &a, arg.span)?;
            out.push(a);
        }
        Ok(out)
    }

    /// Checks `e`, knowing the type it should have. Closures use it to learn
    /// their parameter types and the capabilities they may use.
    fn expr_with(&mut self, e: &Expr, expected: Option<Ty>) -> Result<TExpr, CompileError> {
        match &e.kind {
            ExprKind::Lambda {
                params,
                ret,
                effects,
                body,
            } => self.lambda(params, ret.as_ref(), effects, body, expected, e.span),
            ExprKind::Var(name) => self.var_expr(name, expected, e.span),
            ExprKind::Field(obj, name) if let Some(t) = self.type_named(obj) => {
                self.method_value(&t, name, expected, e.span)
            }
            ExprKind::Call(..) => {
                self.call_expected = expected;
                self.expr(e)
            }
            ExprKind::Ctor(name, args) if args.is_empty() => match self.ctor_arity(name) {
                Some(n) if n > 0 => self.ctor_value(name, n, expected, e.span),
                _ => self.expr(e),
            },
            _ => self.expr(e),
        }
    }

    /// How many fields the constructor `name` has, if it is one.
    fn ctor_arity(&self, name: &str) -> Option<usize> {
        let &(adt, vi) = find(&self.g.ctors, &self.decl.package, name)?;
        match &self.g.adts[adt].kind {
            AdtKind::Enum { variants } => Some(variants[vi].fields.len()),
            _ => None,
        }
    }

    /// A constructor with fields used as a value: the function that makes
    /// one, `fn(a, b) { Name(a, b) }`, its parameters in the fields' order.
    /// Its types are the fields', or for a generic enum those `expected`
    /// gives, else what the uses of the value infer.
    fn ctor_value(
        &mut self,
        name: &str,
        n: usize,
        expected: Option<Ty>,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let params: Vec<(String, Option<TypeExpr>, Span)> =
            (0..n).map(|i| (format!("${i}"), None, span)).collect();
        // The fields the variant names are given by name, as anywhere else.
        let names: Vec<Option<String>> = match find(&self.g.ctors, &self.decl.package, name) {
            Some(&(adt, vi)) => match &self.g.adts[adt].kind {
                AdtKind::Enum { variants } => variants[vi].names.clone(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        let body = Expr {
            kind: ExprKind::Ctor(
                name.to_string(),
                params
                    .iter()
                    .enumerate()
                    .map(|(i, (p, _, _))| {
                        let var = Expr {
                            kind: ExprKind::Var(p.clone()),
                            span,
                        };
                        match names.get(i) {
                            Some(Some(label)) => Expr {
                                kind: ExprKind::Labelled(label.clone(), Box::new(var)),
                                span,
                            },
                            _ => var,
                        }
                    })
                    .collect(),
            ),
            span,
        };
        self.lambda(&params, None, &[], &body, expected, span)
    }

    /// The type `e` names, where it is written as a value (`Page` in
    /// `Page.parse`): one of the program's types, a builtin one, or a type
    /// parameter, and not a constant of the same name (a constructor
    /// without fields, whose value it would be). A newtype's constructor,
    /// `Meters(n)`, is named as its type is, and is no value to read from.
    fn type_named(&self, e: &Expr) -> Option<String> {
        let ExprKind::Ctor(t, none) = &e.kind else {
            return None;
        };
        let builtin = matches!(
            t.as_str(),
            "Int" | "Float" | "Float32" | "Char" | "Bool" | "String"
        );
        (none.is_empty()
            && self.ctor_arity(t).is_none_or(|n| n > 0)
            && (builtin
                || self.decl.generics.contains(t)
                || find(&self.g.type_names, &self.decl.package, t).is_some()))
        .then(|| t.clone())
    }

    /// `Type.name` as a value, as a closure that calls it (SPEC §4.7): of a
    /// function without `self`, `fn(a, b) { Type.name(a, b) }`; of a
    /// method, `fn(s: Type, a) { s.name(a) }`, its value the first
    /// argument. So it is compiled as that closure is, and costs what it
    /// costs. How many arguments it takes is its declaration's, or, for a
    /// method the compiler implements, the function type it is given as.
    fn method_value(
        &mut self,
        t: &str,
        name: &str,
        expected: Option<Ty>,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let var = |n: String| Expr {
            kind: ExprKind::Var(n),
            span,
        };
        let arg = |(i, labelled): (usize, Option<&String>)| {
            let v = var(format!("${i}"));
            match labelled {
                Some(l) => Expr {
                    kind: ExprKind::Labelled(l.clone(), Box::new(v)),
                    span,
                },
                None => v,
            }
        };
        let labels = |fi: usize, g: &Globals| -> Vec<Option<String>> {
            g.sigs[fi]
                .decl
                .params
                .iter()
                .map(|d| d.labelled.then(|| d.name.clone()))
                .collect()
        };
        let on = Expr {
            kind: ExprKind::Ctor(t.to_string(), Vec::new()),
            span,
        };
        if let Some((fi, _)) = self.assoc_fn(t, name) {
            let labels = labels(fi, self.g);
            let params: Vec<(String, Option<TypeExpr>, Span)> = (0..labels.len())
                .map(|i| (format!("${i}"), None, span))
                .collect();
            let call = Expr {
                kind: ExprKind::Method(
                    Box::new(on),
                    name.to_string(),
                    labels
                        .iter()
                        .enumerate()
                        .map(|(i, l)| arg((i, l.as_ref())))
                        .collect(),
                ),
                span,
            };
            return self.lambda(&params, None, &[], &call, expected, span);
        }
        // A method: its value is the first argument, of the type named. A
        // type with parameters of its own (`Array`) takes them from the
        // function type it is given as.
        let generic = find(&self.g.type_names, &self.decl.package, t)
            .is_some_and(|&a| !self.g.adts[a].params.is_empty());
        let head = match t {
            "Int" => Some(Head::Int),
            "Float" => Some(Head::Float),
            "Float32" => Some(Head::Float32),
            "Char" => Some(Head::Char),
            "Bool" => Some(Head::Bool),
            "String" => Some(Head::Str),
            _ => find(&self.g.type_names, &self.decl.package, t).map(|&a| Head::Adt(a)),
        };
        let declared = head
            .and_then(|h| self.g.methods.get(&(h, name.to_string())))
            .map(|m| m.pick())
            .filter(|&fi| {
                self.g.sigs[fi]
                    .decl
                    .owner
                    .as_ref()
                    .is_some_and(|o| o.has_self)
            });
        let given = expected
            .map(|x| self.shallow(x))
            .and_then(|x| match self.types.kind(x) {
                TyKind::Fn(ps, _, _) if !ps.is_empty() => Some(ps.len()),
                _ => None,
            });
        // A method the compiler builds in, or the prelude's for a builtin
        // type (`String.trim`): its arguments as a call writes them,
        // `round(scale: ..., round: ...)`.
        let receiver = match t {
            "Int" => Some(methods::Receiver::Int),
            "Float" => Some(methods::Receiver::Float),
            "Float32" => Some(methods::Receiver::Float32),
            "Char" => Some(methods::Receiver::Char),
            "Bool" => Some(methods::Receiver::Bool),
            "String" => Some(methods::Receiver::String),
            "Array" => Some(methods::Receiver::Array),
            "Bytes" => Some(methods::Receiver::Bytes),
            "List" => Some(methods::Receiver::List),
            "Option" => Some(methods::Receiver::Option),
            "Result" => Some(methods::Receiver::Result),
            _ => None,
        };
        let built = receiver.and_then(|on| {
            let m = methods::method_list(self.g, self.types, on)
                .into_iter()
                .find(|m| m.name == name)?;
            let inside = m.call.split_once('(')?.1.strip_suffix(')')?.to_string();
            let mut labels = vec![None];
            if !inside.is_empty() {
                for part in inside.split(", ") {
                    labels.push(part.split_once(": ").map(|(l, _)| l.to_string()));
                }
            }
            Some(labels)
        });
        let labels = match (declared, built) {
            (Some(fi), _) => labels(fi, self.g),
            (None, Some(labels)) => labels,
            (None, None) if receiver.is_none() && !self.decl.generics.iter().any(|g| g == t) => {
                return self.err(
                    span,
                    format!("type {t} has no method or function '{name}'; methods are defined in `impl {t} {{ ... }}`"),
                );
            }
            (None, None) => match given {
                Some(n) => vec![None; n],
                None => {
                    return self.err(
                        span,
                        format!("'{t}.{name}' is a value here, and how many arguments it takes is not known: say the function type it is, as in `let f: fn({t}) -> R = {t}.{name}`"),
                    );
                }
            },
        };
        let count = labels.len();
        if generic && given.is_none() {
            return self.err(
                span,
                format!("'{t}.{name}' is a value here, and the type arguments of {t} are not known: say the function type it is, as in `let f: fn({t}[Int]) -> R = {t}.{name}`"),
            );
        }
        let first = (!generic).then(|| TypeExpr::Named(t.to_string(), Vec::new(), span));
        let params: Vec<(String, Option<TypeExpr>, Span)> = (0..count)
            .map(|i| {
                (
                    format!("${i}"),
                    if i == 0 { first.clone() } else { None },
                    span,
                )
            })
            .collect();
        let call = Expr {
            kind: ExprKind::Method(
                Box::new(var("$0".to_string())),
                name.to_string(),
                labels
                    .iter()
                    .enumerate()
                    .skip(1)
                    .map(|(i, l)| arg((i, l.as_ref())))
                    .collect(),
            ),
            span,
        };
        self.lambda(&params, None, &[], &call, expected, span)
    }

    /// That `e`, a constant's value, is a constant expression (SPEC §6,
    /// "Constants"): literals, other constants, the operators on them,
    /// and arrays, constructors and structs of them. The compiler works it
    /// out: nothing in it is a call that runs.
    fn constant_expr(&self, e: &Expr) -> Result<(), CompileError> {
        let every = |es: &mut dyn Iterator<Item = &Expr>| -> Result<(), CompileError> {
            for x in es {
                self.constant_expr(x)?;
            }
            Ok(())
        };
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Char(_)
            | ExprKind::Bool(_)
            | ExprKind::Unit
            | ExprKind::Str(_) => Ok(()),
            ExprKind::Var(name)
                if self
                    .find_fn(name)
                    .is_some_and(|fi| is_const(self.g.sigs[fi].decl)) =>
            {
                let mut seen = Vec::new();
                if self.const_reaches(name, &mut seen) {
                    return self.err(
                        e.span,
                        format!("'{}' is worked out from itself, through {}", self.decl.name, seen.join(", ")),
                    );
                }
                Ok(())
            }
            ExprKind::Unary(_, x) => self.constant_expr(x),
            ExprKind::Binary(_, a, b) => {
                self.constant_expr(a)?;
                self.constant_expr(b)
            }
            ExprKind::List(xs) | ExprKind::Ctor(_, xs) => every(&mut xs.iter()),
            ExprKind::StructLit(_, fields) => every(&mut fields.iter().map(|(_, x, _)| x)),
            _ => self.err(
                e.span,
                "a constant's value is worked out by the compiler: literals, other constants, operators, and arrays, constructors and structs of them; for anything else, write a function",
            ),
        }
    }

    /// Whether constant `name`'s value reads this constant, through the
    /// constants in `seen` (which it fills, in order).
    fn const_reaches(&self, name: &str, seen: &mut Vec<String>) -> bool {
        if name == self.decl.name {
            return true;
        }
        if seen.iter().any(|s| s == name) {
            return false;
        }
        seen.push(name.to_string());
        let Some(fi) = self.find_fn(name) else {
            return false;
        };
        let decl = self.g.sigs[fi].decl;
        if !is_const(decl) {
            return false;
        }
        let mut names = Vec::new();
        let mut body = decl.body.clone();
        body.walk_mut(&mut |x: &mut Expr| {
            if let ExprKind::Var(n) = &x.kind {
                names.push(n.clone());
            }
        });
        names.into_iter().any(|n| self.const_reaches(&n, seen))
    }

    /// A variable, or a function used as a value: `fn(a, b) { name(a, b) }`.
    /// A function generic over capabilities is instantiated where it is used,
    /// as that lambda would be: from the function type `expected`, if known.
    fn var_expr(
        &mut self,
        name: &str,
        expected: Option<Ty>,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        if let Some(v) = self.find_var(name, span)? {
            return Ok(TExpr {
                kind: TExprKind::Local(v.index),
                ty: v.ty,
                span,
            });
        }
        let Some(fi) = self.find_fn(name) else {
            return self.err(span, format!("unknown variable '{name}'"));
        };
        // A constant is its value: the call of the function it is kept as.
        if is_const(self.g.sigs[fi].decl) {
            return self.call_checked(fi, Vec::new(), span);
        }
        // Its labels are its declaration's, not its type's: the value is
        // called by position, and the call inside writes them
        // (`fn(a, b) { name(a, scale: b) }`).
        let decl = self.g.sigs[fi].decl;
        let expected = expected.filter(|_| !decl.effect_params.is_empty());
        let params: Vec<(String, Option<TypeExpr>, Span)> = (0..decl.params.len())
            .map(|i| (format!("${i}"), None, span))
            .collect();
        let call = Expr {
            kind: ExprKind::Call(
                name.to_string(),
                params
                    .iter()
                    .zip(&decl.params)
                    .map(|((p, _, _), d)| {
                        let var = Expr {
                            kind: ExprKind::Var(p.clone()),
                            span,
                        };
                        if !d.labelled {
                            return var;
                        }
                        Expr {
                            kind: ExprKind::Labelled(d.name.clone(), Box::new(var)),
                            span,
                        }
                    })
                    .collect(),
            ),
            span,
        };
        self.lambda(&params, None, &[], &call, expected, span)
    }

    fn lambda(
        &mut self,
        params: &[(String, Option<TypeExpr>, Span)],
        ret: Option<&TypeExpr>,
        effects: &[(String, Span)],
        body: &Expr,
        expected: Option<Ty>,
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let expected = match expected
            .map(|t| self.shallow(t))
            .map(|t| self.types.kind(t).clone())
        {
            Some(TyKind::Fn(ps, r, e)) if ps.len() == params.len() => Some((ps, r, e)),
            _ => None,
        };
        let mut ptys = Vec::new();
        for (i, (_, ty, pspan)) in params.iter().enumerate() {
            let t = match ty {
                Some(t) => self.resolve(t)?,
                None => self.fresh(),
            };
            if let Some((ps, _, _)) = &expected
                && !self.unify(ps[i], t)
                && !self.sub(ps[i], t)
            {
                let (a, b) = (self.name(ps[i]), self.name(t));
                let hint = self.purity_hint(ps[i], t);
                return self.err(
                    *pspan,
                    format!("type mismatch: this parameter should have type {a}, not {b}{hint}"),
                );
            }
            ptys.push(t);
        }
        let rty = match ret {
            Some(t) => self.resolve(t)?,
            None => self.fresh(),
        };
        if let Some((_, r, _)) = &expected {
            self.unify(*r, rty);
        }
        // The closure's own frame. Local 0 is the closure object itself
        // (`env`), through which the captured values arrive.
        let env_ty = self
            .types
            .intern(TyKind::Fn(Vec::new(), Types::UNIT, Effects::NONE));
        // The capabilities it may use: those its header writes after `with`,
        // or else those of the function type it is used as, if known.
        let mut written = None;
        for (name, espan) in effects {
            let e = resolve_effect(name, &self.decl.package, &self.decl.effect_params, *espan)?;
            written = Some(written.unwrap_or(Effects::NONE).union(e));
        }
        let frame = Frame {
            scopes: vec![HashMap::new()],
            ret: rty,
            closure: Some(ClosureCx {
                allowed: written.or(expected
                    .as_ref()
                    .map(|(_, _, e)| *e)
                    .filter(|e| !e.is_open())),
                written: written.is_some(),
                ..ClosureCx::default()
            }),
            ..Frame::default()
        };
        self.outer.push(std::mem::replace(&mut self.cur, frame));
        let in_contract = std::mem::replace(&mut self.in_contract, false);
        let result = (|| {
            self.new_local(env_ty, None, span);
            for ((name, _, pspan), t) in params.iter().zip(&ptys) {
                if self.cur.scopes[0].contains_key(name) {
                    return self.err(*pspan, format!("duplicate parameter '{name}'"));
                }
                self.declare(name, *t, false, *pspan);
            }
            let mut b = self.expr(body)?;
            b = self.js_let_go(b, rty);
            self.expect(rty, &b, body.span)?;
            self.sends_checked(rty)?;
            Ok(b)
        })();
        self.in_contract = in_contract;
        let frame = std::mem::replace(&mut self.cur, self.outer.pop().unwrap());
        let b = result?;
        let cx = frame.closure.as_ref().unwrap();
        let effects = cx.allowed.unwrap_or(cx.used);
        // Where the type it is used as leaves the result's capabilities to
        // the call (`-> fn() with e`), the result's own say what it needs.
        let fret =
            if self.mentions_effects(rty, &|e| e.is_open()) && self.shallow(b.ty) != Types::NEVER {
                b.ty
            } else {
                rty
            };
        let fty = self.types.intern(TyKind::Fn(ptys.clone(), fret, effects));
        // Prologue: copy the captured values out of `env` into locals.
        let mut stmts = Vec::new();
        let mut captures = Vec::new();
        for (i, (outer, inner, ty)) in cx.captures.iter().enumerate() {
            let env = TExpr {
                kind: TExprKind::Local(0),
                ty: env_ty,
                span,
            };
            let load = TExpr {
                kind: TExprKind::Load {
                    obj: Box::new(env),
                    offset: CLOSURE_ENV + SLOT * i as u32,
                    take: false,
                },
                ty: *ty,
                span,
            };
            stmts.push(TExpr {
                kind: TExprKind::SetLocal(*inner, Box::new(load)),
                ty: Types::UNIT,
                span,
            });
            captures.push(TExpr {
                kind: TExprKind::Local(*outer),
                ty: *ty,
                span,
            });
        }
        let ty = b.ty;
        let body = if stmts.is_empty() {
            b
        } else {
            TExpr {
                kind: TExprKind::Block(stmts, Some(Box::new(b))),
                ty,
                span,
            }
        };
        let index = self.closures.len();
        let mut params = vec![env_ty];
        params.extend(ptys);
        self.closures.push(PendingClosure {
            name: format!("{}.fn{}", self.decl.name, index + 1),
            params,
            ret: rty,
            effects,
            frame,
            body,
            span,
        });
        let tmp = self.new_local(fty, None, span);
        Ok(TExpr {
            kind: TExprKind::MakeClosure {
                func: index,
                captures,
                tmp,
            },
            ty: fty,
            span,
        })
    }

    /// Why a lambda's parameter annotated with function type `have` does not
    /// fit `want`, when only their capabilities differ: a function type
    /// written without `with` is pure, here as everywhere.
    fn purity_hint(&mut self, want: Ty, have: Ty) -> String {
        let (want, have) = (self.zonk(want), self.zonk(have));
        let (TyKind::Fn(wp, wr, we), TyKind::Fn(hp, hr, he)) =
            (self.types.kind(want).clone(), self.types.kind(have).clone())
        else {
            return String::new();
        };
        if we == he || wp.len() != hp.len() {
            return String::new();
        }
        let plain = |this: &mut Self, ps: &[Ty], r: Ty| {
            this.types.intern(TyKind::Fn(ps.to_vec(), r, Effects::NONE))
        };
        let (w, h) = (plain(self, &wp, wr), plain(self, &hp, hr));
        if !self.trying(|c| c.unify(w, h)) {
            return String::new();
        }
        if we.is_open() {
            // The rest is the callee's capability variable, which the call binds.
            format!(
                "; write at least `with {}` in the annotation",
                we.concrete()
            )
        } else if he.is_empty() {
            format!("; a function type without `with` is pure: write `with {we}` in the annotation")
        } else {
            format!("; write `with {we}` in the annotation")
        }
    }

    /// `f(args)` where `f` is a closure value.
    fn call_closure(
        &mut self,
        callee: TExpr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let t = self.shallow(callee.ty);
        let TyKind::Fn(params, ret, effects) = self.types.kind(t).clone() else {
            if matches!(self.types.kind(t), TyKind::Var(_)) {
                return self.err(
                    span,
                    format!("cannot call '{name}' before its type is known; annotate it, as in `{name}: fn(Int) -> Int`"),
                );
            }
            let n = self.name(t);
            if name == "this function value" {
                return self.err(
                    span,
                    format!("cannot call a value of type {n}; only functions can be called (or piped into with `|>`)"),
                );
            }
            return self.err(span, format!("'{name}' is not a function; it has type {n}"));
        };
        let args = self.args(name, &params, args, span)?;
        self.require(effects, name, span)?;
        self.note_send(None, name, effects, &params, ret, span);
        let tmp = self.new_local(callee.ty, None, span);
        Ok(TExpr {
            kind: TExprKind::CallClosure {
                callee: Box::new(callee),
                args,
                tmp,
            },
            ty: ret,
            span,
        })
    }

    fn match_expr(
        &mut self,
        scrut: &Expr,
        arms: &[Arm],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        // A parameter written as a pattern (see `parser::match_params`).
        let param =
            matches!(&scrut.kind, ExprKind::Var(n) if n.starts_with(crate::parser::PARAM_PREFIX));
        if arms
            .iter()
            .any(|a| matches!(a.pat.kind, PatternKind::Seq(_)))
        {
            return self.seq_match(scrut, arms, span, param);
        }
        let of = scrut;
        let scrut = self.expr(scrut)?;
        let st = self.shallow(scrut.ty);
        // `fn(_: ()) -> ...`: a parameter that is `_` takes nothing apart,
        // so its body is the function's, whatever the parameter's type.
        if param
            && st == Types::UNIT
            && matches!(arms, [a] if a.guard.is_none() && matches!(a.pat.kind, PatternKind::Wild))
        {
            return self.expr(&arms[0].body);
        }
        if st == Types::UNIT || st == Types::NEVER {
            let n = self.name(st);
            return self.err(span, format!("cannot match on a value of type {n}"));
        }
        let local = self.new_local(scrut.ty, None, span);
        let mut tarms = Vec::new();
        let mut ty = Types::NEVER;
        for arm in arms {
            self.cur.scopes.push(HashMap::new());
            let result = self.arm(arm, scrut.ty, Some(of));
            self.cur.scopes.pop();
            let mut tarm = result?;
            tarm.body = self.js_let_go(tarm.body, ty);
            if self.is_js_value(ty) && self.shallow(tarm.body.ty) == Types::UNIT {
                tarms = tarms
                    .into_iter()
                    .map(|a: TArm| TArm {
                        body: self.js_let_go(a.body, Types::UNIT),
                        ..a
                    })
                    .collect();
                ty = Types::UNIT;
            }
            ty = self.join(ty, tarm.body.ty, arm.body.span)?;
            tarms.push(tarm);
        }
        self.check_exhaustive(scrut.ty, &tarms, span, param)?;
        Ok(TExpr {
            kind: TExprKind::Match {
                scrut: Box::new(scrut),
                local,
                arms: tarms,
                reuse: None,
            },
            ty,
            span,
        })
    }

    /// A `match` with array patterns (`[]`, `[a, b]`, `[first, ..rest]`,
    /// `[..init, last]`) on an array or a slice, as tests of the length:
    ///
    /// ```text
    /// ?seq = scrut
    /// { let ?n = ?seq.len()
    ///   if ?n <= 0 { a }                                  // [] => a
    ///   else { let x = ?seq.at(0); let rest = ?seq.slice(1, ?n); b } }
    ///                                                     // [x, ..rest] => b
    /// ```
    ///
    /// The arms cover every length when one of them takes `n` elements or
    /// more and others take each length below `n`; only arms whose elements
    /// match anything and that have no guard count. The last such arm is
    /// not tested: it is what is left. An arm whose elements may not match,
    /// or with a guard, goes on to the next:
    ///
    /// ```text
    /// match if ?n >= 1 { Some(?seq.at(0)) } else { None } {
    ///   Some(0) => a                                      // [0, ..] => a
    ///   _ => the arms after it
    /// }
    /// ```
    fn seq_match(
        &mut self,
        scrut: &Expr,
        arms: &[Arm],
        span: Span,
        param: bool,
    ) -> Result<TExpr, CompileError> {
        let value = self.expr(scrut)?;
        let ty = self.known(value.ty, scrut.span)?;
        let array = match self.types.kind(ty) {
            TyKind::Adt(a, _) if *a == ARRAY => Some(true),
            TyKind::Adt(a, _) if self.g.adts[*a].name == self.slice_name() => Some(false),
            _ => None,
        };
        let Some(array) = array else {
            let n = self.name(ty);
            let at = arms
                .iter()
                .find(|a| matches!(a.pat.kind, PatternKind::Seq(_)))
                .map_or(span, |a| a.pat.span);
            let hint = match self.types.kind(ty) {
                TyKind::Adt(a, _) if prelude_name(&self.g.adts[*a].name) == "List" => {
                    "; a List is taken apart with `Cons(first, rest)` and `Nil`"
                }
                TyKind::Adt(a, _) if *a == BYTES => "; (later) for Bytes",
                _ => "",
            };
            return self.err(
                at,
                format!("an array pattern matches an Array or a Slice, found {n}{hint}"),
            );
        };
        fn irrefutable(p: &Pattern) -> bool {
            match &p.kind {
                PatternKind::Wild | PatternKind::Bind(_) => true,
                PatternKind::Ctor(name, subs) => is_tuple(name) && subs.iter().all(irrefutable),
                PatternKind::Struct(_, fields) => fields.iter().all(|(_, p, _)| irrefutable(p)),
                _ => false,
            }
        }
        // What each arm takes: the least length, whether more is taken, and
        // whether it then always matches.
        struct Shape<'a> {
            front: &'a [Pattern],
            rest: Option<&'a Option<String>>,
            back: &'a [Pattern],
            whole: Option<&'a str>,
            sure: bool,
        }
        let mut shapes = Vec::new();
        for arm in arms {
            let shape = match &arm.pat.kind {
                PatternKind::Seq(seq) => Shape {
                    front: &seq.front,
                    rest: seq.rest.as_ref(),
                    back: &seq.back,
                    whole: None,
                    sure: arm.guard.is_none() && seq.front.iter().chain(&seq.back).all(irrefutable),
                },
                PatternKind::Wild => Shape {
                    front: &[],
                    rest: Some(&None),
                    back: &[],
                    whole: None,
                    sure: arm.guard.is_none(),
                },
                PatternKind::Bind(name) => Shape {
                    front: &[],
                    rest: Some(&None),
                    back: &[],
                    whole: Some(name),
                    sure: arm.guard.is_none(),
                },
                _ => {
                    return self.err(
                        arm.pat.span,
                        "expected an array pattern, as the other arms are: `[]`, `[a, b]`, `[first, ..rest]`, a name or `_`".to_string(),
                    );
                }
            };
            shapes.push(shape);
        }
        // The lengths the sure arms take, in order; `open` is the least
        // length from which every one is taken.
        let mut exact = std::collections::BTreeSet::new();
        let mut open: Option<usize> = None;
        let mut last = None;
        for (i, (shape, arm)) in shapes.iter().zip(arms).enumerate() {
            let covered = |exact: &std::collections::BTreeSet<usize>, open: Option<usize>| {
                open.is_some_and(|m| (0..m).all(|k| exact.contains(&k)))
            };
            if covered(&exact, open) {
                return self.err(
                    arm.pat.span,
                    "this arm is never reached: the arms before it match an array of every length"
                        .to_string(),
                );
            }
            if !shape.sure {
                continue;
            }
            let least = shape.front.len() + shape.back.len();
            if shape.rest.is_some() {
                open = Some(open.map_or(least, |m| m.min(least)));
            } else {
                exact.insert(least);
            }
            if covered(&exact, open) {
                last = Some(i);
            }
        }
        let Some(last) = last else {
            let shown = |n: usize, more: bool| {
                let mut parts = vec!["_"; n];
                if more {
                    parts.push("..");
                }
                format!("[{}]", parts.join(", "))
            };
            // Each length below the open one that no arm takes, or, with no
            // open arm, each up to the longest and all above it.
            let top = open.unwrap_or_else(|| exact.last().map_or(0, |m| m + 1));
            let mut missing: Vec<String> = (0..top)
                .filter(|k| !exact.contains(k))
                .map(|k| shown(k, false))
                .collect();
            if open.is_none() {
                missing.push(shown(top, true));
            }
            missing.truncate(4);
            if param {
                return self.err(
                    span,
                    format!("a parameter's pattern must match every value, and this one does not match {}; take the value and `match` it in the body", missing.join(", ")),
                );
            }
            return self.err(
                span,
                format!("non-exhaustive match: not covered: {}", missing.join(", ")),
            );
        };
        // The prelude's `Slice`, under the name it has in this program.
        let slice_name = self.slice_name();
        let ex = |kind| Expr { kind, span };
        let var = |n: &str| ex(ExprKind::Var(n.to_string()));
        let int = |n: usize| ex(ExprKind::Int(n as i64));
        let method = |m: &str, args: Vec<Expr>| {
            ex(ExprKind::Method(Box::new(var("?seq")), m.to_string(), args))
        };
        let binary = |op, l: Expr, r: Expr| ex(ExprKind::Binary(op, Box::new(l), Box::new(r)));
        let let_ = |name: &str, value: Expr| Stmt::Let {
            name: name.to_string(),
            mutable: false,
            ty: None,
            value,
            span,
        };
        let block = |stmts: Vec<Stmt>, tail: Expr| Block {
            stmts,
            tail: Some(Box::new(tail)),
            span,
        };
        // The elements are read without a check, as the length was tested:
        // an array's by `?get`, a slice's from its array (`?of`, counted
        // from `?from`: the slice is taken apart first, so that the part
        // made of its fields can be made in its place).
        let at = |index: Expr| {
            if array {
                method("?get", vec![index])
            } else {
                let index = binary(BinOp::Add, var("?from"), index);
                ex(ExprKind::Method(
                    Box::new(var("?of")),
                    "?get".to_string(),
                    vec![index],
                ))
            }
        };
        let slice = |of: Expr, from: Expr, count: Expr| {
            ex(ExprKind::StructLit(
                slice_name.clone(),
                vec![
                    ("of".to_string(), of, span),
                    ("from".to_string(), from, span),
                    ("count".to_string(), count, span),
                ],
            ))
        };
        // The elements an arm reads, the front's from the start and the
        // back's from the end, with their patterns.
        let elements = |shape: &Shape| -> Vec<(Expr, Pattern)> {
            let front = shape
                .front
                .iter()
                .enumerate()
                .map(|(i, p)| (at(int(i)), p.clone()));
            let back = shape.back.iter().enumerate().map(|(i, p)| {
                let index = binary(BinOp::Sub, var("?n"), int(shape.back.len() - i));
                (at(index), p.clone())
            });
            front.chain(back).collect()
        };
        // `let rest = ?seq.slice(front, ?n - back)`, and `let name = ?seq`.
        let bound = |shape: &Shape| -> Vec<Stmt> {
            let mut stmts = Vec::new();
            if let Some(Some(name)) = shape.rest {
                let taken = shape.front.len() + shape.back.len();
                let count = binary(BinOp::Sub, var("?n"), int(taken));
                let (of, from) = if array {
                    (var("?seq"), int(shape.front.len()))
                } else {
                    (
                        var("?of"),
                        binary(BinOp::Add, var("?from"), int(shape.front.len())),
                    )
                };
                stmts.push(let_(name, slice(of, from, count)));
            }
            if let Some(name) = shape.whole {
                let all = if array {
                    var("?seq")
                } else {
                    slice(var("?of"), var("?from"), var("?n"))
                };
                stmts.push(let_(name, all));
            }
            stmts
        };
        // The test of the length. `[]` is `?n <= 0`, so that what is left
        // after it is known to be 1 or more without knowing that a length
        // is not negative.
        let long_enough = |shape: &Shape| -> Option<Expr> {
            let least = shape.front.len() + shape.back.len();
            match (shape.rest.is_some(), least) {
                (true, 0) => None,
                (true, _) => Some(binary(BinOp::Ge, var("?n"), int(least))),
                (false, 0) => Some(binary(BinOp::Le, var("?n"), int(0))),
                (false, _) => Some(binary(BinOp::Eq, var("?n"), int(least))),
            }
        };
        let mut chain: Option<Expr> = None;
        for (i, (shape, arm)) in shapes.iter().zip(arms).enumerate().rev() {
            if i > last {
                // Refused above.
                continue;
            }
            let parts = elements(shape);
            let lets = bound(shape);
            let here = if shape.sure {
                // `{ let rest = ...; match ?seq.at(0) { x => body } }`.
                let mut body = arm.body.clone();
                for (value, pat) in parts.into_iter().rev() {
                    if matches!(pat.kind, PatternKind::Wild) {
                        continue;
                    }
                    let one = Arm {
                        pat,
                        guard: None,
                        body,
                        span: arm.span,
                    };
                    body = ex(ExprKind::Match(Box::new(value), vec![one]));
                }
                let body = block(lets, body);
                match (long_enough(shape), chain.take()) {
                    (Some(cond), Some(next)) if i < last => {
                        ex(ExprKind::If(Box::new(cond), body, Some(Box::new(next))))
                    }
                    _ => ex(ExprKind::Block(body)),
                }
            } else {
                let next = chain
                    .take()
                    .expect("an arm that may not match is not the last");
                // `match if long { Some((a, b)) } else { None } { Some((p, q)) if g => body, _ => next }`
                let (values, pats): (Vec<Expr>, Vec<Pattern>) = parts.into_iter().unzip();
                let mk = |kind| Pattern {
                    kind,
                    span: arm.pat.span,
                };
                let (packed, pat) = match values.len() {
                    0 => (ex(ExprKind::Unit), mk(PatternKind::Wild)),
                    1 => (
                        values.into_iter().next().expect("one"),
                        pats.into_iter().next().expect("one"),
                    ),
                    n => {
                        let name = crate::parser::tuple_name(n, arm.pat.span)?;
                        (
                            ex(ExprKind::Ctor(name.clone(), values)),
                            mk(PatternKind::Ctor(name, pats)),
                        )
                    }
                };
                let some = ex(ExprKind::Ctor("Some".into(), vec![packed]));
                let tried = match long_enough(shape) {
                    Some(cond) => ex(ExprKind::If(
                        Box::new(cond),
                        block(Vec::new(), some),
                        Some(Box::new(ex(ExprKind::Ctor("None".into(), Vec::new())))),
                    )),
                    None => some,
                };
                let guard = arm
                    .guard
                    .as_ref()
                    .map(|g| ex(ExprKind::Block(block(lets.clone(), g.clone()))));
                let matched = Arm {
                    pat: mk(PatternKind::Ctor("Some".into(), vec![pat])),
                    guard,
                    body: ex(ExprKind::Block(block(lets, arm.body.clone()))),
                    span: arm.span,
                };
                let other = Arm {
                    pat: mk(PatternKind::Wild),
                    guard: None,
                    body: next,
                    span: arm.span,
                };
                ex(ExprKind::Match(Box::new(tried), vec![matched, other]))
            };
            chain = Some(here);
        }
        let chain = chain.expect("a match has an arm");
        let whole = if array {
            block(vec![let_("?n", method("len", Vec::new()))], chain)
        } else {
            // `match ?seq { Slice { of: ?of, from: ?from, count: ?n } => ... }`
            let mk = |kind| Pattern { kind, span };
            let bind =
                |f: &str, to: &str| (f.to_string(), mk(PatternKind::Bind(to.to_string())), span);
            let apart = Arm {
                pat: mk(PatternKind::Struct(
                    slice_name.clone(),
                    vec![
                        bind("of", "?of"),
                        bind("from", "?from"),
                        bind("count", "?n"),
                    ],
                )),
                guard: None,
                body: chain,
                span,
            };
            block(
                Vec::new(),
                ex(ExprKind::Match(Box::new(var("?seq")), vec![apart])),
            )
        };
        self.cur.scopes.push(HashMap::new());
        let tmp = self.declare("?seq", ty, false, span);
        let set = TExpr {
            kind: TExprKind::SetLocal(tmp, Box::new(value)),
            ty: Types::UNIT,
            span,
        };
        let body = self.block(&whole);
        self.cur.scopes.pop();
        let body = body?;
        let ty = body.ty;
        Ok(TExpr {
            kind: TExprKind::Block(vec![set], Some(Box::new(body))),
            ty,
            span,
        })
    }

    /// The prelude's `Slice`, under the name it has in this program: a
    /// program with a `Slice` of its own has the prelude's renamed.
    fn slice_name(&self) -> String {
        let renamed = format!("{}Slice", crate::PRELUDE_PREFIX);
        if self.g.adts.iter().any(|a| a.name == renamed) {
            renamed
        } else {
            "Slice".to_string()
        }
    }

    /// An arm of a `match`, of the value `of` where it is known by a name.
    fn arm(&mut self, arm: &Arm, scrut_ty: Ty, of: Option<&Expr>) -> Result<TArm, CompileError> {
        let pat = self.pattern(&arm.pat, scrut_ty)?;
        let guard = match &arm.guard {
            Some(g) => {
                let tg = self.expr(g)?;
                self.expect(Types::BOOL, &tg, g.span)?;
                Some(tg)
            }
            None => None,
        };
        let known = self.taken_from.len();
        if let (Some(scrut), PatternKind::Ctor(ctor, subs)) = (of, &arm.pat.kind) {
            for (i, sub) in subs.iter().enumerate() {
                if let PatternKind::Bind(n) = &sub.kind {
                    let from = (scrut.clone(), ctor.clone(), i, subs.len());
                    self.taken_from.push((n.clone(), from));
                }
            }
        }
        // `Open(page) => page.view(...)`: a part placed as in markup's hole.
        let placed = match &arm.body.kind {
            ExprKind::Method(..) if self.taken_from.len() > known => {
                self.placed("", &arm.body, arm.body.span)
            }
            _ => Ok(None),
        };
        let body = match placed {
            Ok(Some(e)) => Ok(e),
            Ok(None) => self.expr(&arm.body),
            Err(e) => Err(e),
        };
        self.taken_from.truncate(known);
        let body = body?;
        Ok(TArm {
            pat,
            guard,
            body,
            restore: None,
            put_back: None,
        })
    }

    /// A field the variant's declaration names is given by that name, and
    /// one it does not name by position (SPEC §4, "Named fields of a
    /// variant"): one way to write each value and each pattern.
    fn labels_as_declared(
        &self,
        ctor: &str,
        names: &[Option<String>],
        labels: &[Option<&str>],
        span: Span,
    ) -> Result<(), CompileError> {
        for (i, label) in labels.iter().enumerate() {
            if label.is_none()
                && let Some(Some(n)) = names.get(i)
            {
                let all: Vec<String> = names
                    .iter()
                    .map(|n| match n {
                        Some(n) => format!("{n}: ..."),
                        None => "...".to_string(),
                    })
                    .collect();
                return self.err(
                    span,
                    format!(
                        "'{ctor}' names its fields, so they are given by name: field {} is `{n}:`, as in '{ctor}({})'",
                        i + 1,
                        all.join(", ")
                    ),
                );
            }
        }
        Ok(())
    }

    /// Checks that `label` names field `i` of the variant `ctor`, whose
    /// fields are named `names`: labels name the fields in the order
    /// declared, as a call's name its labelled parameters.
    fn field_label(
        &self,
        ctor: &str,
        names: &[Option<String>],
        i: usize,
        label: &str,
        span: Span,
    ) -> Result<(), CompileError> {
        match names.get(i) {
            Some(Some(n)) if n == label => Ok(()),
            Some(Some(n)) => {
                let all: Vec<&str> = names.iter().map(|n| n.as_deref().unwrap_or("_")).collect();
                let why = if names.iter().any(|n| n.as_deref() == Some(label)) {
                    "; the fields are given in the order declared"
                } else {
                    ""
                };
                self.err(
                    span,
                    format!("`{label}:` is not the name of field {} of '{ctor}', which is `{n}`{why}: '{ctor}({})'", i + 1, all.join(", ")),
                )
            }
            Some(None) => self.err(
                span,
                format!("field {} of '{ctor}' has no name, so it is given by position: name it in the declaration to label it", i + 1),
            ),
            None => self.err(span, format!("'{ctor}' has {} field(s)", names.len())),
        }
    }

    fn pattern(&mut self, p: &Pattern, ty: Ty) -> Result<TPat, CompileError> {
        let span = p.span;
        Ok(match &p.kind {
            PatternKind::Wild => TPat::Wild,
            PatternKind::Bind(name) => {
                if self.cur.scopes.last().unwrap().contains_key(name) {
                    return self.err(span, format!("'{name}' is bound twice in this pattern"));
                }
                TPat::Bind(self.declare(name, ty, false, span))
            }
            PatternKind::Str(text) => {
                if !self.unify(ty, Types::STRING) {
                    let t = self.name(ty);
                    return self.err(
                        span,
                        format!("expected a pattern of type {t}, found a string"),
                    );
                }
                TPat::Str(text.clone())
            }
            PatternKind::Char(c) => {
                if !self.unify(ty, Types::CHAR) {
                    let t = self.name(ty);
                    return self.err(
                        span,
                        format!("expected a pattern of type {t}, found a character"),
                    );
                }
                TPat::Char(*c)
            }
            PatternKind::Int(n) => {
                if !self.unify(ty, Types::INT) {
                    let t = self.name(ty);
                    return self.err(
                        span,
                        format!("expected a pattern of type {t}, found an integer"),
                    );
                }
                TPat::Int(*n)
            }
            PatternKind::Bool(b) => {
                if !self.unify(ty, Types::BOOL) {
                    let t = self.name(ty);
                    return self.err(
                        span,
                        format!("expected a pattern of type {t}, found a boolean"),
                    );
                }
                TPat::Bool(*b)
            }
            PatternKind::Ctor(name, subs) => {
                let Some(&(adt, vi)) = find(&self.g.ctors, &self.decl.package, name) else {
                    let why = hidden(name, |n| self.g.ctors.contains_key(n));
                    return self.err(span, format!("unknown constructor '{name}'{why}"));
                };
                self.check_ctor_visible(adt, name, span)?;
                let (targs, cty) = self.instantiate_adt(adt);
                if !self.unify(ty, cty) {
                    let t = self.name(ty);
                    let owner = self.g.adts[adt].name.clone();
                    if is_tuple(&owner) {
                        return self.err(
                            span,
                            format!(
                                "a pattern for a tuple of {} elements, but the value has type {t}",
                                subs.len()
                            ),
                        );
                    }
                    return self.err(
                        span,
                        format!(
                            "constructor '{name}' belongs to {owner}, but the value has type {t}"
                        ),
                    );
                }
                let AdtKind::Enum { variants } = &self.g.adts[adt].kind else {
                    unreachable!()
                };
                let ftys = variants[vi].fields.clone();
                let names = variants[vi].names.clone();
                if ftys.len() != subs.len() {
                    return self.err(
                        span,
                        format!(
                            "'{name}' has {} field(s), but the pattern has {}",
                            ftys.len(),
                            subs.len()
                        ),
                    );
                }
                // A name bound as the field's own name names it, as in a
                // struct pattern: `Circle(center: _, r)`. (`r~new` is `r` of
                // the page to come, in the code written for a part.)
                let labels: Vec<Option<&str>> = subs
                    .iter()
                    .enumerate()
                    .map(|(i, p)| match (&p.kind, names.get(i)) {
                        (PatternKind::Labelled(l, _), _) => Some(l.as_str()),
                        (PatternKind::Bind(v), Some(Some(n))) if v.split('~').next() == Some(n) => {
                            Some(n.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                self.labels_as_declared(name, &names, &labels, span)?;
                let mut fields = Vec::new();
                let targs = self.read_args(&targs);
                for (i, (sub, fty)) in subs.iter().zip(ftys).enumerate() {
                    let sub = match &sub.kind {
                        PatternKind::Labelled(label, inner) => {
                            self.field_label(name, &names, i, label, sub.span)?;
                            inner
                        }
                        _ => sub,
                    };
                    let fty = self.types.subst(fty, &targs);
                    fields.push((self.pattern(sub, fty)?, fty));
                }
                if adt == RESULT && vi == 1 {
                    self.companion_field(&mut fields, span);
                }
                TPat::Ctor {
                    tag: Some(vi as i32),
                    fields,
                }
            }
            PatternKind::Struct(name, pats) => self.struct_pattern(name, pats, ty, span)?,
            PatternKind::Labelled(label, _) => {
                return self.err(
                    span,
                    format!("`{label}:` names a field of a variant, inside its pattern: `Work({label}: x)`"),
                );
            }
            PatternKind::Seq(_) => {
                return self.err(
                    span,
                    "an array pattern is an arm of a `match` on an array or a slice; inside another pattern, in `let` and in `for` it is not read (later)".to_string(),
                );
            }
        })
    }

    /// `Name { a, b: p }`: every field of the struct is named once, so that
    /// a field the struct gains (a derived struct's, from its source) is an
    /// error here and not ignored.
    fn struct_pattern(
        &mut self,
        name: &str,
        pats: &[(String, Pattern, Span)],
        ty: Ty,
        span: Span,
    ) -> Result<TPat, CompileError> {
        let adt = match find(&self.g.type_names, &self.decl.package, name) {
            Some(&i) if matches!(self.g.adts[i].kind, AdtKind::Struct { .. }) => i,
            _ if find(&self.g.ctors, &self.decl.package, name).is_some() => {
                return self.err(
                    span,
                    format!("'{name}' is not a struct; a constructor's fields are matched in parentheses, as in `{name}(x)`"),
                );
            }
            Some(_) => {
                return self.err(span, format!("'{name}' is not a struct"));
            }
            None => {
                let why = hidden(name, |n| self.g.type_names.contains_key(n));
                return self.err(span, format!("unknown struct '{name}'{why}"));
            }
        };
        if let Some(ins) = self.foreign_insides(adt) {
            let why = if ins.opaque {
                "it is opaque, so its fields are hidden".to_string()
            } else {
                format!("its field '{}' is private", ins.private[0])
            };
            return self.err(
                span,
                format!("'{name}' cannot be taken apart outside its package {:?}: {why}; use its methods", ins.package),
            );
        }
        let (targs, cty) = self.instantiate_adt(adt);
        if !self.unify(ty, cty) {
            let t = self.name(ty);
            return self.err(
                span,
                format!("a pattern for the struct '{name}', but the value has type {t}"),
            );
        }
        let targs = self.read_args(&targs);
        let AdtKind::Struct { fields } = &self.g.adts[adt].kind else {
            unreachable!()
        };
        let fields: Vec<(String, Ty)> = fields
            .clone()
            .into_iter()
            .map(|(n, t)| (n, self.types.subst(t, &targs)))
            .collect();
        let mut named = vec![false; fields.len()];
        for (fname, _, fspan) in pats {
            let Some(i) = fields.iter().position(|(n, _)| n == fname) else {
                let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
                return self.err(
                    *fspan,
                    format!(
                        "struct '{name}' has no field '{fname}'; its fields are {}",
                        names.join(", ")
                    ),
                );
            };
            if named[i] {
                return self.err(
                    *fspan,
                    format!("field '{fname}' is named twice in this pattern"),
                );
            }
            named[i] = true;
            self.sites.fields.push(FieldUse {
                at: *fspan,
                adt,
                field: i,
            });
        }
        let missing: Vec<&str> = fields
            .iter()
            .zip(&named)
            .filter(|(_, named)| !**named)
            .map(|((n, _), _)| n.as_str())
            .collect();
        if !missing.is_empty() {
            let what = match missing.as_slice() {
                [one] => format!("field '{one}'"),
                many => format!("fields '{}'", many.join("', '")),
            };
            let fill: Vec<String> = missing.iter().map(|n| format!("{n}: _")).collect();
            return self.err(
                span,
                format!(
                    "this pattern for '{name}' does not name its {what}: a struct pattern names every field; write `{}` for one left out on purpose",
                    fill.join(", ")
                ),
            );
        }
        // In the order they are written, so variables are bound in that order.
        let mut subs: Vec<Option<(TPat, Ty)>> = (0..fields.len()).map(|_| None).collect();
        for (fname, pat, _) in pats {
            let i = fields
                .iter()
                .position(|(n, _)| n == fname)
                .expect("a field");
            let fty = fields[i].1;
            subs[i] = Some((self.pattern(pat, fty)?, fty));
        }
        Ok(TPat::Ctor {
            tag: None,
            fields: subs.into_iter().map(|f| f.expect("every field")).collect(),
        })
    }

    /// Conservative exhaustiveness check. An arm counts towards coverage only if it
    /// has no guard; a variant is covered by an arm whose field patterns are all
    /// irrefutable. Nested refutable patterns need a fallback arm.
    fn check_exhaustive(
        &mut self,
        ty: Ty,
        arms: &[TArm],
        span: Span,
        param: bool,
    ) -> Result<(), CompileError> {
        let rows: Vec<Vec<&TPat>> = arms
            .iter()
            .filter(|a| a.guard.is_none())
            .map(|a| vec![&a.pat])
            .collect();
        let missing = self.uncovered(&rows, &[ty]);
        if missing.is_empty() {
            return Ok(());
        }
        let shown: Vec<String> = missing.iter().map(|w| self.show_witness(&w[0])).collect();
        if param {
            return self.err(
                span,
                format!("a parameter's pattern must match every value, and this one does not match {}; take the value and `match` it in the body", shown.join(", ")),
            );
        }
        self.err(
            span,
            format!("non-exhaustive match: not covered: {}", shown.join(", ")),
        )
    }

    /// Values of the types `tys` that no row of patterns matches, as
    /// witnesses (a few at most): Maranget's usefulness check. A row matches
    /// a value when each of its patterns matches the value's element.
    fn uncovered(&self, rows: &[Vec<&TPat>], tys: &[Ty]) -> Vec<Vec<Witness>> {
        const LIMIT: usize = 4;
        static WILD: TPat = TPat::Wild;
        let Some((&first, rest)) = tys.split_first() else {
            return if rows.is_empty() {
                vec![Vec::new()]
            } else {
                Vec::new()
            };
        };
        let ty = self.shallow(first);
        // The constructors of the type, when there are finitely many.
        let signature: Option<Vec<Witness>> = if ty == Types::BOOL {
            Some(vec![Witness::Bool(true), Witness::Bool(false)])
        } else if let TyKind::Adt(a, _) = self.types.kind(ty)
            && let AdtKind::Enum { variants } = &self.g.adts[*a].kind
        {
            Some(
                (0..variants.len())
                    .map(|v| Witness::Ctor(*a, v, None))
                    .collect(),
            )
        } else if let TyKind::Adt(a, _) = self.types.kind(ty)
            && let AdtKind::Struct { .. } = &self.g.adts[*a].kind
            && rows
                .iter()
                .any(|r| matches!(r[0], TPat::Ctor { tag: None, .. }))
        {
            // A struct has one constructor, which a struct pattern names.
            Some(vec![Witness::Ctor(*a, 0, None)])
        } else {
            None
        };
        let head = |p: &TPat, w: &Witness| match (p, w) {
            (TPat::Bool(b), Witness::Bool(x)) => b == x,
            (TPat::Ctor { tag, .. }, Witness::Ctor(_, v, _)) => tag.unwrap_or(0) == *v as i32,
            _ => false,
        };
        let complete = signature
            .as_ref()
            .is_some_and(|sig| sig.iter().all(|w| rows.iter().any(|r| head(r[0], w))));
        let mut out = Vec::new();
        if complete {
            for w in signature.expect("complete") {
                // The field types, from a row that takes this constructor apart.
                let fields: Vec<Ty> = rows
                    .iter()
                    .find_map(|r| match r[0] {
                        TPat::Ctor { fields, .. } if head(r[0], &w) => {
                            Some(fields.iter().map(|(_, t)| *t).collect())
                        }
                        _ => None,
                    })
                    .unwrap_or_default();
                let n = fields.len();
                let spec: Vec<Vec<&TPat>> = rows
                    .iter()
                    .filter_map(|r| {
                        let mut row: Vec<&TPat> = match r[0] {
                            TPat::Wild | TPat::Bind(_) => vec![&WILD; n],
                            TPat::Ctor { fields, .. } if head(r[0], &w) => {
                                fields.iter().map(|(p, _)| p).collect()
                            }
                            TPat::Bool(_) if head(r[0], &w) => Vec::new(),
                            _ => return None,
                        };
                        row.extend(&r[1..]);
                        Some(row)
                    })
                    .collect();
                let tys: Vec<Ty> = fields.iter().chain(rest).copied().collect();
                for mut sub in self.uncovered(&spec, &tys) {
                    let tail = sub.split_off(n);
                    let w = match &w {
                        Witness::Ctor(a, v, _) => Witness::Ctor(*a, *v, Some(sub)),
                        other => other.clone(),
                    };
                    out.push(std::iter::once(w).chain(tail).collect());
                    if out.len() >= LIMIT {
                        return out;
                    }
                }
            }
            return out;
        }
        // Some constructor (or value) is missing: the rows with a wildcard
        // first must cover the rest.
        let default: Vec<Vec<&TPat>> = rows
            .iter()
            .filter(|r| r[0].is_irrefutable())
            .map(|r| r[1..].to_vec())
            .collect();
        let Some(tail) = self.uncovered(&default, rest).into_iter().next() else {
            return out;
        };
        let heads: Vec<Witness> = match signature {
            Some(sig) => sig
                .into_iter()
                .filter(|w| !rows.iter().any(|r| head(r[0], w)))
                .collect(),
            None => vec![Witness::Any],
        };
        for w in heads.into_iter().take(LIMIT) {
            out.push(std::iter::once(w).chain(tail.iter().cloned()).collect());
        }
        out
    }

    /// A witness as a pattern: `Some(false)`, `B(..)`, `(true, _)`.
    fn show_witness(&self, w: &Witness) -> String {
        match w {
            Witness::Any => "_".to_string(),
            Witness::Bool(b) => b.to_string(),
            Witness::Ctor(a, v, fields) => {
                if let AdtKind::Struct { fields: names } = &self.g.adts[*a].kind {
                    // `Patch { plan: None, email: _ }`
                    let parts: Vec<String> = names
                        .iter()
                        .enumerate()
                        .map(|(i, (n, _))| {
                            let w = fields
                                .as_ref()
                                .and_then(|fs| fs.get(i))
                                .map_or_else(|| "_".to_string(), |w| self.show_witness(w));
                            format!("{n}: {w}")
                        })
                        .collect();
                    let name = prelude_name(&self.g.adts[*a].name);
                    return if parts.is_empty() {
                        format!("{name} {{}}")
                    } else {
                        format!("{name} {{ {} }}", parts.join(", "))
                    };
                }
                let AdtKind::Enum { variants } = &self.g.adts[*a].kind else {
                    unreachable!("a witness constructor is an enum variant")
                };
                let variant = &variants[*v];
                if is_tuple(&self.g.adts[*a].name) {
                    let parts: Vec<String> = match fields {
                        Some(fs) => fs.iter().map(|f| self.show_witness(f)).collect(),
                        None => vec!["_".to_string(); variant.fields.len()],
                    };
                    return format!("({})", parts.join(", "));
                }
                // Not the hidden field of an `Err` (its provenance).
                let fields = fields
                    .as_ref()
                    .map(|fs| &fs[..variant.fields.len().min(fs.len())]);
                match fields {
                    _ if variant.fields.is_empty() => variant.name.clone(),
                    Some(fs) if fs.iter().any(|f| !matches!(f, Witness::Any)) => {
                        let parts: Vec<String> = fs.iter().map(|f| self.show_witness(f)).collect();
                        format!("{}({})", variant.name, parts.join(", "))
                    }
                    _ => format!("{}(..)", variant.name),
                }
            }
        }
    }
}

#[cfg(test)]
mod builtin_tests {
    use super::{Builtin, Types};

    /// A builtin imported as `take(buffer, length)` is called through the
    /// path that makes the buffer first: `takes` for a string, `takes_bytes`
    /// for `Bytes`. `term_take` was missing from it, and a module calling it
    /// did not validate.
    #[test]
    fn every_take_import_goes_through_the_take_path() {
        for b in Builtin::ALL {
            let (params, ret) = b.import_sig();
            if params == [Types::BOOL, Types::BOOL] && ret == Types::UNIT {
                assert!(b.takes() || b.takes_bytes(), "{}", b.source_name());
                let made = if b.takes() {
                    Types::STRING
                } else {
                    Types::BYTES
                };
                assert_eq!(b.ret(), made, "{}", b.source_name());
            }
        }
    }
}
