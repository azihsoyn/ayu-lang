//! Where the network goes (SPEC §16, "Where the network goes"): the peers a
//! program may listen on and connect to, from `[net]` in its `ayu.toml`.
//!
//! ```toml
//! [net]
//! listen  = [":8080", "127.0.0.1:9000"]
//! connect = ["db.internal:5432", "api.stripe.com:443", "*.internal:443"]
//! ```
//!
//! - **A peer** is a host and a port; the port is required. The host is a
//!   name (matched without regard to case, as DNS does), an IPv4 address, an
//!   IPv6 address in brackets (`[::1]:8080`), or `*.` and a name: `*` stands
//!   for exactly one leading label, so `*.internal` matches `db.internal` and
//!   not `a.b.internal` or `internal`. A `listen` peer may leave the host out
//!   (`:8080`): every address of this machine.
//! - **What is matched** is the host as the program wrote it (the URL's
//!   host, the database URL's `host` and `hostaddr`, the address given to
//!   `listen_on`), before any name is resolved. A name never matches an
//!   address and an address never matches a name, so an IP literal is listed
//!   as an IP.
//! - **Without `[net]`** a program is not limited. With it, a key left out
//!   is an empty list: nothing may go that way.
//!
//! The host checks every listen and connect against the lists before a byte
//! is sent ([`Peers::check_connect`], [`Peers::check_listen`]). The limits
//! travel inside the compiled module, as the custom section [`SECTION`]
//! ([`embed`], [`in_module`]), so `ayu run`, an executable and a replay all
//! read them from what they run.

use crate::module::Dependency;
use std::fmt;
use std::net::IpAddr;
use std::path::Path;

/// The custom section that carries a program's `[net]` in its module.
pub const SECTION: &str = "ayu:net";

/// Which way a connection goes: what `ayu caps` shows of a function with
/// `Net`, and the key of `[net]` that lists its peers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    Listen,
    Connect,
}

impl Direction {
    pub fn key(self) -> &'static str {
        match self {
            Direction::Listen => "listen",
            Direction::Connect => "connect",
        }
    }
}

/// The host of a [`Peer`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Host {
    /// `:8080` (listen only): every address of this machine.
    Any,
    /// A name, in lowercase, without a trailing dot.
    Name(String),
    /// `*.suffix`: a name of one more label than `suffix`.
    Wild(String),
    Ip(IpAddr),
}

/// One entry of `listen` or `connect`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    host: Host,
    port: u16,
}

/// A host as a program gave it, read for matching: an address, or a name in
/// lowercase without a trailing dot.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Ip(IpAddr),
    Name(String),
}

impl Target {
    fn of(host: &str) -> Target {
        let bare = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        match bare.parse::<IpAddr>() {
            Ok(ip) => Target::Ip(ip),
            Err(_) => Target::Name(bare.trim_end_matches('.').to_ascii_lowercase()),
        }
    }
}

/// `host:port` as a peer is written: `[::1]:8080` for IPv6.
fn shown(host: &Target, port: u16) -> String {
    match host {
        Target::Ip(IpAddr::V6(a)) => format!("[{a}]:{port}"),
        Target::Ip(a) => format!("{a}:{port}"),
        Target::Name(n) => format!("{n}:{port}"),
    }
}

/// Whether `name` is a host name: labels of letters, digits, `-` and `_`,
/// the last not all digits (that would be an address written another way).
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        && !name
            .rsplit('.')
            .next()
            .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()))
}

