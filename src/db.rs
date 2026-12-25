//! The `Db` capability's driver: Postgres, in the host (SPEC §6.1, `std/db`).
//!
//! The guest calls `ayu:db` imports with strings: a statement, and its
//! parameters as a JSON array of tagged values (`{"text": "x"}`,
//! `{"int": "123"}`, ...). Every parameter is sent in Postgres's text format
//! with no type of its own, so the server reads it as the column needs: a
//! `String` compares with a `uuid` or a `timestamptz` column, an `Int` with
//! `numeric`. Rows come back as JSON, an array of objects keyed by column
//! name, so `std/db` reads them with `FromJson`. Errors come back as JSON too
//! (`kind`, `code`, `message`, `constraint`, `detail`): `message` is
//! Postgres's primary message only, as `detail` may hold the row's values.
//!
//! A connection to a database on another machine is inside TLS, its
//! certificate verified (SPEC §6.1, `sslmode`; [`crate::tls`]).

use crate::json::{self, Value};
use crate::tls::postgres::MakeTls;
use postgres::types::{FromSql, IsNull, ToSql, Type};
use postgres::{Client, NoTls};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Pools and transactions of every run in this process, by handle. Handles
/// are never reused, so a closed one stays invalid.
#[derive(Default)]
struct Dbs {
    next: i64,
    pools: HashMap<i64, Arc<Pool>>,
    /// A transaction holds a connection of its pool until it ends.
    txs: HashMap<i64, Tx>,
}

struct Tx {
    pool: Arc<Pool>,
    /// Taken out while a statement runs, so the table's lock is not held.
    client: Option<Conn>,
    /// The task that began it: when the task ends, a transaction it left
    /// open rolls back ([`end_task`]). The runtime names its tasks: under
    /// greent, a task is not an OS thread of its own.
    owner: u64,
    /// The last error of its statements, without those the server gave only
    /// because the transaction had failed: what failed it, if it has ([`end`]).
    failed: Option<DbError>,
}

/// Whether the calling task is cancelled (SPEC §8.2); `None` in a thread
/// that cannot be.
pub type Cancelled<'a> = Option<&'a (dyn Fn() -> bool + Sync)>;

static DBS: LazyLock<Mutex<Dbs>> = LazyLock::new(Mutex::default);

/// How many transactions are open, so that a task that ends with none
/// (nearly every one) does not take the lock of [`DBS`], the whole
/// process's. A task's own transaction was counted before it ends, by the
/// task itself.
static OPEN_TXS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Connections to one database, at most `size` of them.
struct Pool {
    config: postgres::Config,
    /// TLS, unless `sslmode=disable` or a database on this machine.
    tls: Option<MakeTls>,
    size: usize,
    max_rows: usize,
    /// How many prepared statements each connection keeps; 0 is none.
    statements: usize,
    /// How long a call waits for a connection when all are in use (the
    /// connect timeout); `None` is without limit.
    wait: Option<Duration>,
    state: Mutex<PoolState>,
    freed: Condvar,
}

#[derive(Default)]
struct PoolState {
    idle: Vec<Conn>,
    /// Connections that exist, idle or in use.
    open: usize,
    closed: bool,
}

/// A connection, with the statements prepared on it: one that is run again is
/// not prepared again, which saves a round trip and the server's reading of it.
struct Conn {
    client: Client,
    kept: Kept,
    /// When it last answered; `None` where that says nothing any more, since
    /// another connection of the pool was found closed.
    answered: Option<Instant>,
}

/// How long after its last answer a connection is taken to be open still. One
/// that lay idle for longer is asked first, before a statement is run that was
/// prepared before: were it closed, the statement would be lost, and whether it
/// ran not known. (Preparing a statement, or `BEGIN`, finds it out by itself.)
const STILL_OPEN: Duration = Duration::from_secs(1);

/// How long a prepared statement is kept. The server prepares one again when
/// its tables change, but keeps the types its parameters had: after a column
/// goes from `timestamp` to `timestamptz`, its value would be read as before,
/// and nothing fails. So such a one is not used for longer than this.
const KEPT_FOR: Duration = Duration::from_secs(300);

/// The longest statement that is kept, in bytes: an `insert` of many rows is
/// seldom run again with as many, and the server and the host both hold it.
const KEPT_LEN: usize = 16 * 1024;

/// The statements prepared on one connection, by their text: at most `max`,
/// the one used least recently making room.
struct Kept {
    max: usize,
    uses: u64,
    of: HashMap<String, KeptOne>,
}

struct KeptOne {
    statement: postgres::Statement,
    since: Instant,
    used: u64,
}

impl Kept {
    fn new(max: usize) -> Kept {
        Kept {
            max,
            uses: 0,
            of: HashMap::new(),
        }
    }

    fn get(&mut self, sql: &str) -> Option<postgres::Statement> {
        if self
            .of
            .get(sql)
            .is_some_and(|k| k.since.elapsed() >= KEPT_FOR)
        {
            self.of.remove(sql);
        }
        self.uses += 1;
        let one = self.of.get_mut(sql)?;
        one.used = self.uses;
        Some(one.statement.clone())
    }

    fn put(&mut self, sql: &str, statement: &postgres::Statement) {
        if self.max == 0 || sql.len() > KEPT_LEN {
            return;
        }
        if self.of.len() >= self.max && !self.of.contains_key(sql) {
            let oldest = self.of.iter().min_by_key(|(_, k)| k.used);
            if let Some(oldest) = oldest.map(|(sql, _)| sql.clone()) {
                // The driver closes it on the server once nothing holds it.
                self.of.remove(&oldest);
            }
        }
        self.uses += 1;
        self.of.insert(
            sql.to_string(),
            KeptOne {
                statement: statement.clone(),
                since: Instant::now(),
                used: self.uses,
            },
        );
    }
}

/// Whether two statements of one text have the same parameters and columns.
fn same_types(a: &postgres::Statement, b: &postgres::Statement) -> bool {
    a.params() == b.params()
        && a.columns().len() == b.columns().len()
        && a.columns()
            .iter()
            .zip(b.columns())
            .all(|(a, b)| a.name() == b.name() && a.type_() == b.type_())
}

impl Conn {
    fn new(client: Client, statements: usize) -> Conn {
        Conn {
            client,
            kept: Kept::new(statements),
            answered: Some(Instant::now()),
        }
    }

    /// `sql`, prepared, and whether it was before.
    fn ready(&mut self, sql: &str) -> DbResult<(postgres::Statement, bool)> {
        if let Some(statement) = self.kept.get(sql) {
            if self.answered.is_none_or(|at| at.elapsed() >= STILL_OPEN) {
                self.client
                    .batch_execute("")
                    .map_err(DbError::before_it_ran)?;
                self.answered = Some(Instant::now());
            }
            return Ok((statement, true));
        }
        Ok((self.prepare(sql)?, false))
    }

    fn prepare(&mut self, sql: &str) -> DbResult<postgres::Statement> {
        let statement = self.client.prepare(sql).map_err(DbError::before_it_ran)?;
        self.kept.put(sql, &statement);
        Ok(statement)
    }

