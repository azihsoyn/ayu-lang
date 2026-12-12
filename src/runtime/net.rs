//! The `Net` imports: TCP sockets, in a table shared by every run of the
//! process. A blocking call (`accept`, `read`, `write`) waits in slices, so
//! that its task's cancellation (see [`super::cancel`]), a connection's
//! deadline or the listener's closing ends it.

use super::Data;
use super::cancel::Interrupt;
use super::memory::{read_object, read_string, write_bytes};
use super::record::{blocking_call, host_call, outcome, replaying};
use super::shutdown::shutting_down;
use crate::peers::Peers;
use crate::replay::{Arg, Asked, Outcome};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, LazyLock, Mutex};
use wasmtime::{Caller, Linker};

/// Sockets of every run in this process, by handle (`Listener` and `Conn`
/// values). Handles are never reused, so a closed one stays invalid.
#[derive(Default)]
struct Sockets {
    next: i32,
    listeners: HashMap<i32, TcpListener>,
    conns: HashMap<i32, Arc<Conn>>,
    /// Bytes read from a connection but not handed out yet: the start of a
    /// character that `read` will finish.
    pending: HashMap<i32, Vec<u8>>,
    /// When reads and writes on a connection stop waiting (`set_deadline`).
    deadlines: HashMap<i32, std::time::Instant>,
    /// The TLS state of each connection accepted inside TLS
    /// (`tls_accept`). Its reads and writes take the lock one slice at a
    /// time ([`TLS_SLICE`]), so a write waits at most a slice for a read in
    /// another task.
    tls: HashMap<i32, Arc<Mutex<rustls::ServerConnection>>>,
}

/// A connection of the table. A call that waits shares it (an `Arc`) rather
/// than a handle of its own (`try_clone`): that was a `dup` and a `close` for
/// each read and write. `close` shuts it down, which ends a call waiting on
/// it, and the socket is closed when the last call lets it go.
#[derive(Debug)]
struct Conn {
    stream: TcpStream,
    /// The time-out its reads and writes have now, `None` until one is set:
    /// a call sets it only when it changes, not with two `setsockopt` each
    /// time.
    slice: Mutex<Option<Option<std::time::Duration>>>,
    /// Whether it does not block, its reads and writes waiting for it to be
    /// ready instead ([`ready_io`]): set by the first of them on greent.
    ready: std::sync::atomic::AtomicBool,
}