impl Peer {
    /// Reads one entry of `listen` (where the host may be left out, and the
    /// port may be 0: any port the system chooses) or `connect`.
    pub fn parse(text: &str, dir: Direction) -> Result<Peer, String> {
        let listen = dir == Direction::Listen;
        let example = if listen {
            "\":8080\""
        } else {
            "\"api.example.com:443\""
        };
        let (host, port) = if let Some(inside) = text.strip_prefix('[') {
            let (addr, after) = inside
                .split_once(']')
                .ok_or_else(|| format!("{text:?}: an IPv6 address has no closing ]"))?;
            let ip = addr
                .parse::<std::net::Ipv6Addr>()
                .map_err(|_| format!("{text:?}: {addr:?} is not an IPv6 address"))?;
            let port = after
                .strip_prefix(':')
                .ok_or_else(|| format!("{text:?} has no port: write it as \"[{addr}]:8080\""))?;
            (Host::Ip(IpAddr::V6(ip)), port)
        } else {
            let Some((host, port)) = text.rsplit_once(':') else {
                return Err(format!(
                    "{text:?} has no port: a peer is a host and a port, as {example}"
                ));
            };
            if host.contains(':') {
                return Err(format!(
                    "{text:?}: an IPv6 address is written in brackets, as \"[::1]:8080\""
                ));
            }
            let host = if host.is_empty() {
                if !listen {
                    return Err(format!(
                        "{text:?} has no host: a peer to connect to names one, as {example} (a port alone is for listen)"
                    ));
                }
                Host::Any
            } else if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
                Host::Ip(IpAddr::V4(ip))
            } else if let Some(rest) = host.strip_prefix("*.").filter(|r| !r.contains('*')) {
                let rest = rest.to_ascii_lowercase();
                if !is_name(&rest) {
                    return Err(format!(
                        "{text:?}: after \"*.\" comes a host name, as \"*.internal:443\""
                    ));
                }
                Host::Wild(rest)
            } else if host.contains('*') {
                return Err(format!(
                    "{text:?}: * stands only for a whole first label, as \"*.internal:443\""
                ));
            } else {
                let name = host.trim_end_matches('.').to_ascii_lowercase();
                if !is_name(&name) {
                    return Err(format!(
                        "{text:?}: {host:?} is not a host name or an IP address"
                    ));
                }
                Host::Name(name)
            };
            (host, port)
        };
        let bad_port = || {
            if listen {
                format!("{text:?}: the port is not a number from 0 to 65535")
            } else {
                format!("{text:?}: the port is not a number from 1 to 65535")
            }
        };
        if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad_port());
        }
        let port: u16 = port.parse().map_err(|_| bad_port())?;
        if port == 0 && !listen {
            return Err(bad_port());
        }
        Ok(Peer { host, port })
    }

    /// Whether a listen or a connect on `host`:`port` is this peer's.
    fn matches(&self, host: &Target, port: u16) -> bool {
        self.port == port
            && match (&self.host, host) {
                (Host::Any, _) => true,
                (Host::Ip(a), Target::Ip(b)) => a == b,
                (Host::Name(a), Target::Name(b)) => a == b,
                (Host::Wild(suffix), Target::Name(b)) => b
                    .strip_suffix(suffix.as_str())
                    .and_then(|first| first.strip_suffix('.'))
                    .is_some_and(|first| !first.is_empty() && !first.contains('.')),
                _ => false,
            }
    }

    /// Whether every listen or connect `other` allows, this peer allows too.
    pub fn covers(&self, other: &Peer) -> bool {
        self.port == other.port
            && match (&self.host, &other.host) {
                (Host::Any, _) => true,
                (a, b) if a == b => true,
                (Host::Wild(_), Host::Name(n)) => self.matches(&Target::Name(n.clone()), self.port),
                _ => false,
            }
    }
}

impl fmt::Display for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.host {
            Host::Any => write!(f, ":{}", self.port),
            Host::Name(n) => write!(f, "{n}:{}", self.port),
            Host::Wild(s) => write!(f, "*.{s}:{}", self.port),
            Host::Ip(IpAddr::V6(a)) => write!(f, "[{a}]:{}", self.port),
            Host::Ip(a) => write!(f, "{a}:{}", self.port),
        }
    }
}

/// A program's `[net]`: the peers it may listen on and connect to. Or a
/// dependency's own lists (SPEC §13.2), when `module` names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Peers {
    pub listen: Vec<Peer>,
    pub connect: Vec<Peer>,
    /// The module these are the lists of; `None` for the program's.
    pub module: Option<String>,
}

/// The program's `[net]` and each listed module's own lists, as the host
/// holds a call to the lists of the code that made it ([`crate::owners`]).
pub type NetLimits = crate::owners::Limits<Peers>;

impl crate::owners::Owned for Peers {
    fn module(&self) -> Option<&str> {
        self.module.as_deref()
    }
}

/// The words of a list in an error: `"a:1", "b:2"`, or `none`.
fn shown_list(list: &[Peer]) -> String {
    if list.is_empty() {
        "none".to_string()
    } else {
        let l: Vec<String> = list.iter().map(|p| format!("\"{p}\"")).collect();
        l.join(", ")
    }
}