    /// Runs `f` with `sql` prepared. Where it was prepared before (`kept`) and
    /// the tables have changed since, it is prepared again, and run again if
    /// nothing of it can have stayed: the server refused it before it ran, or
    /// it failed, outside a transaction (`alone`), and reads differently now.
    fn run<T>(
        &mut self,
        sql: &str,
        (statement, kept): (postgres::Statement, bool),
        alone: bool,
        f: impl Fn(&mut Client, &postgres::Statement) -> DbResult<T>,
    ) -> DbResult<T> {
        let error = match f(&mut self.client, &statement) {
            Err(e) if kept && e.stale != Stale::No => e,
            r => return r,
        };
        if error.stale == Stale::Refused {
            // What made this one stale did so for others too.
            self.kept.of.clear();
        } else {
            self.kept.of.remove(sql);
        }
        // A transaction that a statement failed takes no other. A procedure
        // may have committed a part of what it did.
        if !alone || is_call(sql) {
            return Err(error);
        }
        match self.prepare(sql) {
            Ok(now) if error.stale == Stale::Refused || !same_types(&statement, &now) => {
                f(&mut self.client, &now)
            }
            Err(e) if e.broken => Err(e),
            _ => Err(error),
        }
    }
}

/// Whether `sql` may be a `call`: it is, or it begins with a comment.
fn is_call(sql: &str) -> bool {
    let sql = sql.trim_start();
    sql.starts_with("--")
        || sql.starts_with("/*")
        || sql
            .get(..4)
            .is_some_and(|word| word.eq_ignore_ascii_case("call"))
}

/// What an error says of a statement that was prepared some time before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stale {
    /// Nothing: it would have failed as well if prepared now.
    No,
    /// It may be that a table changed since: a value or a name does not fit.
    Perhaps,
    /// The server refused to run it, as it gives other columns now, or as the
    /// server does not have it (after a `discard all`).
    Refused,
}

/// An error, as the JSON text the guest receives.
#[derive(Clone)]
pub struct DbError {
    text: String,
    /// The connection the statement ran on cannot be used again: the
    /// server closed it, or is shutting down.
    broken: bool,
    /// The statement did not reach the server: the connection was found
    /// closed while the statement was prepared, before it was run. Only
    /// then is it run again, on another connection: one that may have run
    /// is not, as it could change the rows twice.
    unsent: bool,
    /// A statement before it failed the transaction it is in (`25P02`), so
    /// the server refused this one.
    after_failure: bool,
    /// What it says of a statement prepared before.
    stale: Stale,
}

impl DbError {
    fn new(kind: &str, message: &str) -> DbError {
        DbError {
            text: format!(
                "{{\"kind\":{},\"message\":{}}}",
                json::quote(kind),
                json::quote(message)
            ),
            broken: false,
            unsent: false,
            after_failure: false,
            stale: Stale::No,
        }
    }

    fn closed() -> DbError {
        DbError::new(
            "closed",
            "the handle is closed: its pool was closed, or its transaction ended",
        )
    }

    /// A call of a cancelled task: its statement was stopped, or never ran.
    fn cancelled() -> DbError {
        DbError::new("cancelled", "cancelled")
    }

    fn from_pg(e: postgres::Error, connecting: bool) -> DbError {
        let Some(db) = e.as_db_error() else {
            let kind = if connecting {
                "connect"
            } else if e.is_closed() {
                "connection"
            } else {
                "query"
            };
            let mut error = DbError::new(kind, &e.to_string());
            error.broken = e.is_closed();
            return error;
        };
        let code = db.code().code();
        let kind = if connecting {
            "connect"
        } else if code.starts_with("23") {
            "constraint"
        } else if code == "57014" {
            "timeout"
        } else {
            "query"
        };
        let mut members = vec![
            format!("\"kind\":{}", json::quote(kind)),
            format!("\"code\":{}", json::quote(code)),
            format!("\"message\":{}", json::quote(db.message())),
        ];
        if let Some(c) = db.constraint() {
            members.push(format!("\"constraint\":{}", json::quote(c)));
        }
        if let Some(d) = db.detail() {
            members.push(format!("\"detail\":{}", json::quote(d)));
        }
        DbError {
            text: format!("{{{}}}", members.join(",")),
            // A connection exception, or the server going away
            // (`admin_shutdown`, `crash_shutdown`, `cannot_connect_now`).
            broken: code.starts_with("08") || matches!(code, "57P01" | "57P02" | "57P03"),
            unsent: false,
            after_failure: code == "25P02",
            stale: match code {
                // "cached plan must not change result type", told from what
                // else has the code by who says it, as its words are in the
                // server's language.
                "0A000" if db.routine() == Some("RevalidateCachedQuery") => Stale::Refused,
                "26000" => Stale::Refused,
                _ if code.starts_with("22") || code.starts_with("42") => Stale::Perhaps,
                _ => Stale::No,
            },
        }
    }

    /// The error of preparing a statement (or of `BEGIN`), which runs
    /// nothing: on a closed connection, the statement was not sent.
    fn before_it_ran(e: postgres::Error) -> DbError {
        let mut error = DbError::from_pg(e, false);
        error.unsent = error.broken;
        error
    }

    pub fn text(self) -> String {
        self.text
    }
}

type DbResult<T> = Result<T, DbError>;

/// `db_open(url, options)`: a pool's handle. It connects once, so a wrong
/// URL or password is an error here. Options (JSON, each optional):
/// `pool_size` (10), `connect_timeout_ms` (5000), `statement_timeout_ms`
/// (30000), `max_rows` (10000), each a whole number of at least 1 (0 has no
/// meaning: not "none", not "zero"), `statement_cache` (100: how many prepared
/// statements each connection keeps, where 0 is none), and `trust` (PEM: the
/// authorities TLS trusts instead of the public ones). With `[net]`
/// (`peers`), a host it does not list is refused before connecting.
pub fn open(url: &str, options: &str, peers: Option<&crate::peers::Peers>) -> DbResult<i64> {
    let opts = if options.trim().is_empty() {
        Value::Obj(Vec::new())
    } else {
        json::parse(options).map_err(|e| DbError::new("options", &e))?
    };
    let number = |key: &str, default: f64| -> DbResult<u64> {
        match opts.get(key) {
            None | Some(Value::Null) => Ok(default as u64),
            Some(Value::Num(n)) if *n >= 1.0 && n.fract() == 0.0 => Ok(*n as u64),
            Some(_) => Err(DbError::new(
                "options",
                &format!("{key} must be a whole number of at least 1"),
            )),
        }
    };
    let size = number("pool_size", 10.0)? as usize;
    let connect_timeout = number("connect_timeout_ms", 5000.0)?;
    let statement_timeout = number("statement_timeout_ms", 30000.0)?;
    let max_rows = number("max_rows", 10000.0)? as usize;
    let statements = match opts.get("statement_cache") {
        Some(Value::Num(0.0)) => 0,
        Some(Value::Num(n)) if *n < 0.0 || n.fract() != 0.0 => {
            return Err(DbError::new(
                "options",
                "statement_cache must be a whole number, and not negative",
            ));
        }
        _ => number("statement_cache", 100.0)? as usize,
    };
    let trust = match opts.get("trust") {
        None | Some(Value::Null) => "",
        Some(Value::Str(s)) => s.as_str(),
        Some(_) => return Err(DbError::new("options", "trust must be PEM text")),
    };
    // Not echoed in errors: the URL holds the password.
    let (mode, url) = sslmode(url)?;
    let mut config: postgres::Config = url
        .parse()
        .map_err(|_| DbError::new("connect", "the database URL is not valid"))?;
    if let Some(peers) = peers {
        check_peers(&config, peers)?;
    }
    let tls = match mode.unwrap_or_else(|| default_ssl(&config)) {
        // Authorities to trust for a connection in the clear: a mistake
        // that would otherwise pass unseen.
        Ssl::Off if !trust.is_empty() => {
            return Err(DbError::new(
                "options",
                "trust is given, and the connection is not inside TLS: write sslmode=verify-full",
            ));
        }
        Ssl::Off => {
            config.ssl_mode(postgres::config::SslMode::Disable);
            None
        }
        Ssl::Verify => {
            config.ssl_mode(postgres::config::SslMode::Require);
            Some(MakeTls::new(trust).map_err(|e| DbError::new("options", &e))?)
        }
    };
    config.connect_timeout(Duration::from_millis(connect_timeout));
    config.options(&format!("-c statement_timeout={statement_timeout}"));
    let first = Conn::new(connect(&config, &tls)?, statements);
    let pool = Pool {
        config,
        tls,
        size,
        max_rows,
        statements,
        wait: (connect_timeout > 0).then(|| Duration::from_millis(connect_timeout)),
        state: Mutex::new(PoolState {
            idle: vec![first],
            open: 1,
            closed: false,
        }),
        freed: Condvar::new(),
    };
    let mut dbs = DBS.lock().unwrap();
    dbs.next += 1;
    let h = dbs.next;
    dbs.pools.insert(h, Arc::new(pool));
    Ok(h)
}