impl Conn {
    fn new(stream: TcpStream) -> Conn {
        Conn {
            stream,
            slice: Mutex::new(None),
            ready: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Makes it not block, for [`ready_io`].
    fn not_blocking(&self) {
        use std::sync::atomic::Ordering;
        if !self.ready.load(Ordering::Relaxed) {
            let _ = self.stream.set_nonblocking(true);
            self.ready.store(true, Ordering::Relaxed);
        }
    }

    /// Reads and writes wait at most `slice` (`None`: as long as it takes).
    fn wait_at_most(&self, slice: Option<std::time::Duration>) {
        let mut now = self.slice.lock().unwrap();
        if *now != Some(slice) {
            let _ = self.stream.set_read_timeout(slice);
            let _ = self.stream.set_write_timeout(slice);
            *now = Some(slice);
        }
    }
}

impl Drop for Conn {
    /// Drops what greent waits for on it before the socket closes, since
    /// the next socket may be given the same descriptor.
    fn drop(&mut self) {
        #[cfg(unix)]
        if *self.ready.get_mut() {
            use std::os::fd::AsRawFd;
            greent_wasmtime::embed::forget(self.stream.as_raw_fd());
        }
    }
}

/// The longest a read or a write on a TLS connection holds its state.
const TLS_SLICE: std::time::Duration = std::time::Duration::from_millis(50);

/// The socket table. Every `Net` call takes the lock briefly; a blocking
/// one works on a handle of its own ([`Sockets::conn`], [`Sockets::listener`])
/// and never waits holding it. [`listen_at`] holds it across the bind, so a
/// shutdown sees a listener as soon as its port accepts; the shutdown's
/// [`close_listeners`] and the admin server's [`listener_open`] and
/// [`host_responsive`] (which only tries it) take it too.
static SOCKETS: LazyLock<Mutex<Sockets>> = LazyLock::new(Mutex::default);

/// Whether the program has a listener open.
pub fn listener_open() -> bool {
    !SOCKETS.lock().unwrap().listeners.is_empty()
}

/// Whether the host's socket table, which every network call goes through,
/// can be taken within `wait`: the host is not wedged (liveness, SPEC §12.9).
pub fn host_responsive(wait: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + wait;
    loop {
        match SOCKETS.try_lock() {
            Ok(_) => return true,
            Err(std::sync::TryLockError::Poisoned(_)) => return false,
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Closes every listener, so a server's `accept` loop ends and the requests
/// in flight finish (the program waits for its tasks).
pub(super) fn close_listeners() {
    let listeners: Vec<TcpListener> = SOCKETS
        .lock()
        .unwrap()
        .listeners
        .drain()
        .map(|(_, l)| l)
        .collect();
    for l in &listeners {
        // An `accept` waiting on the listener holds a handle of its own:
        // a connection wakes it, and it finds the listener closed.
        if let Ok(mut addr) = l.local_addr() {
            if addr.ip().is_unspecified() {
                addr.set_ip(match addr.ip() {
                    std::net::IpAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
                    std::net::IpAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
                });
            }
            let _ = TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(500));
        }
    }
}

/// Why `accept` found listener `h` closed.
fn closed_listener() -> String {
    match shutting_down() {
        Some(signal) => format!("accept: the listener was closed: the program got {signal}"),
        None => "accept: the listener was closed".to_string(),
    }
}

impl Sockets {
    fn add_conn(&mut self, c: TcpStream) -> i32 {
        self.next += 1;
        self.conns.insert(self.next, Arc::new(Conn::new(c)));
        self.next
    }

    /// Connection `h`, so that blocking calls run without holding the
    /// table's lock.
    fn conn(h: i32) -> wasmtime::Result<Arc<Conn>> {
        let table = SOCKETS.lock().unwrap();
        let c = table
            .conns
            .get(&h)
            .ok_or_else(|| err!("use of a closed connection"))?;
        Ok(c.clone())
    }

    /// Runs `op`, a read or a write (`what`) on `conn` (connection `h`),
    /// until it gives something other than a time-out: up to the
    /// connection's deadline (an error once that has passed), in slices in
    /// a task that can be cancelled, whose cancellation ends it (SPEC §8.2).
    fn wait<T>(
        h: i32,
        what: &str,
        conn: &Conn,
        interrupt: &Interrupt,
        op: impl FnMut() -> std::io::Result<T>,
    ) -> Result<T, String> {
        Sockets::wait_at_most(h, what, conn, interrupt, None, op)
    }

    /// [`Sockets::wait`], each attempt waiting at most `most`.
    fn wait_at_most<T>(
        h: i32,
        what: &str,
        conn: &Conn,
        interrupt: &Interrupt,
        most: Option<std::time::Duration>,
        mut op: impl FnMut() -> std::io::Result<T>,
    ) -> Result<T, String> {
        use std::io::ErrorKind;
        loop {
            let left = Sockets::left(h, what)?;
            let slice = [left, interrupt.slice(), most].into_iter().flatten().min();
            conn.wait_at_most(slice);
            match op() {
                Ok(v) => return Ok(v),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if let Some(why) = interrupt.why() {
                        return Err(why);
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("{what}: {e}")),
            }
        }
    }

    /// How long connection `h` has until its deadline (`None`: no
    /// deadline); an error for a read or a write (`what`) once it has passed.
    fn left(h: i32, what: &str) -> Result<Option<std::time::Duration>, String> {
        let deadline = SOCKETS.lock().unwrap().deadlines.get(&h).copied();
        match deadline {
            None => Ok(None),
            Some(d) => match d.checked_duration_since(std::time::Instant::now()) {
                Some(left) if !left.is_zero() => Ok(Some(left)),
                _ => Err(deadline_passed(what)),
            },
        }
    }

    /// The TLS state of connection `h`, if it was accepted inside TLS.
    fn tls(h: i32) -> Option<Arc<Mutex<rustls::ServerConnection>>> {
        SOCKETS.lock().unwrap().tls.get(&h).cloned()
    }

    /// Reads plaintext from a TLS connection: the handshake first, on its
    /// first read. What TLS has to send (the handshake's replies, a
    /// session ticket) is sent before it waits for more. A peer that closes
    /// without TLS's `close_notify` ends the input as one that sends it
    /// does.
    fn tls_read(
        h: i32,
        conn: &Conn,
        tls: &Mutex<rustls::ServerConnection>,
        buf: &mut [u8],
        interrupt: &Interrupt,
    ) -> Result<usize, String> {
        use std::io::ErrorKind;
        Sockets::wait_at_most(h, "read", conn, interrupt, Some(TLS_SLICE), || {
            let mut state = tls.lock().unwrap();
            let mut sock = &conn.stream;
            loop {
                match state.reader().read(buf) {
                    Ok(n) => return Ok(n),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok(0),
                    Err(e) => return Err(e),
                }
                while state.wants_write() {
                    state.write_tls(&mut sock)?;
                }
                if state.read_tls(&mut sock)? == 0 {
                    return Ok(0);
                }
                state.process_new_packets().map_err(|e| {
                    // What TLS has to tell the peer about it (an alert).
                    while state.wants_write() && state.write_tls(&mut sock).is_ok() {}
                    std::io::Error::other(format!("TLS: {e}"))
                })?;
            }
        })
    }

    /// Writes all of `bytes` to a TLS connection, as much at a time as TLS
    /// holds (it buffers a bounded amount), sending what it holds before it
    /// takes more. Until the handshake is done, the handshake goes on here.
    fn tls_write(
        h: i32,
        conn: &Conn,
        tls: &Mutex<rustls::ServerConnection>,
        bytes: &[u8],
        interrupt: &Interrupt,
    ) -> Result<(), String> {
        let mut done = 0;
        loop {
            // Takes what fits, then sends: `done` moves only once TLS holds
            // the bytes, so a slice that times out sends them again never.
            let n = tls
                .lock()
                .unwrap()
                .writer()
                .write(&bytes[done..])
                .map_err(|e| format!("write: {e}"))?;
            done += n;
            Sockets::wait_at_most(h, "write", conn, interrupt, Some(TLS_SLICE), || {
                let mut state = tls.lock().unwrap();
                let mut sock = &conn.stream;
                loop {
                    while state.wants_write() {
                        state.write_tls(&mut sock)?;
                    }
                    if !state.is_handshaking() {
                        return Ok(());
                    }
                    if state.read_tls(&mut sock)? == 0 {
                        return Err(std::io::Error::other(
                            "the connection closed during the TLS handshake",
                        ));
                    }
                    state
                        .process_new_packets()
                        .map_err(|e| std::io::Error::other(format!("TLS: {e}")))?;
                }
            })?;
            if done == bytes.len() {
                return Ok(());
            }
        }
    }

    /// `conn.write(text)` and `conn.write_bytes(bytes)`: all of `bytes`.
    fn write(h: i32, bytes: &[u8], interrupt: &Interrupt) -> Result<(), String> {
        let conn = Sockets::conn(h).map_err(|e| e.to_string())?;
        if let Some(tls) = Sockets::tls(h) {
            return Sockets::tls_write(h, &conn, &tls, bytes, interrupt);
        }
        Sockets::write_all(bytes, &mut |rest| {
            Sockets::wait(h, "write", &conn, interrupt, || (&conn.stream).write(rest))
        })
    }

    /// Writes all of `bytes` with `send`, which writes some of what it is
    /// given.
    fn write_all(
        bytes: &[u8],
        send: &mut dyn FnMut(&[u8]) -> Result<usize, String>,
    ) -> Result<(), String> {
        let mut done = 0;
        while done < bytes.len() {
            let n = send(&bytes[done..])?;
            if n == 0 {
                return Err("write: the connection takes no more bytes".to_string());
            }
            done += n;
        }
        Ok(())
    }

    /// `listener.accept()`. It waits in slices, so that the listener's
    /// closing and the task's cancellation end it: the listener does not
    /// block (see [`listen_at`]).
    fn accept(l: i32, interrupt: &Interrupt) -> Result<i64, String> {
        use std::io::ErrorKind;
        let listener = Sockets::listener(l).map_err(|e| e.to_string())?;
        loop {
            match listener.accept() {
                Ok((c, _)) => {
                    // Some systems give it the listener's mode.
                    let _ = c.set_nonblocking(false);
                    let mut table = SOCKETS.lock().unwrap();
                    // Closed while waiting: by `close`, or a shutdown.
                    if !table.listeners.contains_key(&l) {
                        return Err(closed_listener());
                    }
                    return Ok(table.add_conn(c) as i64);
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return Err(format!("accept: {e}")),
            }
            if let Some(why) = interrupt.why() {
                return Err(why);
            }
            if !SOCKETS.lock().unwrap().listeners.contains_key(&l) {
                return Err(closed_listener());
            }
            wait_readable(&listener, std::time::Duration::from_millis(10));
        }
    }

    /// `tls_accept(listener, chain, key)`: [`Sockets::accept`], the
    /// connection inside TLS. The configuration is made (or found) first,
    /// so a chain or key that does not read is an error before any wait.
    /// The handshake is left to the connection's first read or write, in
    /// the task that serves it: a slow client holds up only that task.
    fn accept_tls(l: i32, chain: &str, key: &str, interrupt: &Interrupt) -> Result<i64, String> {
        let config = crate::tls::server_config(chain, key)?;
        let h = Sockets::accept(l, interrupt)?;
        let state =
            rustls::ServerConnection::new(config).map_err(|e| format!("accept_tls: {e}"))?;
        SOCKETS
            .lock()
            .unwrap()
            .tls
            .insert(h as i32, Arc::new(Mutex::new(state)));
        Ok(h)
    }

    /// `conn.set_deadline(d)`: reads and writes stop waiting `d`
    /// (nanoseconds) from now; 0 (or less) clears the deadline.
    fn set_deadline(h: i32, ns: i64) -> Result<(), String> {
        let mut table = SOCKETS.lock().unwrap();
        if !table.conns.contains_key(&h) {
            return Err("set_deadline: use of a closed connection".to_string());
        }
        if ns <= 0 {
            table.deadlines.remove(&h);
        } else {
            let now = std::time::Instant::now();
            let at = now
                .checked_add(std::time::Duration::from_nanos(ns as u64))
                .unwrap_or(now + std::time::Duration::from_secs(365 * 24 * 3600));
            table.deadlines.insert(h, at);
        }
        Ok(())
    }

    /// Reads from connection `h`: the bytes left over from the last call
    /// first, then at most what fills `cap`. Also says how many bytes came
    /// from the connection now (0 at the end of input).
    fn read(h: i32, cap: usize, fill: &mut Fill) -> Result<(Vec<u8>, usize), String> {
        let mut bytes = SOCKETS
            .lock()
            .unwrap()
            .pending
            .remove(&h)
            .unwrap_or_default();
        let start = bytes.len();
        if start >= cap {
            return Ok((bytes, 0));
        }
        let conn = Sockets::conn(h).map_err(|e| e.to_string())?;
        bytes.resize(cap, 0);
        let n = fill(&conn, &mut bytes[start..])?;
        bytes.truncate(start + n);
        Ok((bytes, n))
    }

    /// Reads what connection `h` has into `buf`, waiting in a thread of its
    /// own (see [`Sockets::wait`]), and inside TLS if it was accepted so.
    fn fill(h: i32, conn: &Conn, buf: &mut [u8], interrupt: &Interrupt) -> Result<usize, String> {
        match Sockets::tls(h) {
            Some(tls) => Sockets::tls_read(h, conn, &tls, buf, interrupt),
            None => Sockets::wait(h, "read", conn, interrupt, || (&conn.stream).read(buf)),
        }
    }

    /// `conn.read()`: UTF-8 text, never part of a character. A character cut
    /// off at the end waits for the next call. `""` at the end of input.
    /// `conn.read_bytes()`: whatever came, after what `read` left.
    fn read_bytes(h: i32, cap: usize, fill: &mut Fill) -> Result<Vec<u8>, String> {
        Sockets::read(h, cap, fill).map(|(bytes, _)| bytes)
    }

    fn read_text(h: i32, cap: usize, fill: &mut Fill) -> Result<Vec<u8>, String> {
        loop {
            let (mut bytes, n) = Sockets::read(h, cap, fill)?;
            match std::str::from_utf8(&bytes) {
                Ok(_) => return Ok(bytes),
                // A character cut off at the end: keep it for the next call.
                Err(e) if e.error_len().is_none() && (n > 0 || e.valid_up_to() > 0) => {
                    let rest = bytes.split_off(e.valid_up_to());
                    SOCKETS.lock().unwrap().pending.insert(h, rest);
                    if !bytes.is_empty() {
                        return Ok(bytes);
                    }
                    // Nothing whole yet: read on.
                }
                Err(_) => {
                    // Left for `read_bytes`.
                    SOCKETS.lock().unwrap().pending.insert(h, bytes);
                    return Err(
                        "read: the connection sent bytes that are not UTF-8 text; use read_bytes()"
                            .to_string(),
                    );
                }
            }
        }
    }

    fn listener(h: i32) -> wasmtime::Result<TcpListener> {
        let table = SOCKETS.lock().unwrap();
        let l = table
            .listeners
            .get(&h)
            .ok_or_else(|| err!("use of a closed listener"))?;
        l.try_clone().map_err(|e| err!("{e}"))
    }
}

/// The marks on connections (`conn_mark`): of each, how many it has had,
/// and the bytes read on it since the last one, while it counts. They are
/// kept by the run's recording too, since a replay's connections are the
/// recorded handles; a run that neither records nor replays has `0`.
///
/// A count is made of what the reads gave the program, recorded or
/// replayed, so a replay counts what the run counted.
static MARKS: LazyLock<Mutex<HashMap<(usize, i32), Mark>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Mark {
    /// The marks the connection has had: the body a read belongs to.
    marks: u64,
    /// The bytes read since the last mark; `None` once the count ended.
    since: Option<i64>,
}

/// Which run's marks: the recording's address, or 0.
fn run_of<T: Data>(caller: &mut Caller<'_, T>) -> usize {
    caller
        .data_mut()
        .host()
        .replay
        .as_ref()
        .map_or(0, |r| std::sync::Arc::as_ptr(r) as usize)
}

/// What a read of connection `c` is a piece of, if the connection counts:
/// a body, numbered by the connection's marks (SPEC §12.8).
fn counted_body(run: usize, c: i32) -> Option<String> {
    let marks = MARKS.lock().unwrap();
    let m = marks.get(&(run, c))?;
    m.since.map(|_| format!("conn {c} body {}", m.marks))
}

/// Adds `n` bytes read to connection `c`'s count, if it counts.
fn count(run: usize, c: i32, n: usize) {
    if let Some(since) = MARKS
        .lock()
        .unwrap()
        .get_mut(&(run, c))
        .and_then(|m| m.since.as_mut())
    {
        *since += n as i64;
    }
}

/// A read of `c` (`read` or `read_bytes`): recorded as a piece of a body
/// while the connection counts, and counted.
fn counted_read<T: Data>(
    caller: &mut Caller<'_, T>,
    call: &str,
    c: i32,
    cap: i32,
    read: fn(i32, usize, &mut Fill) -> Result<Vec<u8>, String>,
) -> wasmtime::Result<Outcome> {
    let interrupt = Interrupt::of(caller);
    let run = run_of(caller);
    #[cfg(unix)]
    if ready_here(caller, c) {
        let mut trap = None;
        let r = read(c, cap.max(0) as usize, &mut |conn, buf| {
            ready_io(
                caller,
                c,
                "read",
                conn,
                &interrupt,
                false,
                &mut trap,
                || (&conn.stream).read(buf),
            )
        });
        if let Some(trap) = trap {
            return Err(trap);
        }
        let o = Outcome {
            ret: r.as_ref().map_or(0, |b| b.len() as i64),
            bytes: r.as_ref().cloned().unwrap_or_default(),
            error: r.err(),
        };
        caller.data_mut().host().net_error = o.error.clone();
        count(run, c, o.bytes.len().min(cap.max(0) as usize));
        return Ok(o);
    }
    let body = counted_body(run, c);
    let o = blocking_net_call(
        caller,
        call,
        interrupt,
        |_| Asked {
            body,
            ..Asked::new(&[Arg::Int(c.into()), Arg::Int(cap.into())])
        },
        move |interrupt| {
            let r = read(c, cap.max(0) as usize, &mut |conn, buf| {
                Sockets::fill(c, conn, buf, interrupt)
            });
            Outcome {
                ret: r.as_ref().map_or(0, |b| b.len() as i64),
                bytes: r.as_ref().cloned().unwrap_or_default(),
                error: r.err(),
            }
        },
    )?;
    count(run, c, o.bytes.len().min(cap.max(0) as usize));
    Ok(o)
}

/// How a read fills a buffer from a connection: some bytes, 0 at the end of
/// input.
type Fill<'a> = dyn FnMut(&Conn, &mut [u8]) -> Result<usize, String> + 'a;

/// Whether a read or a write on connection `c` waits for the socket to be
/// ready ([`ready_io`]) instead of in a thread of its own: on greent, not
/// in a recorded or replayed run, and not inside TLS.
#[cfg(unix)]
fn ready_here<T: Data>(caller: &mut Caller<'_, T>, c: i32) -> bool {
    T::waits_ready() && caller.data_mut().host().replay.is_none() && Sockets::tls(c).is_none()
}

/// Runs `op`, a read or a write (`what`, which `write` says) on `conn`
/// (connection `h`), which it makes not block, until it gives something
/// other than `WouldBlock`, waiting in between for the socket to be ready
/// with only the green thread stopped. It ends as [`Sockets::wait`] does:
/// at the deadline, or once the task is cancelled. If the run stops
/// meanwhile, `trap` gets greent's error, for the call to trap with.
#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn ready_io<T: Data, R>(
    caller: &mut Caller<'_, T>,
    h: i32,
    what: &str,
    conn: &Conn,
    interrupt: &Interrupt,
    write: bool,
    trap: &mut Option<wasmtime::Error>,
    mut op: impl FnMut() -> std::io::Result<R>,
) -> Result<R, String> {
    use std::io::ErrorKind;
    use std::os::fd::AsRawFd;
    conn.not_blocking();
    loop {
        // The deadline first, as in [`Sockets::wait`]: a call after it
        // fails even if the socket is ready.
        let left = Sockets::left(h, what)?;
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("{what}: {e}")),
        }
        if let Some(why) = interrupt.why() {
            return Err(why);
        }
        let slice = [left, interrupt.slice()].into_iter().flatten().min();
        if let Err(e) = T::wait_ready(caller, conn.stream.as_raw_fd(), write, slice) {
            let message = e.to_string();
            *trap = Some(e);
            return Err(message);
        }
    }
}

/// `conn.write(text)` and `conn.write_bytes(bytes)` (`call`).
fn write_call<T: Data, B: AsRef<[u8]> + Send + 'static>(
    caller: &mut Caller<'_, T>,
    call: &str,
    c: i32,
    bytes: B,
) -> wasmtime::Result<()> {
    let interrupt = Interrupt::of(caller);
    #[cfg(unix)]
    if ready_here(caller, c) {
        let mut trap = None;
        let r = Sockets::conn(c)
            .map_err(|e| e.to_string())
            .and_then(|conn| {
                Sockets::write_all(bytes.as_ref(), &mut |rest| {
                    ready_io(
                        caller,
                        c,
                        "write",
                        &conn,
                        &interrupt,
                        true,
                        &mut trap,
                        || (&conn.stream).write(rest),
                    )
                })
            });
        if let Some(trap) = trap {
            return Err(trap);
        }
        caller.data_mut().host().net_error = r.err();
        return Ok(());
    }
    blocking_net_call(
        caller,
        call,
        (bytes, interrupt),
        |(bytes, _)| Asked::new(&[Arg::Int(c.into())]).wrote(bytes.as_ref()),
        move |(bytes, interrupt)| outcome(Sockets::write(c, bytes.as_ref(), interrupt).map(|()| 0)),
    )?;
    Ok(())
}

/// The error of a read or write (`what`) that hit its connection's deadline.
fn deadline_passed(what: &str) -> String {
    format!("{what}: the connection's deadline passed")
}

/// Waits until `l` has a connection to accept, or `slice` has passed.
#[cfg(unix)]
fn wait_readable(l: &TcpListener, slice: std::time::Duration) {
    use std::os::fd::AsRawFd;
    let mut fd = libc::pollfd {
        fd: l.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `fd` is one valid `pollfd`, and `l` keeps its socket open.
    unsafe { libc::poll(&mut fd, 1, slice.as_millis() as libc::c_int) };
}

#[cfg(not(unix))]
fn wait_readable(_l: &TcpListener, slice: std::time::Duration) {
    std::thread::sleep(slice)
}

/// `listen(port)` (on localhost) and `listen_on(host, port)`: a listener's
/// handle. The listener does not block, so that `accept` can stop waiting.
/// With `[net]`, an address it does not list is refused before anything is
/// bound (SPEC §16, "Where the network goes").
/// Tells [`super::RunOptions::listening`], if the run has it, the port of
/// the listener a `listen` call just opened (not in a replay, which opens
/// none).
fn tell_listening<T: Data>(caller: &mut Caller<'_, T>, o: &Outcome) {
    if o.error.is_some() || replaying(caller) {
        return;
    }
    let Some(listening) = caller.data_mut().host().listening() else {
        return;
    };
    let port = SOCKETS
        .lock()
        .unwrap()
        .listeners
        .get(&(o.ret as i32))
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port());
    if let Some(port) = port {
        (listening.0)(port);
    }
}

fn listen_at(host: &str, port: i64, peers: Option<&Peers>) -> Outcome {
    outcome((|| {
        let port = u16::try_from(port).map_err(|_| format!("bad port {port}"))?;
        if let Some(peers) = peers {
            peers.check_listen(host, port)?;
        }
        let addrs: Vec<std::net::SocketAddr> =
            std::net::ToSocketAddrs::to_socket_addrs(&(host, port))
                .map_err(|err| format!("listen on {host}:{port}: {err}"))?
                .collect();
        // The table is held from before the bind: once the port accepts
        // connections, a signal's `listener_open` sees the listener, and
        // the shutdown is graceful.
        let mut table = SOCKETS.lock().unwrap();
        let l = TcpListener::bind(&addrs[..])
            .map_err(|err| format!("listen on {host}:{port}: {err}"))?;
        l.set_nonblocking(true)
            .map_err(|err| format!("listen on {host}:{port}: {err}"))?;
        // Port 0 is any free port: say which, for whoever started the program
        // (a `std/http` server does not give its listener to the program).
        if port == 0
            && let Ok(addr) = l.local_addr()
        {
            eprintln!("listening on {addr} (port 0: the system chose it)");
        }
        table.next += 1;
        let h = table.next;
        table.listeners.insert(h, l);
        Ok(h as i64)
    })())
}

/// A `Net` call (see [`host_call`]). Its error becomes the thread's `Net` error.
fn net_call<T: Data>(
    caller: &mut Caller<'_, T>,
    call: &str,
    asked: impl FnOnce() -> Asked,
    real: impl FnOnce() -> Outcome,
) -> wasmtime::Result<Outcome> {
    let o = host_call(caller, call, asked, real)?;
    caller.data_mut().host().net_error = o.error.clone();
    Ok(o)
}

/// A `Net` call that waits (see [`blocking_call`]): on greent, only its
/// green thread waits.
fn blocking_net_call<T: Data, I: Send + 'static>(
    caller: &mut Caller<'_, T>,
    call: &str,
    input: I,
    asked: impl FnOnce(&I) -> Asked,
    real: impl FnOnce(&I) -> Outcome + Send + 'static,
) -> wasmtime::Result<Outcome> {
    let o = blocking_call(caller, call, input, asked, real)?;
    caller.data_mut().host().net_error = o.error.clone();
    Ok(o)
}