impl Peers {
    pub fn list(&self, dir: Direction) -> &[Peer] {
        match dir {
            Direction::Listen => &self.listen,
            Direction::Connect => &self.connect,
        }
    }

    /// Whether a connection to `host`:`port` may be made; the error says
    /// which key to add it under. `host` is as the program wrote it (an
    /// IPv6 address with or without its brackets).
    pub fn check_connect(&self, host: &str, port: u16) -> Result<(), String> {
        let target = Target::of(host);
        if self.connect.iter().any(|p| p.matches(&target, port)) {
            return Ok(());
        }
        let peer = shown(&target, port);
        Err(match &self.module {
            None => format!(
                "[net] in ayu.toml does not list {peer} to connect to: add \"{peer}\" to its connect list to allow it"
            ),
            Some(m) => format!(
                "{m} may not connect to {peer}: its connect in ayu.toml is ({}); add \"{peer}\" to the connect list of its entry (and of [net]) to allow it",
                shown_list(&self.connect)
            ),
        })
    }

    /// The error of a redirect (SPEC §13.6) to `host`:`port`, if it goes
    /// to a peer `connect` does not list.
    pub fn check_redirect(&self, host: &str, port: u16) -> Result<(), String> {
        let target = Target::of(host);
        if self.connect.iter().any(|p| p.matches(&target, port)) {
            return Ok(());
        }
        let peer = shown(&target, port);
        Err(match &self.module {
            None => format!(
                "is to {peer}, which [net] in ayu.toml does not list: add \"{peer}\" to its connect list to follow it"
            ),
            Some(m) => format!(
                "is to {peer}, where {m} may not connect: its connect in ayu.toml is ({}); add \"{peer}\" to the connect list of its entry (and of [net]) to follow it",
                shown_list(&self.connect)
            ),
        })
    }

    /// Whether the program may listen on `host`:`port`.
    pub fn check_listen(&self, host: &str, port: u16) -> Result<(), String> {
        let target = Target::of(host);
        if self.listen.iter().any(|p| p.matches(&target, port)) {
            return Ok(());
        }
        let peer = shown(&target, port);
        Err(match &self.module {
            None => format!(
                "[net] in ayu.toml does not list {peer} to listen on: add \"{peer}\" (or \":{port}\", every address) to its listen list to allow it"
            ),
            Some(m) => format!(
                "{m} may not listen on {peer}: its listen in ayu.toml is ({}); add \"{peer}\" (or \":{port}\", every address) to the listen list of its entry (and of [net]) to allow it",
                shown_list(&self.listen)
            ),
        })
    }

    /// The text of the module's [`SECTION`]: a line `listen <peer>` or
    /// `connect <peer>` for each.
    pub fn encode(&self) -> String {
        let mut out = String::new();
        for dir in [Direction::Listen, Direction::Connect] {
            for p in self.list(dir) {
                out += &format!("{} {p}\n", dir.key());
            }
        }
        out
    }

    /// Reads what [`Peers::encode`] wrote.
    pub fn decode(text: &str) -> Result<Peers, String> {
        let mut peers = Peers::default();
        for line in text.lines().filter(|l| !l.is_empty()) {
            decode_line(&mut peers, line)?;
        }
        Ok(peers)
    }
}

/// Reads one line of the section into `peers`.
fn decode_line(peers: &mut Peers, line: &str) -> Result<(), String> {
    let (key, peer) = line
        .split_once(' ')
        .ok_or_else(|| format!("{line:?} is not a peer"))?;
    match key {
        "listen" => peers.listen.push(Peer::parse(peer, Direction::Listen)?),
        "connect" => peers.connect.push(Peer::parse(peer, Direction::Connect)?),
        _ => {
            return Err(format!(
                "{key:?} is a kind of peer this runner does not know; a newer ayu built the program"
            ));
        }
    }
    Ok(())
}

/// The text of the module's [`SECTION`]: the program's lines
/// ([`Peers::encode`]), then for each module with lists of its own a line
/// `module <path>` and its lines. A runner from before modules had lists
/// of their own refuses a section with a `module` line.
pub fn encode_all(limits: &NetLimits) -> String {
    let mut out = limits.program.encode();
    for m in &limits.modules {
        out += &format!("module {}\n", m.module.as_deref().unwrap_or_default());
        out += &m.encode();
    }
    out
}