/// Whether `[net]` lets the pool connect where `config` says (SPEC §16,
/// "Where the network goes"): each host with its port (5432 unless the URL
/// says), and each `hostaddr`, where tokio-postgres connects when one is
/// given. A Unix socket is not the network, and is not held to it.
fn check_peers(config: &postgres::Config, peers: &crate::peers::Peers) -> DbResult<()> {
    use postgres::config::Host;
    let ports = config.get_ports();
    let port = |i: usize| match ports {
        [] => 5432,
        [one] => *one,
        many => many.get(i).copied().unwrap_or(5432),
    };
    for (i, h) in config.get_hosts().iter().enumerate() {
        if let Host::Tcp(name) = h {
            peers
                .check_connect(name, port(i))
                .map_err(|e| DbError::new("connect", &e))?;
        }
    }
    for (i, ip) in config.get_hostaddrs().iter().enumerate() {
        peers
            .check_connect(&ip.to_string(), port(i))
            .map_err(|e| DbError::new("connect", &e))?;
    }
    Ok(())
}

/// How a pool's connections use TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ssl {
    /// In the clear: `sslmode=disable`.
    Off,
    /// Inside TLS, the server's certificate verified for its host name:
    /// `require`, `verify-ca` and `verify-full` alike.
    Verify,
}

/// Ayu's reading of the URL's `sslmode` (SPEC §6.1): the mode it says, if
/// it says one, and the URL with tokio-postgres's word for it (which has
/// no `verify-full`). libpq's `prefer` and `allow`, which go on in the
/// clear when the server (or anyone on the path) says it has no TLS, are
/// refused. Errors do not show the URL, only the mode's value.
fn sslmode(url: &str) -> DbResult<(Option<Ssl>, String)> {
    let mut mode = None;
    let mut out = String::with_capacity(url.len());
    let mut from = 0;
    while let Some(i) = url[from..].find("sslmode=") {
        let at = from + i;
        let value_at = at + "sslmode=".len();
        let end = url[value_at..]
            .find(|c: char| c == '&' || c.is_whitespace())
            .map_or(url.len(), |e| value_at + e);
        let a_key = at == 0 || matches!(url.as_bytes()[at - 1], b'?' | b'&' | b' ' | b'\t' | b'\n');
        out.push_str(&url[from..value_at]);
        if a_key {
            let value = &url[value_at..end];
            let (ssl, word) = match value {
                "disable" => (Ssl::Off, "disable"),
                "require" | "verify-ca" | "verify-full" => (Ssl::Verify, "require"),
                "prefer" | "allow" => {
                    return Err(DbError::new(
                        "connect",
                        &format!(
                            "sslmode={value} goes on in the clear whenever the server, or anyone on the path, says it has no TLS: write sslmode=verify-full, or sslmode=disable"
                        ),
                    ));
                }
                _ => {
                    return Err(DbError::new(
                        "connect",
                        "the database URL's sslmode is not disable, require, verify-ca or verify-full",
                    ));
                }
            };
            mode = Some(ssl);
            out.push_str(word);
        } else {
            out.push_str(&url[value_at..end]);
        }
        from = end;
    }
    out.push_str(&url[from..]);
    Ok((mode, out))
}

/// Without `sslmode`: in the clear to a database on this machine
/// (every host `localhost`, a loopback address or a Unix socket, and every
/// `hostaddr` a loopback address), where there is no path to protect, and
/// inside TLS to any other.
fn default_ssl(config: &postgres::Config) -> Ssl {
    use postgres::config::Host;
    let hosts = config.get_hosts();
    let here = !hosts.is_empty()
        && hosts.iter().all(|h| match h {
            Host::Tcp(name) => {
                name.eq_ignore_ascii_case("localhost")
                    || name
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
            }
            #[cfg(unix)]
            Host::Unix(_) => true,
        })
        // tokio-postgres connects to `hostaddr` when it is given, whatever
        // the host's name says.
        && config.get_hostaddrs().iter().all(|ip| ip.is_loopback());
    if here { Ssl::Off } else { Ssl::Verify }
}

/// A new connection, inside TLS if the pool says so. A TLS error says what
/// went wrong, without tokio-postgres's words around it.
fn connect(config: &postgres::Config, tls: &Option<MakeTls>) -> DbResult<Client> {
    let r = match tls {
        Some(tls) => config.connect(tls.clone()),
        None => config.connect(NoTls),
    };
    r.map_err(|e| {
        let source = std::error::Error::source(&e);
        // A handshake of ours that failed: its own words (`tls.rs`).
        if let Some(ours) = source.and_then(|s| s.downcast_ref::<crate::tls::postgres::Error>()) {
            return DbError::new("connect", &ours.to_string());
        }
        // The server answered `N` to the request for TLS: tokio-postgres
        // gives that as text only (`tests/tls.rs` holds the message, so a
        // change of its words fails a test).
        if source.is_some_and(|s| s.to_string() == "server does not support TLS") {
            return DbError::new(
                "connect",
                "the database server has no TLS, which the URL's sslmode asks for, or which Ayu uses for a database on another machine: if the path to it is trusted, write sslmode=disable",
            );
        }
        DbError::from_pg(e, true)
    })
}