/// Links the `ayu:net` imports: TCP on localhost. Calls block the calling
/// task (on greent, its green thread alone). `listen`, `accept`, `read` and `write` record their
/// error in the thread's host state instead of trapping; the guest asks
/// `failed()` and then `error(buffer, capacity)` to build an `Err`.
/// `ip`, or the IPv4 address it maps (`::ffff:1.2.3.4` is `1.2.3.4`).
fn unmapped(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, std::net::IpAddr::V4),
        v4 => v4,
    }
}

pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    let m = "ayu:net";
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            m,
            "listen",
            |mut caller: Caller<'_, T>, port: i64| -> wasmtime::Result<i32> {
                let peers = super::peers_for(&mut caller);
                let o = net_call(
                    &mut caller,
                    "listen",
                    || Asked::new(&[Arg::Int(port)]),
                    || listen_at("127.0.0.1", port, peers.as_deref()),
                )?;
                tell_listening(&mut caller, &o);
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "listen_on",
            |mut caller: Caller<'_, T>, host: i32, port: i64| -> wasmtime::Result<i32> {
                let memory = caller.get_export("memory");
                let host = read_string(&mut caller, memory, host as u32 as i64).unwrap_or_default();
                let peers = super::peers_for(&mut caller);
                let o = net_call(
                    &mut caller,
                    "listen_on",
                    || Asked::new(&[Arg::Text(&host), Arg::Int(port)]),
                    || listen_at(&host, port, peers.as_deref()),
                )?;
                tell_listening(&mut caller, &o);
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "accept",
            |mut caller: Caller<'_, T>, l: i32| -> wasmtime::Result<i32> {
                let interrupt = Interrupt::of(&mut caller);
                let o = blocking_net_call(
                    &mut caller,
                    "accept",
                    interrupt,
                    |_| Asked::new(&[Arg::Int(l.into())]),
                    move |interrupt| outcome(Sockets::accept(l, interrupt)),
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "tls_accept",
            |mut caller: Caller<'_, T>, l: i32, chain: i32, key: i32| -> wasmtime::Result<i32> {
                let memory = caller.get_export("memory");
                let chain =
                    read_string(&mut caller, memory, chain as u32 as i64).unwrap_or_default();
                let memory = caller.get_export("memory");
                let key = read_string(&mut caller, memory, key as u32 as i64).unwrap_or_default();
                let interrupt = Interrupt::of(&mut caller);
                let o = blocking_net_call(
                    &mut caller,
                    "tls_accept",
                    (chain, key, interrupt),
                    // A recording names the chain by a hash and never
                    // holds the key.
                    |(chain, _, _)| {
                        Asked::new(&[
                            Arg::Int(l.into()),
                            Arg::Text(&crate::tls::short_hash(chain)),
                        ])
                    },
                    move |(chain, key, interrupt)| {
                        outcome(Sockets::accept_tls(l, chain, key, interrupt))
                    },
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "port",
            |mut caller: Caller<'_, T>, l: i32| -> wasmtime::Result<i64> {
                let o = net_call(
                    &mut caller,
                    "port",
                    || Asked::new(&[Arg::Int(l.into())]),
                    || {
                        outcome(
                            Sockets::listener(l)
                                .and_then(|l| l.local_addr().map_err(|e| err!("{e}")))
                                .map(|a| a.port() as i64)
                                .map_err(|e| e.to_string()),
                        )
                    },
                )?;
                match o.error {
                    Some(msg) => Err(err!("{msg}")),
                    None => Ok(o.ret),
                }
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "is_open",
            |mut caller: Caller<'_, T>, l: i32| -> wasmtime::Result<i32> {
                let o = net_call(
                    &mut caller,
                    "is_open",
                    || Asked::new(&[Arg::Int(l.into())]),
                    || outcome(Ok(SOCKETS.lock().unwrap().listeners.contains_key(&l) as i64)),
                )?;
                Ok(o.ret as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "close_listener", |mut caller: Caller<'_, T>, l: i32| {
            if !replaying(&mut caller) {
                SOCKETS.lock().unwrap().listeners.remove(&l);
            }
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "read",
            |mut caller: Caller<'_, T>, c: i32, buf: i32, cap: i32| -> wasmtime::Result<i32> {
                let o = counted_read(&mut caller, "read", c, cap, Sockets::read_text)?;
                let n = o.bytes.len().min(cap.max(0) as usize);
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, &o.bytes[..n])?;
                Ok(n as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "read_bytes",
            |mut caller: Caller<'_, T>, c: i32, buf: i32, cap: i32| -> wasmtime::Result<i32> {
                let o = counted_read(&mut caller, "read_bytes", c, cap, Sockets::read_bytes)?;
                let n = o.bytes.len().min(cap.max(0) as usize);
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, &o.bytes[..n])?;
                Ok(n as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "write",
            |mut caller: Caller<'_, T>, c: i32, ptr: i32| -> wasmtime::Result<()> {
                let memory = caller.get_export("memory");
                let text = read_string(&mut caller, memory, ptr as u32 as i64).unwrap_or_default();
                write_call(&mut caller, "write", c, text)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "write_bytes",
            |mut caller: Caller<'_, T>, c: i32, ptr: i32| -> wasmtime::Result<()> {
                let memory = caller.get_export("memory");
                let bytes =
                    read_object(&mut caller, memory, ptr as u32 as i64, 8).unwrap_or_default();
                write_call(&mut caller, "write_bytes", c, bytes)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "set_deadline",
            |mut caller: Caller<'_, T>, c: i32, ns: i64| -> wasmtime::Result<()> {
                let o = net_call(
                    &mut caller,
                    "set_deadline",
                    || Asked::new(&[Arg::Int(c.into()), Arg::Int(ns)]),
                    || outcome(Sockets::set_deadline(c, ns).map(|()| 0)),
                )?;
                match o.error {
                    Some(msg) => Err(err!("{msg}")),
                    None => Ok(()),
                }
            },
        )
        .map_err(e)?;
    // `conn_mark(conn)` and `conn_unmark(conn)`: the bytes read on a
    // connection from a point on (SPEC §13.6, the server's bodies in
    // pieces). Not calls of their own in a recording: a count is made of
    // the reads, which are.
    linker
        .func_wrap(m, "conn_mark", |mut caller: Caller<'_, T>, c: i32| {
            let run = run_of(&mut caller);
            let mut marks = MARKS.lock().unwrap();
            let m = marks.entry((run, c)).or_default();
            m.marks += 1;
            m.since = Some(0);
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "conn_unmark",
            |mut caller: Caller<'_, T>, c: i32| -> i64 {
                let run = run_of(&mut caller);
                MARKS
                    .lock()
                    .unwrap()
                    .get_mut(&(run, c))
                    .and_then(|m| m.since.take())
                    .unwrap_or(-1)
            },
        )
        .map_err(e)?;
    // The address of the other end, from the accepted socket (getpeername),
    // so the client cannot make it up; an IPv4 address a dual-stack
    // listener gives mapped (`::ffff:1.2.3.4`) comes as IPv4. Left for
    // `take` as `<ip> <port>`, and recorded with the connection.
    linker
        .func_wrap(
            m,
            "conn_peer",
            |mut caller: Caller<'_, T>, c: i32| -> wasmtime::Result<i64> {
                let o = host_call(
                    &mut caller,
                    "conn.peer",
                    || Asked::new(&[Arg::Int(c.into())]),
                    || {
                        let addr = SOCKETS
                            .lock()
                            .unwrap()
                            .conns
                            .get(&c)
                            .and_then(|s| s.stream.peer_addr().ok());
                        match addr {
                            Some(a) => {
                                let text = format!("{} {}", unmapped(a.ip()), a.port());
                                Outcome {
                                    ret: text.len() as i64,
                                    bytes: text.into_bytes(),
                                    error: None,
                                }
                            }
                            None => Outcome {
                                ret: -1,
                                bytes: Vec::new(),
                                error: None,
                            },
                        }
                    },
                )?;
                caller.data_mut().host().pending = o.bytes;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "failed", |mut caller: Caller<'_, T>| -> i32 {
            caller.data_mut().host().net_error.is_some() as i32
        })
        .map_err(e)?;
    linker
        .func_wrap(
            m,
            "error",
            |mut caller: Caller<'_, T>, buf: i32, cap: i32| -> wasmtime::Result<i32> {
                // Its length; written, and forgotten, only if it fits in
                // `cap`, or the program asks again with room for all of it.
                let host = caller.data_mut().host();
                let msg = host.net_error.clone().unwrap_or_default();
                if msg.len() > cap.max(0) as usize {
                    return Ok(msg.len() as i32);
                }
                host.net_error = None;
                let memory = caller.get_export("memory");
                write_bytes(&mut caller, memory, buf as u32 as usize, msg.as_bytes())?;
                Ok(msg.len() as i32)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(m, "close", |mut caller: Caller<'_, T>, c: i32| {
            let run = run_of(&mut caller);
            MARKS.lock().unwrap().remove(&(run, c));
            if replaying(&mut caller) {
                return;
            }
            let mut table = SOCKETS.lock().unwrap();
            table.pending.remove(&c);
            table.deadlines.remove(&c);
            let tls = table.tls.remove(&c);
            if let Some(c) = table.conns.remove(&c) {
                // TLS says it is the end (`close_notify`), as far as the
                // socket takes it without waiting.
                if let Some(tls) = tls {
                    let mut state = tls.lock().unwrap();
                    state.send_close_notify();
                    c.wait_at_most(Some(TLS_SLICE));
                    let mut sock = &c.stream;
                    while state.wants_write() && state.write_tls(&mut sock).is_ok() {}
                }
                let _ = c.stream.shutdown(std::net::Shutdown::Both);
            }
        })
        .map_err(e)?;
    // The HTTP client, under `Net` too.
    super::http::link(linker)
}