/// Reads what [`encode_all`] wrote, without the owners of the functions.
pub fn decode_all(text: &str) -> Result<NetLimits, String> {
    let mut program = Peers::default();
    let mut modules: Vec<Peers> = Vec::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        if let Some(path) = line.strip_prefix("module ") {
            if path.is_empty() || path.contains(' ') {
                return Err(format!("{path:?} is not a module"));
            }
            modules.push(Peers {
                module: Some(path.to_string()),
                ..Peers::default()
            });
            continue;
        }
        decode_line(modules.last_mut().unwrap_or(&mut program), line)?;
    }
    Ok(NetLimits {
        program: std::sync::Arc::new(program),
        modules: modules.into_iter().map(std::sync::Arc::new).collect(),
        owners: None,
    })
}

/// Each listed module's own lists, for a program with `[net]` (SPEC
/// §13.2): a module whose entry gives it `connect` or `listen` (and one
/// granted `Net`, whose `listen` is none unless its entry says), with a key
/// its entry leaves out being the program's.
pub fn of_modules(program: &Peers, deps: &[Dependency]) -> Vec<Peers> {
    deps.iter()
        .filter_map(|d| {
            let (listen, connect) = (d.peers(Direction::Listen), d.peers(Direction::Connect));
            if listen.is_none() && connect.is_none() {
                return None;
            }
            Some(Peers {
                listen: listen.unwrap_or_else(|| program.listen.clone()),
                connect: connect.unwrap_or_else(|| program.connect.clone()),
                module: Some(d.path.clone()),
            })
        })
        .collect()
}

/// A list of strings, `["a", "b"]`, as TOML writes it; `what` names it in
/// errors, and `example` is one for them (`["api.example.com:443"]`).
pub(crate) fn string_list(value: &str, what: &str, example: &str) -> Result<Vec<String>, String> {
    let not_list = || format!("{what} must be a list of strings, as {example}");
    let inner = value
        .trim()
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .ok_or_else(not_list)?;
    let mut out = Vec::new();
    let mut rest = inner.trim_start();
    while !rest.is_empty() {
        let after = rest.strip_prefix('"').ok_or_else(not_list)?;
        let end = after
            .find('"')
            .ok_or_else(|| format!("{what}: a string has no closing quote"))?;
        out.push(after[..end].to_string());
        rest = after[end + 1..].trim_start();
        match rest.strip_prefix(',') {
            Some(r) => rest = r.trim_start(),
            None if rest.is_empty() => {}
            None => return Err(format!("{what}: expected a comma between the strings")),
        }
    }
    Ok(out)
}

/// The peers of a list of strings, for `dir`.
pub fn parse_list(value: &str, dir: Direction, what: &str) -> Result<Vec<Peer>, String> {
    string_list(value, what, "[\"api.example.com:443\"]")?
        .iter()
        .map(|s| Peer::parse(s, dir).map_err(|e| format!("{what}: {e}")))
        .collect()
}