impl Pool {
    /// A connection: an idle one, a new one if there are fewer than `size`,
    /// or the next one given back. A cancelled task stops waiting, and a
    /// wait longer than the connect timeout is an error: a task that holds
    /// every connection and asks for one more would wait for itself.
    fn take(&self, cancelled: Cancelled) -> DbResult<Conn> {
        let until = self.wait.map(|w| Instant::now() + w);
        let mut state = self.state.lock().unwrap();
        loop {
            if state.closed {
                return Err(DbError::closed());
            }
            if cancelled.is_some_and(|c| c()) {
                return Err(DbError::cancelled());
            }
            if let Some(c) = state.idle.pop() {
                if !c.client.is_closed() {
                    return Ok(c);
                }
                state.open -= 1;
                continue;
            }
            if state.open < self.size {
                state.open += 1;
                drop(state);
                return connect(&self.config, &self.tls)
                    .map(|c| Conn::new(c, self.statements))
                    .inspect_err(|_| {
                        self.state.lock().unwrap().open -= 1;
                        self.freed.notify_one();
                    });
            }
            let left = until.map(|u| u.saturating_duration_since(Instant::now()));
            if left.is_some_and(|l| l.is_zero()) {
                return Err(DbError::new(
                    "connect",
                    &format!(
                        "no connection of the pool came free in {} ms: all {} are in use",
                        self.wait.unwrap_or_default().as_millis(),
                        self.size
                    ),
                ));
            }
            // (A task that can be cancelled looks every 10 ms.)
            let step = match (cancelled, left) {
                (Some(_), Some(l)) => Some(l.min(Duration::from_millis(10))),
                (Some(_), None) => Some(Duration::from_millis(10)),
                (None, l) => l,
            };
            state = match step {
                None => self.freed.wait(state).unwrap(),
                Some(step) => self.freed.wait_timeout(state, step).unwrap().0,
            };
        }
    }

    /// Gives a connection back; a broken one, or one of a closed pool, is
    /// dropped.
    fn give(&self, mut c: Conn) {
        let mut state = self.state.lock().unwrap();
        if state.closed || c.client.is_closed() {
            state.open -= 1;
        } else {
            c.answered = Some(Instant::now());
            state.idle.push(c);
        }
        drop(state);
        self.freed.notify_one();
    }

    /// A connection on which `first` (what prepares a statement, or begins
    /// a transaction) worked, with what it gave. A connection the server
    /// closed while it lay idle is found here, since nothing reads an idle
    /// one: it is dropped and the next is tried, which in the end is a new
    /// one.
    fn take_ready<P>(
        &self,
        cancelled: Cancelled,
        first: impl Fn(&mut Conn) -> DbResult<P>,
    ) -> DbResult<(Conn, P)> {
        let mut dropped = 0;
        loop {
            let mut c = self.take(cancelled)?;
            match first(&mut c) {
                Ok(p) => return Ok((c, p)),
                Err(e) if e.unsent && dropped <= self.size => {
                    dropped += 1;
                    self.discard(c);
                }
                Err(e) if e.broken => {
                    self.discard(c);
                    return Err(e);
                }
                Err(e) => {
                    self.give(c);
                    return Err(e);
                }
            }
        }
    }

    /// Drops a connection that cannot be used again, so that the next call
    /// opens a new one in its place. What closed it (a restart, a failover) may
    /// have closed the idle ones, so each is asked before it is relied on.
    fn discard(&self, c: Conn) {
        drop(c);
        let mut state = self.state.lock().unwrap();
        state.open -= 1;
        for idle in &mut state.idle {
            idle.answered = None;
        }
        drop(state);
        self.freed.notify_one();
    }
}

/// Runs `f` with a connection for handle `h`: a transaction's own, or one
/// taken from a pool for the call. In a cancelled task it does not run, and
/// a cancellation while it runs stops its statement ([`watched`]).
fn with_client<T>(
    h: i64,
    cancelled: Cancelled,
    sql: &str,
    f: impl Fn(&mut Client, &postgres::Statement, &Pool) -> DbResult<T>,
) -> DbResult<T> {
    if cancelled.is_some_and(|c| c()) {
        return Err(DbError::cancelled());
    }
    enum Of {
        Pool(Arc<Pool>),
        Tx(Arc<Pool>, Box<Conn>),
    }
    let of = {
        let mut dbs = DBS.lock().unwrap();
        if let Some(p) = dbs.pools.get(&h) {
            Of::Pool(p.clone())
        } else if let Some(tx) = dbs.txs.get_mut(&h) {
            match tx.client.take() {
                Some(c) => Of::Tx(tx.pool.clone(), Box::new(c)),
                None => {
                    return Err(DbError::new(
                        "busy",
                        "the transaction is running another statement",
                    ));
                }
            }
        } else {
            return Err(DbError::closed());
        }
    };
    match of {
        Of::Pool(pool) => {
            let (mut c, ready) = pool.take_ready(cancelled, |c| c.ready(sql))?;
            let r = watched(&mut c, &pool.tls, cancelled, |c| {
                c.run(sql, ready, true, |c, statement| f(c, statement, &pool))
            });
            match &r {
                Err(e) if e.broken => pool.discard(c),
                _ => pool.give(c),
            }
            r
        }
        Of::Tx(pool, mut c) => {
            let tls = pool.tls.clone();
            let r = watched(&mut c, &tls, cancelled, |c| {
                // The transaction is the connection's use: what it is asked
                // first would tell nothing that the statement does not.
                c.answered = Some(Instant::now());
                let ready = c.ready(sql)?;
                c.run(sql, ready, false, |c, statement| f(c, statement, &pool))
            });
            match DBS.lock().unwrap().txs.get_mut(&h) {
                Some(tx) => {
                    tx.client = Some(*c);
                    if let Err(e) = &r
                        && !e.after_failure
                    {
                        tx.failed = Some(e.clone());
                    }
                }
                // Ended meanwhile (a rollback from another task, or its
                // task's end): the connection goes back, out of the
                // transaction.
                None => {
                    let _ = c.client.batch_execute("ROLLBACK");
                    pool.give(*c);
                }
            }
            r
        }
    }
}

/// Runs `f`, a statement on `c`, and stops the statement on the server if
/// the task is cancelled meanwhile (SPEC §8.2): the call then fails with
/// kind `cancelled`. A thread beside it watches, as `f` blocks.
///
/// The server ignores a cancellation that comes before the statement it is
/// meant for has started, so one sent while `f` is still sending the
/// statement would be lost, and the statement would run to its end (seen
/// in CI, under load, as a `pg_sleep(10)` that took 10 s). The watcher
/// therefore sends it again every [`CANCEL_AGAIN`] until `f` returns.
fn watched<T>(
    c: &mut Conn,
    tls: &Option<MakeTls>,
    cancelled: Cancelled,
    f: impl FnOnce(&mut Conn) -> DbResult<T>,
) -> DbResult<T> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let Some(cancelled) = cancelled else {
        return f(c);
    };
    // Cancelled before it starts: it does not start.
    if cancelled() {
        return Err(DbError::cancelled());
    }
    let token = c.client.cancel_token();
    let fired = AtomicBool::new(false);
    let (done, finished) = channel::<()>();
    let (fired_at, token) = (&fired, &token);
    let r = std::thread::scope(|s| {
        s.spawn(move || {
            let mut sent: Option<std::time::Instant> = None;
            while let Err(RecvTimeoutError::Timeout) =
                finished.recv_timeout(Duration::from_millis(10))
            {
                if cancelled() && sent.is_none_or(|t| t.elapsed() >= CANCEL_AGAIN) {
                    fired_at.store(true, Ordering::SeqCst);
                    // The statement then fails with code 57014. A
                    // cancellation that comes before it started, or after
                    // it ended, is ignored by the server, which is waiting
                    // for a statement; so it is sent until `f` returns.
                    // On a connection of its own, made as the pool's are.
                    let _ = match tls {
                        Some(tls) => token.cancel_query(tls.clone()),
                        None => token.cancel_query(NoTls),
                    };
                    sent = Some(std::time::Instant::now());
                }
            }
        });
        let r = f(c);
        drop(done);
        r
    });
    match r {
        Err(_) if fired.load(Ordering::SeqCst) => Err(DbError::cancelled()),
        r => r,
    }
}

/// How long [`watched`] waits before it sends a cancellation again.
const CANCEL_AGAIN: Duration = Duration::from_millis(200);

/// `db_query(handle, sql, params)`: the rows as JSON.
pub fn query(h: i64, sql: &str, params: &str, cancelled: Cancelled) -> DbResult<String> {
    let params = parse_params(params)?;
    with_client(h, cancelled, sql, |c, statement, pool| {
        let rows = c
            .query_raw(statement, params.iter())
            .map_err(|e| DbError::from_pg(e, false))?;
        rows_json(rows, pool.max_rows)
    })
}

/// `db_exec(handle, sql, params)`: how many rows the statement changed.
pub fn exec(h: i64, sql: &str, params: &str, cancelled: Cancelled) -> DbResult<i64> {
    let params = parse_params(params)?;
    with_client(h, cancelled, sql, |c, statement, _| {
        let refs: Vec<&(dyn ToSql + Sync)> =
            params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        c.execute(statement, &refs)
            .map(|n| n as i64)
            .map_err(|e| DbError::from_pg(e, false))
    })
}

/// `db_begin(pool)`: a transaction, with a connection of its own. It
/// belongs to the calling task, `owner`, until it ends.
pub fn begin(h: i64, cancelled: Cancelled, owner: u64) -> DbResult<i64> {
    if cancelled.is_some_and(|c| c()) {
        return Err(DbError::cancelled());
    }
    let pool = DBS
        .lock()
        .unwrap()
        .pools
        .get(&h)
        .cloned()
        .ok_or_else(DbError::closed)?;
    let (c, ()) = pool.take_ready(cancelled, |c| {
        c.client
            .batch_execute("BEGIN")
            .map_err(DbError::before_it_ran)
    })?;
    let mut dbs = DBS.lock().unwrap();
    dbs.next += 1;
    let t = dbs.next;
    OPEN_TXS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    dbs.txs.insert(
        t,
        Tx {
            pool,
            client: Some(c),
            owner,
            failed: None,
        },
    );
    Ok(t)
}

/// `db_commit(tx)` (`commit`) and `db_rollback(tx)`: ends the transaction;
/// its connection goes back to the pool, and the handle is closed.
///
/// Postgres answers the `COMMIT` of a transaction that a statement failed by
/// rolling it back, and says so only in the command's name, which the driver
/// does not give: a program that ignored the statement's error would be told
/// that its changes are kept. So where a statement failed, the server is asked
/// first whether the transaction still stands (it does after a `rollback to` a
/// savepoint), and one that does not is rolled back and gives that error.
pub fn end(h: i64, commit: bool) -> DbResult<i64> {
    let tx = DBS.lock().unwrap().txs.remove(&h);
    if tx.is_some() {
        OPEN_TXS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
    let Some(Tx {
        pool,
        client: Some(mut c),
        failed,
        ..
    }) = tx
    else {
        return Err(DbError::closed());
    };
    let mut run = |sql| {
        c.client
            .batch_execute(sql)
            .map_err(|e| DbError::from_pg(e, false))
    };
    let r = match failed {
        Some(why) if commit => match run("SELECT 1") {
            Ok(()) => run("COMMIT"),
            Err(e) => {
                let _ = run("ROLLBACK");
                Err(if e.after_failure { why } else { e })
            }
        },
        _ => run(if commit { "COMMIT" } else { "ROLLBACK" }),
    };
    pool.give(c);
    r.map(|()| 0)
}

/// Whether task `owner` has a transaction open, which [`end_task`] would
/// roll back.
pub fn has_transactions(owner: u64) -> bool {
    if OPEN_TXS.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        return false;
    }
    DBS.lock().unwrap().txs.values().any(|tx| tx.owner == owner)
}

/// Rolls back the transactions task `owner` began and left open: it has
/// ended, by returning, failing or being cancelled (SPEC §6.1). One running
/// a statement in another task rolls back when that ends.
pub fn end_task(owner: u64) {
    let me = owner;
    let left: Vec<Tx> = {
        let mut dbs = DBS.lock().unwrap();
        if !dbs.txs.values().any(|tx| tx.owner == me) {
            return;
        }
        let mine: Vec<i64> = dbs
            .txs
            .iter()
            .filter(|(_, tx)| tx.owner == me)
            .map(|(h, _)| *h)
            .collect();
        let left: Vec<Tx> = mine.iter().filter_map(|h| dbs.txs.remove(h)).collect();
        OPEN_TXS.fetch_sub(left.len(), std::sync::atomic::Ordering::SeqCst);
        left
    };
    for tx in left {
        if let Some(mut c) = tx.client {
            let _ = c.client.batch_execute("ROLLBACK");
            tx.pool.give(c);
        }
    }
}

/// `db_close(pool)`: closes the pool's idle connections now, and the others
/// as they are given back. Its handle, and its transactions', are closed.
pub fn close(h: i64) -> DbResult<i64> {
    let pool = DBS.lock().unwrap().pools.remove(&h);
    let Some(pool) = pool else {
        return Err(DbError::closed());
    };
    {
        let mut state = pool.state.lock().unwrap();
        state.closed = true;
        state.open -= state.idle.len();
        state.idle.clear();
    }
    pool.freed.notify_all();
    // A transaction still open rolls back as its connection closes.
    let mut dbs = DBS.lock().unwrap();
    let before = dbs.txs.len();
    dbs.txs.retain(|_, tx| !Arc::ptr_eq(&tx.pool, &pool));
    OPEN_TXS.fetch_sub(before - dbs.txs.len(), std::sync::atomic::Ordering::SeqCst);
    Ok(0)
}

// ---------------------------------------------------------- parameters

/// A parameter, in Postgres's text format with no type of its own.
#[derive(Debug)]
enum Param {
    Null,
    Text(String),
}

impl ToSql for Param {
    fn to_sql(
        &self,
        _ty: &Type,
        out: &mut postgres::types::private::BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        match self {
            Param::Null => Ok(IsNull::Yes),
            Param::Text(s) => {
                out.extend_from_slice(s.as_bytes());
                Ok(IsNull::No)
            }
        }
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }

    fn encode_format(&self, _ty: &Type) -> postgres::types::Format {
        postgres::types::Format::Text
    }

    postgres::types::to_sql_checked!();
}