/// The lists of a table: for each, its line, its key and its value.
pub(crate) type Lists = Vec<(usize, &'static str, String)>;

/// The lists of the table `[name]` of an `ayu.toml`, if it has one: for
/// each, its line, which of `keys` it is, and its value as written (a list
/// may span lines). `[net]` and `[fs]` are read with it. A key not in
/// `keys`, a key given twice and a table given twice are errors.
pub(crate) fn table_lists<const N: usize>(
    toml: &str,
    name: &str,
    keys: [&'static str; N],
) -> Result<Option<Lists>, String> {
    // `listen` and `connect`; `setup`, `make` and `drop`.
    let named = match keys.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    };
    let mut found: Option<Lists> = None;
    let mut section = String::new();
    let mut lines = toml.lines().enumerate();
    while let Some((n, line)) = lines.next() {
        let line = crate::module::strip_comment(line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            if section == name {
                if found.is_some() {
                    return Err(format!("line {}: [{name}] is given twice", n + 1));
                }
                found = Some(Vec::new());
            }
            continue;
        }
        if section != name {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            let each: Vec<String> = keys.iter().map(|k| format!("`{k} = [...]`")).collect();
            return Err(format!("line {}: expected {}", n + 1, each.join(" or ")));
        };
        let key = key.trim();
        let Some(key) = keys.into_iter().find(|k| *k == key) else {
            return Err(format!("line {}: [{name}] has {named}, not {key:?}", n + 1));
        };
        // The list, up to its closing bracket.
        let mut value = value.trim().to_string();
        while value.starts_with('[') && !closed(&value) {
            let Some((_, more)) = lines.next() else {
                return Err(format!("line {}: the list of {key} is not closed", n + 1));
            };
            value.push(' ');
            value.push_str(crate::module::strip_comment(more));
        }
        let lists = found.as_mut().expect("in the table");
        if lists.iter().any(|(_, k, _)| *k == key) {
            return Err(format!("line {}: [{name}] gives {key} twice", n + 1));
        }
        lists.push((n + 1, key, value));
    }
    Ok(found)
}

/// The `[net]` of an `ayu.toml`, if it has one. A list may span lines.
pub fn read(toml: &str) -> Result<Option<Peers>, String> {
    let Some(lists) = table_lists(toml, "net", ["listen", "connect"])? else {
        return Ok(None);
    };
    let mut peers = Peers::default();
    for (line, key, value) in lists {
        let what = format!("line {line}: {key}");
        if key == "listen" {
            peers.listen = parse_list(&value, Direction::Listen, &what)?;
        } else {
            peers.connect = parse_list(&value, Direction::Connect, &what)?;
        }
    }
    Ok(Some(peers))
}

/// Whether a list's text has its closing bracket, outside its strings.
fn closed(value: &str) -> bool {
    let mut in_str = false;
    for c in value.chars() {
        match c {
            '"' => in_str = !in_str,
            ']' if !in_str => return true,
            _ => {}
        }
    }
    false
}

/// The `ayu.toml` of the project `program` (a file or a directory) belongs
/// to, if it has one.
pub(crate) fn manifest_of(program: &Path) -> Option<String> {
    let dir = if program.is_dir() {
        program
    } else {
        program.parent().unwrap_or(Path::new(""))
    };
    let root = crate::package::project_root(dir);
    std::fs::read_to_string(root.join("ayu.toml")).ok()
}

/// The `[net]` of the project `program` (a file or a directory) belongs to.
pub fn of_program(program: &Path) -> Result<Option<Peers>, String> {
    match manifest_of(program) {
        Some(toml) => read(&toml).map_err(|e| format!("ayu.toml: [net]: {e}")),
        None => Ok(None),
    }
}

/// Checks the peers each dependency's entry gives against the program's
/// `[net]` (SPEC §13.2): a dependency is given no peer the program is not.
/// At run time the host holds each call to the lists of the module whose
/// code made it ([`of_modules`], [`crate::owners`]).
pub fn check_dependencies(program: Option<&Peers>, deps: &[Dependency]) -> Result<(), String> {
    // Without `[net]` the program, and so each dependency, goes anywhere.
    let Some(program) = program else {
        return Ok(());
    };
    for d in deps {
        for dir in [Direction::Listen, Direction::Connect] {
            let Some(list) = d.peers(dir) else {
                continue;
            };
            if let Some(p) = list
                .iter()
                .find(|p| !program.list(dir).iter().any(|q| q.covers(p)))
            {
                return Err(format!(
                    "{} is given {} \"{p}\", which the program's [net] does not list under {}: add \"{p}\" to {} under [net], or take it out of the dependency's entry",
                    d.path,
                    dir.key(),
                    dir.key(),
                    dir.key()
                ));
            }
        }
    }
    Ok(())
}

/// `wasm` with the custom section `name` holding `text`, at its end.
pub(crate) fn embed_text(mut wasm: Vec<u8>, name: &str, text: &str) -> Vec<u8> {
    fn leb(mut n: usize, out: &mut Vec<u8>) {
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }
    // A custom section: id 0, its size, then its name and its contents.
    let mut body = Vec::new();
    leb(name.len(), &mut body);
    body.extend_from_slice(name.as_bytes());
    body.extend_from_slice(text.as_bytes());
    wasm.push(0);
    leb(body.len(), &mut wasm);
    wasm.extend_from_slice(&body);
    wasm
}

/// The text of the custom section `name` of `wasm`, if it has one; `Err`
/// if it is not text.
pub(crate) fn section_text(wasm: &[u8], name: &str) -> Result<Option<String>, ()> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::CustomSection(c)) = payload
            && c.name() == name
        {
            return std::str::from_utf8(c.data())
                .map(|t| Some(t.to_string()))
                .map_err(|_| ());
        }
    }
    Ok(None)
}