/// The parameters: a JSON array of `{"null": true}`, `{"bool": b}`,
/// `{"int": "123"}` (a string, so 64 bits survive), `{"float": 1.5}`,
/// `{"text": "x"}` or `{"bytes": "<base64>"}`.
fn parse_params(text: &str) -> DbResult<Vec<Param>> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let bad = |why: &str| DbError::new("params", why);
    let Value::Arr(items) = json::parse(text).map_err(|e| bad(&e))? else {
        return Err(bad("the parameters must be a JSON array"));
    };
    items
        .iter()
        .map(|item| {
            let Value::Obj(members) = item else {
                return Err(bad("each parameter must be an object with one tag"));
            };
            let [(tag, v)] = members.as_slice() else {
                return Err(bad("each parameter must be an object with one tag"));
            };
            Ok(match (tag.as_str(), v) {
                ("null", _) => Param::Null,
                ("bool", Value::Bool(b)) => Param::Text(if *b { "t" } else { "f" }.into()),
                ("int", Value::Str(s)) if s.parse::<i64>().is_ok() => Param::Text(s.clone()),
                ("float", Value::Num(n)) => Param::Text(n.to_string()),
                ("float", Value::Str(s))
                    if ["NaN", "Infinity", "-Infinity"].contains(&s.as_str()) =>
                {
                    Param::Text(s.clone())
                }
                ("text", Value::Str(s)) => Param::Text(s.clone()),
                ("bytes", Value::Str(s)) => {
                    let bytes = base64_decode(s).ok_or_else(|| bad("bytes must be base64"))?;
                    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                    Param::Text(format!("\\x{hex}"))
                }
                (tag, _) => {
                    return Err(bad(&format!(
                        "a parameter tagged {tag:?} with a value it cannot have"
                    )));
                }
            })
        })
        .collect()
}

// ---------------------------------------------------------------- rows

/// A column's value as it came, in Postgres's binary format.
struct Raw<'a> {
    ty: Type,
    bytes: Option<&'a [u8]>,
}

impl<'a> FromSql<'a> for Raw<'a> {
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Raw {
            ty: ty.clone(),
            bytes: Some(raw),
        })
    }

    fn from_sql_null(ty: &Type) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Raw {
            ty: ty.clone(),
            bytes: None,
        })
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }
}

fn rows_json(rows: postgres::RowIter<'_>, max_rows: usize) -> DbResult<String> {
    use postgres::fallible_iterator::FallibleIterator;
    let mut rows = rows;
    let mut out = String::from("[");
    let mut n = 0;
    let mut names: Option<Vec<String>> = None;
    while let Some(row) = rows.next().map_err(|e| DbError::from_pg(e, false))? {
        if n == max_rows {
            return Err(DbError::new(
                "too_many_rows",
                &format!("the query gave more than {max_rows} rows (the pool's max_rows)"),
            ));
        }
        let names = match &names {
            Some(ns) => ns,
            None => {
                let ns: Vec<String> = row.columns().iter().map(|c| c.name().to_string()).collect();
                for (i, a) in ns.iter().enumerate() {
                    if ns[..i].contains(a) {
                        return Err(DbError::new(
                            "query",
                            &format!(
                                "two columns of the result are named {a:?}; give one another name with `as`"
                            ),
                        ));
                    }
                }
                names.insert(ns)
            }
        };
        if n > 0 {
            out.push(',');
        }
        out.push('{');
        for (i, name) in names.iter().enumerate() {
            let raw: Raw = row
                .try_get(i)
                .map_err(|e| DbError::new("query", &e.to_string()))?;
            if i > 0 {
                out.push(',');
            }
            out.push_str(&json::quote(name));
            out.push(':');
            value_json(&raw.ty, raw.bytes, &mut out)
                .map_err(|why| DbError::new("type", &format!("column {name:?}: {why}")))?;
        }
        out.push('}');
        n += 1;
    }
    out.push(']');
    Ok(out)
}

fn be<const N: usize>(b: &[u8], at: usize) -> Result<[u8; N], String> {
    b.get(at..at + N)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| "a value shorter than its type".to_string())
}

/// Appends the JSON of one value of type `ty`, from its binary format.
fn value_json(ty: &Type, bytes: Option<&[u8]>, out: &mut String) -> Result<(), String> {
    let Some(b) = bytes else {
        out.push_str("null");
        return Ok(());
    };
    match *ty {
        Type::BOOL => out.push_str(if b.first() == Some(&1) {
            "true"
        } else {
            "false"
        }),
        Type::INT2 => out.push_str(&i16::from_be_bytes(be(b, 0)?).to_string()),
        Type::INT4 => out.push_str(&i32::from_be_bytes(be(b, 0)?).to_string()),
        Type::INT8 => out.push_str(&i64::from_be_bytes(be(b, 0)?).to_string()),
        Type::OID => out.push_str(&u32::from_be_bytes(be(b, 0)?).to_string()),
        Type::FLOAT4 => float_json(f32::from_be_bytes(be(b, 0)?) as f64, out),
        Type::FLOAT8 => float_json(f64::from_be_bytes(be(b, 0)?), out),
        Type::JSON => out.push_str(text(b)?),
        Type::JSONB => out.push_str(text(b.get(1..).unwrap_or_default())?),
        Type::UUID => {
            let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
            if h.len() != 32 {
                return Err("a uuid of the wrong length".into());
            }
            out.push_str(&json::quote(&format!(
                "{}-{}-{}-{}-{}",
                &h[0..8],
                &h[8..12],
                &h[12..16],
                &h[16..20],
                &h[20..]
            )));
        }
        Type::BYTEA => out.push_str(&json::quote(&base64_encode(b))),
        Type::NUMERIC => out.push_str(&json::quote(&numeric(b)?)),
        Type::DATE => out.push_str(&json::quote(&date(i32::from_be_bytes(be(b, 0)?)))),
        Type::TIMESTAMP => {
            out.push_str(&json::quote(&timestamp(i64::from_be_bytes(be(b, 0)?), "")))
        }
        Type::TIMESTAMPTZ => {
            out.push_str(&json::quote(&timestamp(i64::from_be_bytes(be(b, 0)?), "Z")))
        }
        Type::TIME => out.push_str(&json::quote(&time_of_day(i64::from_be_bytes(be(b, 0)?)))),
        Type::INTERVAL => out.push_str(&json::quote(&interval(
            i64::from_be_bytes(be(b, 0)?),
            i32::from_be_bytes(be(b, 8)?),
            i32::from_be_bytes(be(b, 12)?),
        ))),
        _ => match ty.kind() {
            postgres::types::Kind::Array(elem) => array_json(elem, b, out)?,
            postgres::types::Kind::Enum(_) => out.push_str(&json::quote(text(b)?)),
            // Text and the types sent as text (varchar, name, citext, ...).
            _ => match std::str::from_utf8(b) {
                Ok(s) if is_text_type(ty) || !s.contains('\0') => out.push_str(&json::quote(s)),
                _ => {
                    return Err(format!(
                        "the type {} is not supported yet; cast it to text",
                        ty.name()
                    ));
                }
            },
        },
    }
    Ok(())
}

fn is_text_type(ty: &Type) -> bool {
    matches!(
        *ty,
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN
    )
}

fn text(b: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(b).map_err(|_| "text that is not UTF-8".to_string())
}

fn float_json(f: f64, out: &mut String) {
    if f.is_nan() {
        out.push_str("\"NaN\"");
    } else if f.is_infinite() {
        out.push_str(if f > 0.0 {
            "\"Infinity\""
        } else {
            "\"-Infinity\""
        });
    } else {
        out.push_str(&format!("{f:?}"));
    }
}

/// An array of any number of dimensions, as nested JSON arrays.
fn array_json(elem: &Type, b: &[u8], out: &mut String) -> Result<(), String> {
    let ndim = i32::from_be_bytes(be(b, 0)?) as usize;
    if ndim == 0 {
        out.push_str("[]");
        return Ok(());
    }
    let mut dims = Vec::new();
    for d in 0..ndim {
        dims.push(i32::from_be_bytes(be(b, 12 + d * 8)?) as usize);
    }
    let mut at = 12 + ndim * 8;
    fn level(
        elem: &Type,
        b: &[u8],
        dims: &[usize],
        at: &mut usize,
        out: &mut String,
    ) -> Result<(), String> {
        out.push('[');
        for i in 0..dims[0] {
            if i > 0 {
                out.push(',');
            }
            if dims.len() > 1 {
                level(elem, b, &dims[1..], at, out)?;
            } else {
                let len = i32::from_be_bytes(be(b, *at)?);
                *at += 4;
                if len < 0 {
                    out.push_str("null");
                } else {
                    let len = len as usize;
                    let item = b
                        .get(*at..*at + len)
                        .ok_or("a value shorter than its type")?;
                    *at += len;
                    value_json(elem, Some(item), out)?;
                }
            }
        }
        out.push(']');
        Ok(())
    }
    level(elem, b, &dims, &mut at, out)
}

/// A `numeric` as its decimal text (`NaN`, `Infinity` and `-Infinity` too).
fn numeric(b: &[u8]) -> Result<String, String> {
    let ndigits = i16::from_be_bytes(be(b, 0)?) as usize;
    let weight = i16::from_be_bytes(be(b, 2)?) as i32;
    let sign = u16::from_be_bytes(be(b, 4)?);
    let dscale = u16::from_be_bytes(be(b, 6)?) as usize;
    match sign {
        0xC000 => return Ok("NaN".into()),
        0xD000 => return Ok("Infinity".into()),
        0xF000 => return Ok("-Infinity".into()),
        _ => {}
    }
    let mut digits = Vec::with_capacity(ndigits);
    for i in 0..ndigits {
        digits.push(i16::from_be_bytes(be(b, 8 + i * 2)?) as i32);
    }
    // Base-10000 digits: digit `i` is worth 10000^(weight - i).
    let mut int = String::new();
    for w in 0..=weight.max(-1) {
        let d = digits.get(w as usize).copied().unwrap_or(0);
        if int.is_empty() {
            if d != 0 {
                int.push_str(&d.to_string());
            }
        } else {
            int.push_str(&format!("{d:04}"));
        }
    }
    if int.is_empty() {
        int.push('0');
    }
    let mut frac = String::new();
    let mut i = weight + 1;
    while frac.len() < dscale {
        let d = if i >= 0 {
            digits.get(i as usize).copied().unwrap_or(0)
        } else {
            0
        };
        frac.push_str(&format!("{d:04}"));
        i += 1;
    }
    frac.truncate(dscale);
    let neg = if sign == 0x4000 { "-" } else { "" };
    Ok(if frac.is_empty() {
        format!("{neg}{int}")
    } else {
        format!("{neg}{int}.{frac}")
    })
}

/// The civil date `days` after 2000-01-01, as `YYYY-MM-DD`.
fn date(days: i32) -> String {
    match days {
        i32::MAX => "infinity".into(),
        i32::MIN => "-infinity".into(),
        _ => {
            let (y, m, d) = civil(days as i64 + 10957);
            format!("{y:04}-{m:02}-{d:02}")
        }
    }
}

/// Days since 1970-01-01 to (year, month, day), by Howard Hinnant's method.
fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

/// Microseconds after 2000-01-01 00:00, as `YYYY-MM-DDTHH:MM:SS[.ffffff]`
/// followed by `zone`.
fn timestamp(us: i64, zone: &str) -> String {
    match us {
        i64::MAX => return "infinity".into(),
        i64::MIN => return "-infinity".into(),
        _ => {}
    }
    let day = us.div_euclid(86_400_000_000);
    let rest = us.rem_euclid(86_400_000_000);
    let (y, m, d) = civil(day + 10957);
    format!("{y:04}-{m:02}-{d:02}T{}{zone}", time_of_day(rest))
}

/// Microseconds after midnight, as `HH:MM:SS[.ffffff]`.
fn time_of_day(us: i64) -> String {
    let s = us / 1_000_000;
    let frac = us % 1_000_000;
    let hms = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if frac == 0 {
        hms
    } else {
        let f = format!("{frac:06}");
        format!("{hms}.{}", f.trim_end_matches('0'))
    }
}

/// An `interval` in ISO 8601: `P1Y2M3DT4H5M6.5S`, `PT0S` when empty.
fn interval(us: i64, days: i32, months: i32) -> String {
    let mut out = String::from("P");
    let (y, m) = (months / 12, months % 12);
    for (n, unit) in [(y as i64, 'Y'), (m as i64, 'M'), (days as i64, 'D')] {
        if n != 0 {
            out.push_str(&format!("{n}{unit}"));
        }
    }
    if us != 0 {
        out.push('T');
        let (h, rest) = (us / 3_600_000_000, us % 3_600_000_000);
        let (min, rest) = (rest / 60_000_000, rest % 60_000_000);
        if h != 0 {
            out.push_str(&format!("{h}H"));
        }
        if min != 0 {
            out.push_str(&format!("{min}M"));
        }
        if rest != 0 {
            let (s, frac) = (rest / 1_000_000, (rest % 1_000_000).abs());
            if frac == 0 {
                out.push_str(&format!("{s}S"));
            } else {
                let f = format!("{frac:06}");
                let sign = if rest < 0 && s == 0 { "-" } else { "" };
                out.push_str(&format!("{sign}{s}.{}S", f.trim_end_matches('0')));
            }
        }
    }
    if out == "P" {
        out.push_str("T0S");
    }
    out
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for chunk in b.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, x)| n | (*x as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut n, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = B64.iter().position(|x| *x == c)? as u32;
        n = n << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ------------------------------------------------------ `ayu check --db`

/// What a column gives a program, or a parameter takes from one, as the
/// rows' JSON has it (see `value_json`).
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Bool,
    Int,
    Float,
    /// Text, and every type that is given as text: `uuid`, `numeric`, dates.
    Text,
    /// `json` and `jsonb`: whatever the value holds.
    Json,
    Array(Box<Shape>),
}

/// A type of the database: its name (`int8`, `_text`) and its shape.
#[derive(Debug, Clone)]
pub struct DbType {
    pub name: String,
    pub shape: Shape,
}

#[derive(Debug, Clone)]
pub struct DbColumn {
    pub name: String,
    pub ty: DbType,
    /// Whether it may be null, where the column is a table's own; `None`
    /// for one that is computed.
    pub nullable: Option<bool>,
}

/// A statement as the database sees it, without running it.
#[derive(Debug, Clone)]
pub struct Described {
    pub params: Vec<DbType>,
    pub columns: Vec<DbColumn>,
}

fn db_type(ty: &Type) -> DbType {
    fn shape(ty: &Type) -> Shape {
        match *ty {
            Type::BOOL => Shape::Bool,
            Type::INT2 | Type::INT4 | Type::INT8 | Type::OID => Shape::Int,
            Type::FLOAT4 | Type::FLOAT8 => Shape::Float,
            Type::JSON | Type::JSONB => Shape::Json,
            _ => match ty.kind() {
                postgres::types::Kind::Array(elem) => Shape::Array(Box::new(shape(elem))),
                _ => Shape::Text,
            },
        }
    }
    DbType {
        name: ty.name().to_string(),
        shape: shape(ty),
    }
}

/// A connection that describes statements, for `ayu check --db`.
pub struct Describer {
    client: Client,
}