/// `wasm` with `peers` as its [`SECTION`], at its end.
pub fn embed(wasm: Vec<u8>, peers: &Peers) -> Vec<u8> {
    embed_text(wasm, SECTION, &peers.encode())
}

/// `wasm` with the program's lists and each module's own as its
/// [`SECTION`] ([`encode_all`]), at its end.
pub fn embed_all(wasm: Vec<u8>, limits: &NetLimits) -> Vec<u8> {
    embed_text(wasm, SECTION, &encode_all(limits))
}

/// The peers a module carries (see [`embed`]): `None` for a program
/// without `[net]`. A section that does not read is an error, not no
/// limits.
pub fn in_module(wasm: &[u8]) -> Result<Option<Peers>, String> {
    limits_in_module(wasm).map(|l| l.map(|l| (*l.program).clone()))
}

/// The program's peers and each module's own that a module carries (see
/// [`embed_all`]), with the owners of its functions ([`crate::owners`]):
/// `None` for a program without `[net]`. Lists of modules without the
/// owners of the functions are an error: the host could not tell whose
/// a call is.
pub fn limits_in_module(wasm: &[u8]) -> Result<Option<NetLimits>, String> {
    let what = "the program's [net] (its ayu:net section)";
    let mut limits = match section_text(wasm, SECTION) {
        Ok(None) => return Ok(None),
        Err(()) => return Err(format!("{what} is not text")),
        Ok(Some(text)) => decode_all(&text).map_err(|e| format!("{what}: {e}"))?,
    };
    if !limits.modules.is_empty() {
        let owners = crate::owners::Owners::in_module(wasm)?.ok_or_else(|| {
            format!(
                "{what} has modules' lists, and the module does not say which function is whose"
            )
        })?;
        limits.owners = Some(std::sync::Arc::new(owners));
    }
    Ok(Some(limits))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connect(list: &[&str]) -> Peers {
        Peers {
            listen: Vec::new(),
            connect: list
                .iter()
                .map(|s| Peer::parse(s, Direction::Connect).unwrap())
                .collect(),
            module: None,
        }
    }

    #[test]
    fn peers_need_ports_and_hosts_they_can_read() {
        let err = |s: &str, dir| Peer::parse(s, dir).unwrap_err();
        assert!(err("api.example.com", Direction::Connect).contains("has no port"));
        assert!(err(":443", Direction::Connect).contains("has no host"));
        assert!(err("a.b:0", Direction::Connect).contains("from 1 to 65535"));
        assert!(err("a.b:65536", Direction::Connect).contains("from 1 to 65535"));
        assert!(err("a.b:http", Direction::Connect).contains("from 1 to 65535"));
        assert!(err("::1:8080", Direction::Listen).contains("in brackets"));
        assert!(err("[::1]", Direction::Listen).contains("has no port"));
        assert!(err("[::g]:80", Direction::Listen).contains("not an IPv6 address"));
        assert!(err("a.*.b:443", Direction::Connect).contains("whole first label"));
        assert!(err("*:443", Direction::Connect).contains("whole first label"));
        assert!(err("*.:443", Direction::Connect).contains("after \"*.\""));
        assert!(err("a b:443", Direction::Connect).contains("not a host name"));
        assert!(err("10.0.0:443", Direction::Connect).contains("not a host name"));
        // Listening may leave the host out, and take a port the system chooses.
        assert_eq!(
            Peer::parse(":0", Direction::Listen).unwrap().to_string(),
            ":0"
        );
        assert_eq!(
            Peer::parse("[0:0::1]:8080", Direction::Listen)
                .unwrap()
                .to_string(),
            "[::1]:8080"
        );
        assert_eq!(
            Peer::parse("API.Example.COM.:443", Direction::Connect)
                .unwrap()
                .to_string(),
            "api.example.com:443"
        );
    }

    #[test]
    fn hosts_match_as_written_by_port_label_and_case() {
        let p = connect(&[
            "db.internal:5432",
            "*.svc.internal:443",
            "10.0.0.5:80",
            "[::1]:8080",
        ]);
        assert!(p.check_connect("db.internal", 5432).is_ok());
        assert!(p.check_connect("DB.Internal", 5432).is_ok());
        assert!(p.check_connect("db.internal.", 5432).is_ok());
        // The port is part of the peer.
        assert!(p.check_connect("db.internal", 5433).is_err());
        // `*` is exactly one label.
        assert!(p.check_connect("api.svc.internal", 443).is_ok());
        assert!(p.check_connect("a.b.svc.internal", 443).is_err());
        assert!(p.check_connect("svc.internal", 443).is_err());
        assert!(p.check_connect("xsvc.internal", 443).is_err());
        // Addresses match addresses, never names.
        assert!(p.check_connect("10.0.0.5", 80).is_ok());
        assert!(p.check_connect("::1", 8080).is_ok());
        assert!(p.check_connect("[::1]", 8080).is_ok());
        assert!(p.check_connect("0:0:0:0:0:0:0:1", 8080).is_ok());
        assert!(p.check_connect("127.0.0.1", 8080).is_err());
        assert!(p.check_connect("localhost", 8080).is_err());
        assert_eq!(
            p.check_connect("::2", 8080).unwrap_err(),
            "[net] in ayu.toml does not list [::2]:8080 to connect to: add \"[::2]:8080\" to its connect list to allow it"
        );
        // A wildcard stands for a label of a name, never part of an address.
        assert!(Peer::parse("*.0.0.1:80", Direction::Connect).is_err());
        let w = connect(&["*.local:80"]);
        assert!(w.check_connect("127.0.0.1", 80).is_err());
    }

    #[test]
    fn listen_with_or_without_an_address() {
        let p = Peers {
            listen: [":8080", "127.0.0.1:9000"]
                .iter()
                .map(|s| Peer::parse(s, Direction::Listen).unwrap())
                .collect(),
            connect: Vec::new(),
            module: None,
        };
        assert!(p.check_listen("0.0.0.0", 8080).is_ok());
        assert!(p.check_listen("::", 8080).is_ok());
        assert!(p.check_listen("127.0.0.1", 9000).is_ok());
        assert!(p.check_listen("0.0.0.0", 9000).is_err());
        assert!(p.check_listen("127.0.0.1", 0).is_err());
        assert_eq!(
            p.check_listen("0.0.0.0", 9000).unwrap_err(),
            "[net] in ayu.toml does not list 0.0.0.0:9000 to listen on: add \"0.0.0.0:9000\" (or \":9000\", every address) to its listen list to allow it"
        );
        // Nothing is connected to.
        assert!(p.check_connect("127.0.0.1", 8080).is_err());
    }

    #[test]
    fn net_tables_are_read_and_checked() {
        let toml = "[package]\nname = \"x\"\n\n[net]\nlisten = [\":8080\"] # the API\nconnect = [\n  \"db.internal:5432\", # the database\n  \"*.internal:443\",\n]\n\n[lint]\n";
        let p = read(toml).unwrap().unwrap();
        assert_eq!(p.listen.len(), 1);
        assert_eq!(
            p.connect.iter().map(Peer::to_string).collect::<Vec<_>>(),
            ["db.internal:5432", "*.internal:443"]
        );
        assert_eq!(Peers::decode(&p.encode()), Ok(p));
        assert_eq!(read("[package]\nname = \"x\"\n"), Ok(None));
        // A key left out is an empty list.
        let only = read("[net]\nconnect = [\"a.b:1\"]\n").unwrap().unwrap();
        assert!(only.listen.is_empty());
        let err = |t: &str| read(t).unwrap_err();
        assert!(
            err("[net]\nlisten = [\"8080\"]\n").contains("line 2: listen: \"8080\" has no port")
        );
        assert!(err("[net]\nconnect = \"a.b:1\"\n").contains("must be a list of strings"));
        assert!(err("[net]\nconnect = [a.b:1]\n").contains("must be a list of strings"));
        assert!(err("[net]\nconnect = [\"a:1\" \"b:2\"]\n").contains("comma"));
        assert!(err("[net]\nallow = []\n").contains("has listen and connect, not \"allow\""));
        assert!(err("[net]\nconnect = [\n\"a.b:1\",\n").contains("not closed"));
        assert!(err("[net]\nconnect = [\"a.b:1\"]\nconnect = [\"c.d:1\"]\n").contains("twice"));
        assert!(err("[net]\n[net]\n").contains("twice"));
        assert!(
            Peers::decode("bind :80\n")
                .unwrap_err()
                .contains("newer ayu")
        );
    }

    #[test]
    fn modules_carry_their_peers() {
        let wasm = wasm_encoder::Module::new().finish();
        assert_eq!(in_module(&wasm), Ok(None));
        let p = connect(&["api.example.com:443"]);
        let with = embed(wasm.clone(), &p);
        assert!(wasmparser::Validator::new().validate_all(&with).is_ok());
        assert_eq!(in_module(&with), Ok(Some(p)));
        // An empty [net] is a limit too: nothing may go out.
        assert_eq!(
            in_module(&embed(wasm, &Peers::default())),
            Ok(Some(Peers::default()))
        );
    }

    #[test]
    fn wider_peers_cover_narrower_ones() {
        let parse = |s: &str| Peer::parse(s, Direction::Connect).unwrap();
        assert!(parse("*.internal:443").covers(&parse("db.internal:443")));
        assert!(parse("*.internal:443").covers(&parse("*.internal:443")));
        assert!(!parse("db.internal:443").covers(&parse("*.internal:443")));
        assert!(!parse("*.internal:443").covers(&parse("db.internal:80")));
        let any = Peer::parse(":8080", Direction::Listen).unwrap();
        assert!(any.covers(&Peer::parse("127.0.0.1:8080", Direction::Listen).unwrap()));
    }

    #[test]
    fn modules_lists_travel_after_the_programs_and_name_the_module() {
        let program = connect(&["a.example:443", "b.example:443"]);
        let mut pay = Dependency::new(
            "github.com/example/pay",
            crate::module::Version(1, 0, 0),
            crate::effects::Effects::one(crate::effects::Effect::Net),
        );
        pay.connect = Some(vec![
            Peer::parse("a.example:443", Direction::Connect).unwrap(),
        ]);
        // A module granted `Net` without lists: its `listen` is none, its
        // `connect` the program's.
        let csv = Dependency::new(
            "github.com/example/csv",
            crate::module::Version(1, 0, 0),
            crate::effects::Effects::one(crate::effects::Effect::Net),
        );
        let pure = Dependency::new(
            "github.com/example/pure",
            crate::module::Version(1, 0, 0),
            crate::effects::Effects::NONE,
        );
        let modules = of_modules(&program, &[pay, csv, pure]);
        assert_eq!(modules.len(), 2);
        assert_eq!(modules[1].connect, program.connect);
        assert!(modules[1].listen.is_empty());
        let limits = NetLimits {
            program: std::sync::Arc::new(program.clone()),
            modules: modules.into_iter().map(std::sync::Arc::new).collect(),
            owners: None,
        };
        let text = encode_all(&limits);
        assert_eq!(
            text,
            "connect a.example:443\nconnect b.example:443\nmodule github.com/example/pay\nconnect a.example:443\nmodule github.com/example/csv\nconnect a.example:443\nconnect b.example:443\n"
        );
        let back = decode_all(&text).unwrap();
        assert_eq!(back.program, limits.program);
        assert_eq!(back.modules, limits.modules);
        // A runner from before refuses it.
        assert!(Peers::decode(&text).unwrap_err().contains("newer ayu"));
        // A module with modules' lists and no owners is refused.
        let wasm = embed_all(wasm_encoder::Module::new().finish(), &limits);
        assert!(
            limits_in_module(&wasm)
                .unwrap_err()
                .contains("which function is whose")
        );
        let wasm = embed_all(crate::owners::naming(&["main"]), &limits);
        let wasm = embed_text(wasm, crate::owners::SECTION, ". main\n");
        let read = limits_in_module(&wasm).unwrap().unwrap();
        assert!(read.per_module().is_some());
        assert_eq!(in_module(&wasm), Ok(Some(program)));
        let pay = read.of(Some("github.com/example/pay"));
        assert_eq!(
            pay.check_connect("b.example", 443).unwrap_err(),
            "github.com/example/pay may not connect to b.example:443: its connect in ayu.toml is (\"a.example:443\"); add \"b.example:443\" to the connect list of its entry (and of [net]) to allow it"
        );
        assert_eq!(
            pay.check_listen("0.0.0.0", 80).unwrap_err(),
            "github.com/example/pay may not listen on 0.0.0.0:80: its listen in ayu.toml is (none); add \"0.0.0.0:80\" (or \":80\", every address) to the listen list of its entry (and of [net]) to allow it"
        );
        // Another module's calls, and the program's, are held to the
        // program's lists.
        assert!(
            read.of(Some("github.com/other/x"))
                .check_connect("b.example", 443)
                .is_ok()
        );
        assert!(read.of(None).check_connect("b.example", 443).is_ok());
    }
}