impl Describer {
    /// Connects to the database at `url`. The URL is not in the error: it
    /// holds the password.
    pub fn connect(url: &str) -> Result<Describer, String> {
        let mut config: postgres::Config = url
            .parse()
            .map_err(|_| "the database URL is not valid".to_string())?;
        config.connect_timeout(Duration::from_secs(5));
        let client = config.connect(NoTls).map_err(|e| match e.as_db_error() {
            Some(db) => db.message().to_string(),
            None => e.to_string(),
        })?;
        Ok(Describer { client })
    }

    /// Prepares `sql` and says what its parameters and columns are. The
    /// statement is not run. An error is the database's own message.
    pub fn describe(&mut self, sql: &str) -> Result<Described, String> {
        let statement = self
            .client
            .prepare(sql)
            .map_err(|e| match e.as_db_error() {
                Some(db) => match db.hint() {
                    Some(hint) => format!("{} ({hint})", db.message()),
                    None => db.message().to_string(),
                },
                None => e.to_string(),
            })?;
        let params = statement.params().iter().map(db_type).collect();
        let mut columns = Vec::new();
        for c in statement.columns() {
            let nullable = match (c.table_oid(), c.column_id()) {
                (Some(table), Some(column)) => self
                    .client
                    .query_opt(
                        "select attnotnull from pg_catalog.pg_attribute where attrelid = $1 and attnum = $2",
                        &[&table, &column],
                    )
                    .ok()
                    .flatten()
                    .map(|row| !row.get::<_, bool>(0)),
                _ => None,
            };
            columns.push(DbColumn {
                name: c.name().to_string(),
                ty: db_type(c.type_()),
                nullable,
            });
        }
        Ok(Described { params, columns })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each number in the options is at least 1: 0 means neither "none"
    /// nor "zero", so it is refused before anything connects.
    #[test]
    fn options_refuse_zero() {
        for key in [
            "pool_size",
            "connect_timeout_ms",
            "statement_timeout_ms",
            "max_rows",
        ] {
            for bad in ["0", "-1", "1.5", "\"5\""] {
                let e = open(
                    "postgres://u@127.0.0.1:1/d",
                    &format!("{{\"{key}\": {bad}}}"),
                    None,
                )
                .map(|_| ())
                .map_err(|e| e.text());
                let e = format!("{e:?}");
                assert!(
                    e.contains(&format!("{key} must be a whole number of at least 1")),
                    "{key}={bad}: {e}"
                );
            }
        }
    }

    /// 0 is a number of prepared statements to keep, unlike the others' 0.
    #[test]
    fn statement_cache_may_be_zero() {
        let error = |n: &str| {
            open(
                "postgres://u@127.0.0.1:1/d",
                &format!("{{\"statement_cache\": {n}}}"),
                None,
            )
            .unwrap_err()
            .text()
        };
        for good in ["0", "7"] {
            assert!(error(good).contains("\"connect\""), "{}", error(good));
        }
        for bad in ["-1", "1.5", "\"5\""] {
            assert!(
                error(bad).contains("statement_cache must be a whole number"),
                "{}",
                error(bad)
            );
        }
    }

    #[test]
    fn sslmode_is_read_as_ayu_reads_it() {
        let read = |url: &str| sslmode(url).map_err(|e| e.text());
        assert_eq!(
            read("postgres://u:p@db.example.com/app?sslmode=verify-full&x=1").unwrap(),
            (
                Some(Ssl::Verify),
                "postgres://u:p@db.example.com/app?sslmode=require&x=1".to_string()
            )
        );
        assert_eq!(
            read("host=h sslmode=verify-ca").unwrap().0,
            Some(Ssl::Verify)
        );
        assert_eq!(
            read("postgres://h/a?sslmode=require").unwrap().0,
            Some(Ssl::Verify)
        );
        assert_eq!(
            read("postgres://h/a?sslmode=disable").unwrap().0,
            Some(Ssl::Off)
        );
        assert_eq!(read("postgres://h/a?xsslmode=disable").unwrap().0, None);
        assert_eq!(
            read("postgres://h/a").unwrap(),
            (None, "postgres://h/a".to_string())
        );
        for refused in ["prefer", "allow", "verify", ""] {
            let e = read(&format!("postgres://u:secret@h/a?sslmode={refused}")).unwrap_err();
            assert!(!e.contains("secret") && e.contains("sslmode"), "{e}");
        }
    }

    #[test]
    fn without_sslmode_only_this_machine_is_in_the_clear() {
        let default = |url: &str| default_ssl(&url.parse().unwrap());
        assert_eq!(default("postgres://u@localhost/a"), Ssl::Off);
        assert_eq!(default("postgres://u@127.0.0.1:5433/a"), Ssl::Off);
        assert_eq!(default("postgres://u@[::1]/a"), Ssl::Off);
        assert_eq!(default("host=/var/run/postgresql user=u"), Ssl::Off);
        assert_eq!(default("postgres://u@db.example.com/a"), Ssl::Verify);
        assert_eq!(default("postgres://u@10.0.0.5/a"), Ssl::Verify);
        assert_eq!(default("postgres://u@db/a"), Ssl::Verify);
        assert_eq!(default("host=localhost,db.example.com user=u"), Ssl::Verify);
        // `hostaddr` is where the connection goes: the host's name alone does
        // not make it this machine.
        assert_eq!(
            default("host=localhost hostaddr=10.0.0.5 user=u"),
            Ssl::Verify
        );
        assert_eq!(
            default("postgres://u@localhost/a?hostaddr=10.0.0.5"),
            Ssl::Verify
        );
        assert_eq!(
            default("host=localhost hostaddr=127.0.0.1 user=u"),
            Ssl::Off
        );
        assert_eq!(default("postgres://u@localhost/a?hostaddr=::1"), Ssl::Off);
    }

    #[test]
    fn base64_round_trips() {
        for b in [&b""[..], b"f", b"fo", b"foo", b"foob", b"\x00\xff\x10"] {
            assert_eq!(base64_decode(&base64_encode(b)).unwrap(), b);
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn dates_and_times() {
        assert_eq!(date(0), "2000-01-01");
        assert_eq!(date(-1), "1999-12-31");
        assert_eq!(date(9497), "2026-01-01");
        assert_eq!(timestamp(1_500_000, "Z"), "2000-01-01T00:00:01.5Z");
        assert_eq!(time_of_day(3_723_000_000), "01:02:03");
        assert_eq!(interval(0, 0, 0), "PT0S");
        assert_eq!(interval(3_723_500_000, 3, 14), "P1Y2M3DT1H2M3.5S");
    }

    #[test]
    fn numerics() {
        // 12345.678: digits [1, 2345, 6780], weight 1, dscale 3.
        let mut b = Vec::new();
        for v in [3i16, 1, 0, 3] {
            b.extend(v.to_be_bytes());
        }
        for d in [1i16, 2345, 6780] {
            b.extend(d.to_be_bytes());
        }
        assert_eq!(numeric(&b).unwrap(), "12345.678");
        // -0.05: digits [500], weight -1, dscale 2.
        let mut b = Vec::new();
        for v in [1i16, -1, 0x4000u16 as i16, 2, 500] {
            b.extend(v.to_be_bytes());
        }
        assert_eq!(numeric(&b).unwrap(), "-0.05");
    }
}
