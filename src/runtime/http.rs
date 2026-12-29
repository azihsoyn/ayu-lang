//! The HTTP client (SPEC §13.6, "The client"): `ayu:net.http_send` and
//! `ayu:net.take`, beneath `std/http`'s `Client`.
//!
//! HTTP/1.1, written here rather than taken from a crate: what it needs is
//! small (one request on a connection of its own, a strict reading of the
//! response), and `ayu-runner`'s size counts (SPEC §12.9). An `https://`
//! URL is the same exchange inside TLS, with rustls ([`crate::tls`]): the
//! server's certificate is verified, always.
//!
//! The guest encodes a request as netstrings (`<length>:<bytes>`): the
//! method, the URL, the timeout, the largest body, the redirects to follow,
//! whether only public addresses may be reached, the authorities TLS trusts
//! instead of the public ones, the client's certificate and its key (PEM,
//! each empty if not given), the number of headers and each header's kind
//! (`h`, or `s` for a secret), name and value; the body is what follows. The host leaves the response the same way (the status,
//! the number of headers, each name and value, then the body), or an error:
//! its kind, a line break, and what happened. An error names the host at
//! most: never the URL, which may hold a token in its query, a header's
//! value or a body.
//!
//! One call is one recorded call (`http.send`, SPEC §12.8): what it asked,
//! with the values of secret headers left out, and the whole response. A
//! replay connects to nothing.
//!
//! A body in pieces (`send_fold`, `send_unfold`, `get_range`) has calls of
//! its own, at the end of this file: the connection is held between them,
//! and each piece is recorded beside the recording, by its content.

use super::Data;
use super::cancel::Interrupt;
use super::memory::{link_take, read_object};
use super::record::{blocking_call, left, value};
use crate::peers::Peers;
use crate::replay::{Arg, Asked, Outcome};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use wasmtime::{Caller, Linker};

/// The most bytes of a response's head (its status line and headers), and
/// of a chunked body's trailers.
pub const MAX_HEAD: usize = 64 * 1024;

/// What the client writes as its `User-Agent`, unless the request has one.
const USER_AGENT: &str = "ayu";

/// Headers the client writes itself, so that a request cannot carry another
/// request inside it, or say a length its body does not have.
const RESERVED: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "upgrade",
    "expect",
];

/// Headers that RFC 9110 (and RFC 6265 for `Cookie`, W3C Trace Context for
/// `traceparent`) give one value: a request that has one twice, from the
/// client's headers, its secret headers and the request's own together, is
/// refused, since servers and proxies differ on which of the two they read.
const SINGLE: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "content-type",
    "content-location",
    "user-agent",
    "traceparent",
    "date",
    "from",
    "referer",
    "origin",
    "max-forwards",
    "range",
    "if-range",
    "if-modified-since",
    "if-unmodified-since",
];

/// Headers whose values are never recorded, whoever set them.
const SENSITIVE: &[&str] = &["authorization", "proxy-authorization", "cookie"];

/// Links `ayu:net.http_send`, the calls of bodies in pieces, and
/// `ayu:net.take`.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    linker
        .func_wrap(
            "ayu:net",
            "http_send",
            |mut caller: Caller<'_, T>, request: i32| -> wasmtime::Result<i64> {
                let memory = caller.get_export("memory");
                let raw =
                    read_object(&mut caller, memory, request as u32 as i64, 8).unwrap_or_default();
                let decoded = Call::decode(&raw);
                // Under `ayu test` the network is not used: its time is
                // virtual, and its schedule the seed's (SPEC §8.5).
                let testing = super::sched::sched_of(&mut caller).is_some()
                    || caller.data_mut().host().virtual_clock.is_some();
                let interrupt = Interrupt::of(&mut caller);
                // The span open now is the client's span (`std/http`'s
                // `exchange`): the callee's spans are its children.
                let parent = caller
                    .data_mut()
                    .host()
                    .trace
                    .as_ref()
                    .and_then(|r| r.current_ids(0))
                    .map(|(trace, span)| format!("00-{trace}-{span}-01"));
                // Where the program may connect (SPEC §16): checked in the
                // call, so that a refusal is recorded as its answer, and a
                // replay gives it back without checking again.
                let peers = super::peers_for(&mut caller);
                let input = (decoded, interrupt, parent, testing, peers);
                let o = blocking_call(
                    &mut caller,
                    "http.send",
                    input,
                    |(call, ..)| match call {
                        Ok(call) => call.asked(),
                        Err(e) => Asked::new(&[Arg::Text(&e.text())]),
                    },
                    |(call, interrupt, parent, testing, peers)| {
                        let answer = match call {
                            Err(e) => Err(e.clone()),
                            Ok(_) if *testing => Err(Fail::Unsupported(
                                "ayu test makes no HTTP calls: its time and its schedule are the test's own (SPEC §8.5); test the code around the call, or record a run and replay it".to_string(),
                            )),
                            Ok(call) => call.send(interrupt, parent.as_deref(), peers.as_deref()),
                        };
                        match answer {
                            Ok(a) => left(Ok(a.encode())),
                            Err(e) => left(Err(e.text())),
                        }
                    },
                )?;
                if let Some(rec) = caller.data_mut().host().trace.as_mut() {
                    rec.annotate_client(client_note(&raw, &o));
                }
                caller.data_mut().host().pending = o.bytes;
                Ok(o.ret)
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    link_pieces(linker)?;
    link_take(linker, "ayu:net")
}

/// What a traced run says of a call's span (OpenTelemetry's HTTP client
/// conventions), from the request and the outcome: never the URL's path or
/// query, which may hold a token.
fn client_note(raw: &[u8], o: &Outcome) -> crate::trace::ClientNote {
    use crate::trace::Attr;
    let call = Call::decode(raw);
    let (method, url) = match &call {
        Ok(c) => (c.method.clone(), Some(&c.url)),
        Err(_) => ("_OTHER".to_string(), None),
    };
    use crate::semconv::Name;
    let mut attrs = vec![(Name::HttpRequestMethod, Attr::Str(method.clone()))];
    if let Some(url) = url {
        attrs.push((Name::ServerAddress, Attr::Str(url.host.clone())));
        attrs.push((Name::ServerPort, Attr::Int(i64::from(url.port))));
        attrs.push((Name::UrlScheme, Attr::Str(url.scheme().to_string())));
    }
    let mut error = None;
    if o.ret >= 0 {
        if let Some((status, _)) = netstring(&o.bytes, 0)
            && let Ok(code) = std::str::from_utf8(status).unwrap_or("").parse::<i64>()
        {
            attrs.push((Name::HttpResponseStatusCode, Attr::Int(code)));
            if code >= 400 {
                error = Some(code.to_string());
            }
        }
    } else {
        let kind = o.bytes.split(|b| *b == b'\n').next().unwrap_or_default();
        error = Some(String::from_utf8_lossy(kind).into_owned());
    }
    if let Some(e) = &error {
        attrs.push((Name::ErrorType, Attr::Str(e.clone())));
    }
    crate::trace::ClientNote {
        name: method,
        attrs,
        error,
    }
}

// ------------------------------------------------------------- errors

/// Why a call gave no response: `std/http`'s `ClientError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// The request is not one the client sends: a URL or a header.
    Invalid(String),
    /// What the client does not do: any call under `ayu test`.
    Unsupported(String),
    /// The host's name could not be resolved.
    Dns(String),
    /// No connection could be made: nothing was sent.
    Connect(String),
    /// No TLS connection could be made: the server's certificate was
    /// refused, or the handshake failed. Nothing was sent.
    Tls(String),
    /// The client's timeout passed.
    Timeout,
    /// The task was cancelled, or its deadline passed (SPEC §8.2).
    Cancelled,
    /// The response's head or body is larger than the client takes.
    TooLarge(String),
    /// The response is not HTTP/1.1 as RFC 9112 writes it.
    Protocol(String),
    /// A redirect that is not followed: too many, or from https to http.
    Redirect(String),
    /// The connection failed after the request began to be sent: the server
    /// may have acted on it.
    Io(String),
}

impl Fail {
    pub fn kind(&self) -> &'static str {
        match self {
            Fail::Invalid(_) => "invalid",
            Fail::Unsupported(_) => "unsupported",
            Fail::Dns(_) => "dns",
            Fail::Connect(_) => "connect",
            Fail::Tls(_) => "tls",
            Fail::Timeout => "timeout",
            Fail::Cancelled => "cancelled",
            Fail::TooLarge(_) => "too_large",
            Fail::Protocol(_) => "protocol",
            Fail::Redirect(_) => "redirect",
            Fail::Io(_) => "io",
        }
    }

    /// As the guest reads it: the kind, a line break, the message.
    pub fn text(&self) -> String {
        let message = match self {
            Fail::Invalid(m)
            | Fail::Unsupported(m)
            | Fail::Dns(m)
            | Fail::Connect(m)
            | Fail::Tls(m)
            | Fail::TooLarge(m)
            | Fail::Protocol(m)
            | Fail::Redirect(m)
            | Fail::Io(m) => m.as_str(),
            Fail::Timeout | Fail::Cancelled => "",
        };
        format!("{}\n{message}", self.kind())
    }
}

fn invalid(m: impl Into<String>) -> Fail {
    Fail::Invalid(m.into())
}

fn protocol(m: impl Into<String>) -> Fail {
    Fail::Protocol(m.into())
}

// ---------------------------------------------------------------- URLs

/// An `http://` or `https://` URL, read strictly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    /// `https://`: the exchange is inside TLS.
    pub tls: bool,
    /// As written, without the brackets of an IPv6 address.
    pub host: String,
    pub ipv6: bool,
    pub port: u16,
    /// The path and the query: what the request line names.
    pub target: String,
}

/// A URL as RFC 3986 writes one, `scheme://host[:port][/path][?query][#fragment]`,
/// read the way `std/url`'s `url.parse` reads it (SPEC §13.6), before the
/// client's own rules (`http` or `https`, no fragment) are applied.
/// `tests/url_agreement.rs` holds the two readers to one corpus.
struct Parts {
    /// In lower case.
    scheme: String,
    /// In lower case, without the brackets of an IPv6 address.
    host: String,
    ipv6: bool,
    /// The port, if the URL writes one.
    port: Option<u16>,
    /// The path and the query: what the request line names. `/` if the
    /// path is empty.
    target: String,
    /// Without its `#`.
    fragment: Option<String>,
}

/// Reads `s` into its parts, or says why it is not a URL. Nothing is
/// repaired, and the error does not show the URL (its query may hold a
/// token).
fn read(s: &str) -> Result<Parts, Fail> {
    if let Some(c) = s.chars().find(|c| !c.is_ascii_graphic()) {
        return Err(invalid(format!(
            "the URL has {}: percent-encode it",
            describe_char(c)
        )));
    }
    let Some((scheme, rest)) = s.split_once("://") else {
        return Err(invalid(
            "the URL is not absolute: write it as http://host/path",
        ));
    };
    let mut name = scheme.bytes();
    if !name.next().is_some_and(|b| b.is_ascii_alphabetic())
        || !name.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return Err(invalid(
            "the URL's scheme is not a name (a letter, then letters, digits, `+`, `-` or `.`)",
        ));
    }
    let (rest, fragment) = match rest.split_once('#') {
        Some((r, f)) => (r, Some(f)),
        None => (rest, None),
    };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, target) = rest.split_at(end);
    if authority.contains('@') {
        return Err(invalid(
            "the URL has credentials (user@host), which logs and recordings keep: give them with basic_auth or secret_header",
        ));
    }
    let (host, ipv6, port_text) = if let Some(inside) = authority.strip_prefix('[') {
        let Some((addr, after)) = inside.split_once(']') else {
            return Err(invalid("the URL's IPv6 address has no closing ]"));
        };
        if addr.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(invalid("the URL's IPv6 address does not read as one"));
        }
        let port = match after {
            "" => None,
            p => Some(
                p.strip_prefix(':')
                    .ok_or_else(|| invalid("the URL has something after its IPv6 address"))?,
            ),
        };
        (addr, true, port)
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h, false, Some(p)),
            None => (authority, false, None),
        }
    };
    if host.is_empty() {
        return Err(invalid("the URL has no host"));
    }
    // A name has letters, digits, `-` and `.` (RFC 1123), as std/url's
    // does: not the `_` and `~` RFC 3986 would allow.
    if !ipv6
        && !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
    {
        return Err(invalid(
            "the URL's host has a character a host name cannot have",
        ));
    }
    if !ipv6 {
        check_host_name(host)?;
    }
    let port = match port_text {
        None => None,
        Some(p) => {
            if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid("the URL's port is not a number from 1 to 65535"));
            }
            match p.parse::<u16>() {
                Ok(n) if n > 0 => Some(n),
                _ => return Err(invalid("the URL's port is not a number from 1 to 65535")),
            }
        }
    };
    let target = if target.starts_with('?') || target.is_empty() {
        format!("/{target}")
    } else {
        target.to_string()
    };
    check_target(&target)?;
    if let Some(f) = fragment {
        check_target(f)?;
    }
    Ok(Parts {
        scheme: scheme.to_ascii_lowercase(),
        host: host.to_ascii_lowercase(),
        ipv6,
        port,
        target,
        fragment: fragment.map(str::to_string),
    })
}

/// The two rules a host name keeps beyond its characters, as std/url's
/// does (SPEC §13.6): no empty label (`a.`, `.a`, `a..b`), and a host whose
/// last label is all digits or starts with `0x` is an IPv4 address written
/// as a strict dotted quad, or refused. `127.1`, `2130706433`, `0x7f.1` and
/// `0177.0.0.1` are each read as 127.0.0.1 by some resolvers and not by
/// others, so a check of the text could pass what the call reaches.
fn check_host_name(host: &str) -> Result<(), Fail> {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.iter().any(|l| l.is_empty()) {
        return Err(invalid(
            "the URL's host has an empty label (a leading, trailing or doubled `.`)",
        ));
    }
    let last = labels[labels.len() - 1];
    let numeric = last.bytes().all(|b| b.is_ascii_digit())
        || last.starts_with("0x")
        || last.starts_with("0X");
    if numeric && !is_dotted_quad(&labels) {
        return Err(invalid(
            "the URL's host is a number but not an IPv4 address written as four decimal parts (a.b.c.d)",
        ));
    }
    Ok(())
}

/// Whether `parts` are four numbers from 0 to 255, each of one to three
/// decimal digits and no leading zero (but `0` itself).
fn is_dotted_quad(parts: &[&str]) -> bool {
    parts.len() == 4
        && parts.iter().all(|p| {
            (1..=3).contains(&p.len())
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
                && p.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

impl Url {
    /// Reads `s`, which must be an absolute `http://` or `https://` URL: a host, an
    /// optional port, and a path and query in which every character that
    /// RFC 3986 does not allow there is percent-encoded ([`read`]), and no
    /// fragment, which is never sent. Nothing is repaired: what does not
    /// read so is an error, which does not show the URL (its query may hold
    /// a token).
    pub fn parse(s: &str) -> Result<Url, Fail> {
        Url::of(read(s)?)
    }

    /// The URL the client calls, of what [`read`] made of one: its own
    /// rules, after the reading `std/url` shares.
    fn of(parts: Parts) -> Result<Url, Fail> {
        let tls = match parts.scheme.as_str() {
            "https" => true,
            "http" => false,
            _ => return Err(invalid("the URL's scheme is not http or https")),
        };
        if parts.fragment.is_some() {
            return Err(invalid(
                "the URL has a fragment (#...), which is never sent: leave it out",
            ));
        }
        Ok(Url {
            tls,
            host: parts.host,
            ipv6: parts.ipv6,
            port: parts.port.unwrap_or(default_port(tls)),
            target: parts.target,
        })
    }

    /// The `Host` header: the host, and the port unless it is the scheme's
    /// (80, or 443 for https).
    fn authority(&self) -> String {
        let host = if self.ipv6 {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == default_port(self.tls) {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// Where a redirect's `Location` points from here (RFC 3986, 5.2):
    /// an absolute URL, `//host/path`, `/path`, `?query` or a relative path.
    fn resolve(&self, location: &str) -> Result<Url, Fail> {
        let location = location.split('#').next().unwrap_or_default();
        let has_scheme = location
            .find(':')
            .is_some_and(|i| i > 0 && !location[..i].contains(['/', '?']));
        let absolute = if has_scheme {
            location.to_string()
        } else if location.starts_with("//") {
            format!("{}:{location}", self.scheme())
        } else {
            let (path, query) = match self.target.split_once('?') {
                Some((p, q)) => (p, Some(q)),
                None => (self.target.as_str(), None),
            };
            let target = if location.is_empty() {
                match query {
                    Some(q) => format!("{path}?{q}"),
                    None => path.to_string(),
                }
            } else if location.starts_with('?') {
                format!("{path}{location}")
            } else {
                let (lpath, lquery) = match location.split_once('?') {
                    Some((p, q)) => (p, Some(q)),
                    None => (location, None),
                };
                let merged = if lpath.starts_with('/') {
                    lpath.to_string()
                } else {
                    let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
                    format!("{dir}{lpath}")
                };
                let mut t = remove_dot_segments(&merged);
                if let Some(q) = lquery {
                    t.push('?');
                    t.push_str(q);
                }
                t
            };
            format!("{}://{}{target}", self.scheme(), self.authority())
        };
        Url::parse(&absolute)
    }

    /// Whether `other` is another origin (scheme, host and port): then what
    /// proves who the program is does not go there.
    fn same_origin(&self, other: &Url) -> bool {
        self.tls == other.tls && self.host == other.host && self.port == other.port
    }

    fn scheme(&self) -> &'static str {
        if self.tls { "https" } else { "http" }
    }

    /// The whole URL, as a recording keeps it.
    fn full(&self) -> String {
        format!("{}://{}{}", self.scheme(), self.authority(), self.target)
    }
}

/// What the client's reader makes of a URL, in the terms `std/url`'s
/// `url.parse` gives (SPEC §13.6): for `tests/url_agreement.rs`, which holds
/// the two readers to one corpus.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlParts {
    /// In lower case.
    pub scheme: String,
    /// In lower case; an IPv6 address in its brackets.
    pub host: String,
    /// The port the URL writes, if it writes one.
    pub port: Option<u16>,
    /// The path (`/` if it is empty) and the query, as the request line
    /// names them.
    pub target: String,
    /// Without its `#`.
    pub fragment: Option<String>,
    /// Whether the client calls the URL, after its own rules (`http` or
    /// `https`, no fragment): `Err` says why not.
    pub called: Result<(), String>,
}

/// Reads `s` as the client does before a call; the error is the client's
/// message. Public (as `ayu::runtime::read_url`) for
/// `tests/url_agreement.rs` only.
#[doc(hidden)]
pub fn read_url(s: &str) -> Result<UrlParts, String> {
    let message = |f: Fail| f.text().replace('\n', ": ");
    let parts = read(s).map_err(message)?;
    let host = if parts.ipv6 {
        format!("[{}]", parts.host)
    } else {
        parts.host.clone()
    };
    let (scheme, port, target, fragment) = (
        parts.scheme.clone(),
        parts.port,
        parts.target.clone(),
        parts.fragment.clone(),
    );
    Ok(UrlParts {
        scheme,
        host,
        port,
        target,
        fragment,
        called: Url::of(parts).map(|_| ()).map_err(message),
    })
}

fn default_port(tls: bool) -> u16 {
    if tls { 443 } else { 80 }
}

fn describe_char(c: char) -> String {
    if c == ' ' {
        "a space".to_string()
    } else if c.is_control() {
        format!("a control character (U+{:04X})", c as u32)
    } else {
        format!("a character that is not ASCII (U+{:04X})", c as u32)
    }
}

/// Checks a path and query: RFC 3986's characters, `%` before two hex
/// digits.
fn check_target(target: &str) -> Result<(), Fail> {
    let b = target.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'%' {
            if i + 2 >= b.len() || !(b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit()) {
                return Err(invalid(
                    "the URL has a % that is not followed by two hex digits",
                ));
            }
            i += 3;
            continue;
        }
        let allowed = c.is_ascii_alphanumeric()
            || matches!(
                c,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
                    | b'/'
                    | b'?'
            );
        if !allowed {
            return Err(invalid(format!(
                "the URL has `{}` where it must be percent-encoded",
                c as char
            )));
        }
        i += 1;
    }
    Ok(())
}

/// RFC 3986, 5.2.4.
fn remove_dot_segments(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').collect();
    for (i, seg) in segments.iter().enumerate() {
        let last = i + 1 == segments.len();
        match *seg {
            "." => {
                if last {
                    out.push("");
                }
            }
            ".." => {
                if out.len() > 1 {
                    out.pop();
                }
                if last {
                    out.push("");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    if joined.starts_with('/') {
        joined
    } else {
        format!("/{joined}")
    }
}

// --------------------------------------------------------- the request

#[derive(Debug, Clone, PartialEq, Eq)]
struct Header {
    name: String,
    value: String,
    secret: bool,
}

impl Header {
    /// Whether its value is left out of recordings, and does not follow a
    /// redirect to another origin.
    fn sensitive(&self) -> bool {
        self.secret || SENSITIVE.contains(&self.name.to_ascii_lowercase().as_str())
    }
}

/// A request as the guest encoded it, checked.
#[derive(Debug, Clone)]
pub struct Call {
    method: String,
    url: Url,
    timeout: Duration,
    max_body: usize,
    redirects: u32,
    public_only: bool,
    /// PEM: the authorities trusted instead of the public ones, the client's
    /// certificate and its key; each empty if not given.
    trust: String,
    /// Whether `client_cert` was given (an empty certificate is then an
    /// error, not none).
    client: bool,
    cert: String,
    key: String,
    /// Whether the connection is kept for the next call to the same place
    /// (see [`Pool`]).
    keep_alive: bool,
    headers: Vec<Header>,
    body: Vec<u8>,
}

/// The netstring at `at`: its bytes and where the next one starts.
fn netstring(b: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let colon = at + b.get(at..)?.iter().position(|c| *c == b':')?;
    let n: usize = std::str::from_utf8(&b[at..colon]).ok()?.parse().ok()?;
    let start = colon + 1;
    Some((b.get(start..start + n)?, start + n))
}

impl Call {
    pub fn decode(b: &[u8]) -> Result<Call, Fail> {
        let broken = || invalid("the request could not be read (a bug in std/http)");
        let mut at = 0;
        let next = |at: &mut usize| -> Result<String, Fail> {
            let (s, n) = netstring(b, *at).ok_or_else(broken)?;
            *at = n;
            String::from_utf8(s.to_vec()).map_err(|_| broken())
        };
        let method = next(&mut at)?;
        let url = next(&mut at)?;
        let number = |s: String| s.parse::<u64>().map_err(|_| broken());
        let timeout = number(next(&mut at)?)?;
        let max_body = number(next(&mut at)?)?;
        let redirects = number(next(&mut at)?)?;
        let public_only = next(&mut at)? == "1";
        let trust = next(&mut at)?;
        let client = next(&mut at)? == "1";
        let cert = next(&mut at)?;
        let key = next(&mut at)?;
        let keep_alive = next(&mut at)? == "1";
        let count = number(next(&mut at)?)?;
        let mut headers = Vec::new();
        for _ in 0..count {
            let kind = next(&mut at)?;
            let name = next(&mut at)?;
            let value = next(&mut at)?;
            headers.push(Header {
                name,
                value,
                secret: kind == "s",
            });
        }
        let body = b[at.min(b.len())..].to_vec();
        if !is_token(method.as_bytes()) {
            return Err(invalid("the method is not a word (a token of RFC 9110)"));
        }
        let url = Url::parse(&url)?;
        for h in &headers {
            if !is_token(h.name.as_bytes()) {
                return Err(invalid(
                    "a header's name is not a word (a token of RFC 9110)",
                ));
            }
            if RESERVED.contains(&h.name.to_ascii_lowercase().as_str()) {
                return Err(invalid(format!(
                    "the client writes the header {} itself",
                    h.name
                )));
            }
            if h.value
                .bytes()
                .any(|c| (c < 0x20 && c != b'\t') || c == 0x7f)
            {
                return Err(invalid(format!(
                    "the value of the header {} has a line break or another control character",
                    h.name
                )));
            }
            if h.value.starts_with([' ', '\t']) || h.value.ends_with([' ', '\t']) {
                return Err(invalid(format!(
                    "the value of the header {} begins or ends with a space",
                    h.name
                )));
            }
        }
        for (i, h) in headers.iter().enumerate() {
            let name = h.name.to_ascii_lowercase();
            if SINGLE.contains(&name.as_str())
                && headers[..i]
                    .iter()
                    .any(|o| o.name.eq_ignore_ascii_case(&name))
            {
                return Err(invalid(format!(
                    "the header {} is given twice, and HTTP gives it one value",
                    h.name
                )));
            }
        }
        Ok(Call {
            method,
            url,
            timeout: Duration::from_millis(timeout.max(1)),
            max_body: max_body as usize,
            redirects: redirects as u32,
            public_only,
            trust,
            client,
            cert,
            key,
            keep_alive,
            headers,
            body,
        })
    }

    /// What a recording keeps of the call: everything it asked, with the
    /// values of sensitive headers as `***`, the certificates by their hash
    /// (they are public, and long), and never the client's key.
    fn asked(&self) -> Asked {
        self.asked_with(&[])
    }

    /// The same, with `more` after what the request asked.
    fn asked_with(&self, more: &[Arg]) -> Asked {
        let headers: Vec<String> = self
            .headers
            .iter()
            .map(|h| {
                let value = if h.sensitive() { "***" } else { &h.value };
                format!("{}: {value}", h.name)
            })
            .collect();
        let mut settings = format!(
            "timeout_ms={} max_body={} redirects={} public_only={}",
            self.timeout.as_millis(),
            self.max_body,
            self.redirects,
            self.public_only
        );
        if !self.trust.is_empty() {
            settings.push_str(&format!(" trust={}", crate::tls::short_hash(&self.trust)));
        }
        if self.client {
            settings.push_str(&format!(
                " client_cert={}",
                crate::tls::short_hash(&self.cert)
            ));
        }
        let url = self.url.full();
        let headers = headers.join("\n");
        let mut args = vec![
            Arg::Text(&self.method),
            Arg::Text(&url),
            Arg::Text(&headers),
            Arg::Text(&settings),
        ];
        args.extend_from_slice(more);
        Asked::new(&args).wrote(&self.body)
    }

    /// Sends the request, following redirects as the client says. With
    /// `[net]` (`peers`), a URL whose host and port it does not list is
    /// refused before anything is resolved or sent, and so is a redirect to
    /// one.
    fn send(
        &self,
        interrupt: &Interrupt,
        traceparent: Option<&str>,
        peers: Option<&Peers>,
    ) -> Result<Answer, Fail> {
        let (status, headers, body) = self.follow(
            interrupt,
            traceparent,
            peers,
            &[],
            self.keep_alive,
            |mut io, method, status, headers, host| {
                let body = read_body(
                    &mut io,
                    status,
                    headers,
                    method == "HEAD",
                    self.max_body,
                    host,
                )?;
                io.release(headers);
                Ok(body)
            },
        )?;
        Ok(Answer {
            status,
            headers,
            body,
        })
    }

    /// The call's deadline: its timeout from now. (A timeout too large to
    /// add is a year: the host does not trust the guest's contract to have
    /// kept it small.)
    fn deadline(&self) -> Instant {
        let now = Instant::now();
        now.checked_add(self.timeout)
            .unwrap_or(now + Duration::from_secs(365 * 24 * 3600))
    }

    /// Sends the request with `extra` headers, following redirects as the
    /// client says, and reads the last response's head: its status and
    /// headers, and what `read` makes of the rest of the connection.
    fn follow<R>(
        &self,
        interrupt: &Interrupt,
        traceparent: Option<&str>,
        peers: Option<&Peers>,
        extra: &[Header],
        keep: bool,
        mut read: impl FnMut(Io<'_>, &str, u16, &[(String, String)], &str) -> Result<R, Fail>,
    ) -> Result<(u16, Headers, R), Fail> {
        if let Some(peers) = peers {
            peers
                .check_connect(&self.url.host, self.url.port)
                .map_err(Fail::Connect)?;
        }
        let deadline = self.deadline();
        let mut url = self.url.clone();
        let mut method = self.method.clone();
        let mut headers = self.headers.clone();
        headers.extend_from_slice(extra);
        let mut body = self.body.clone();
        let mut hop = 0;
        loop {
            let mut io = self.start(
                &url,
                &method,
                &headers,
                Outgoing::Whole(&body),
                deadline,
                interrupt,
                traceparent,
                if keep { Keep::Reuse } else { Keep::No },
            )?;
            let (status, got) = match read_head(&mut io, &url.host) {
                // A kept connection the server closed while it was idle
                // (its own time-out, a restart): nothing of a response
                // came. A request that may be sent twice is sent again, on
                // a new connection, once, as Go's client does.
                Err(Fail::Io(_)) if io.reused && !io.got && idempotent(&method) => {
                    io = self.start(
                        &url,
                        &method,
                        &headers,
                        Outgoing::Whole(&body),
                        deadline,
                        interrupt,
                        traceparent,
                        Keep::New,
                    )?;
                    read_head(&mut io, &url.host)?
                }
                r => r?,
            };
            let redirect = matches!(status, 301 | 302 | 303 | 307 | 308);
            let locations: Vec<&String> = got
                .iter()
                .filter(|(n, _)| n.eq_ignore_ascii_case("location"))
                .map(|(_, v)| v)
                .collect();
            if self.redirects == 0 || !redirect || locations.is_empty() {
                let r = read(io, &method, status, &got, &url.host)?;
                return Ok((status, got, r));
            }
            let location = match locations.as_slice() {
                [one] => one.as_str(),
                _ => {
                    return Err(Fail::Redirect(format!(
                        "a {status} from {} has more than one Location",
                        url.host
                    )));
                }
            };
            if hop == self.redirects {
                return Err(Fail::Redirect(format!(
                    "more than {} redirect(s), the last from {}",
                    self.redirects, url.host
                )));
            }
            hop += 1;
            let next = match url.resolve(location) {
                Ok(next) => next,
                Err(_) => {
                    return Err(Fail::Redirect(format!(
                        "a {status} from {} has a Location that is not an http:// or https:// URL",
                        url.host
                    )));
                }
            };
            if let Some(peers) = peers {
                peers
                    .check_redirect(&next.host, next.port)
                    .map_err(|e| Fail::Redirect(format!("a {status} from {} {e}", url.host)))?;
            }
            // What was asked inside TLS is not sent on in the clear.
            if url.tls && !next.tls {
                return Err(Fail::Redirect(format!(
                    "a {status} from {} is to an http:// URL, and the client does not follow https to http",
                    url.host
                )));
            }
            if !url.same_origin(&next) {
                headers.retain(|h| !h.sensitive());
            }
            // A 303 is fetched with GET, and a 301 or 302 after a POST too,
            // as browsers do; a 307 or 308 repeats the request as it was.
            if (status == 303 && method != "HEAD")
                || (matches!(status, 301 | 302) && method == "POST")
            {
                method = "GET".to_string();
                body.clear();
                headers.retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
            }
            url = next;
        }
    }

    /// Connects for one request, and sends its head, and its body if it is
    /// whole: the connection, for the response to be read from it.
    #[allow(clippy::too_many_arguments)]
    fn start<'a>(
        &self,
        url: &Url,
        method: &str,
        headers: &[Header],
        body: Outgoing<'_>,
        deadline: Instant,
        interrupt: &'a Interrupt,
        traceparent: Option<&str>,
        keep: Keep,
    ) -> Result<Io<'a>, Fail> {
        let head = self.head(url, method, headers, body, traceparent, keep);
        let mut out = head.into_bytes();
        if let Outgoing::Whole(body) = body {
            out.extend_from_slice(body);
        }
        let key = (keep != Keep::No).then(|| self.pool_key(url));
        if keep == Keep::Reuse
            && let Some(key) = &key
            && let Some(idle) = Pool::take(key)
        {
            let mut io = Io {
                stream: idle.stream,
                tls: idle.tls,
                deadline,
                interrupt,
                buf: Vec::new(),
                pos: 0,
                eof: false,
                unclean: false,
                reused: true,
                got: false,
                http10: false,
                key: Some(key.clone()),
            };
            match io.write_all(&out, &url.host) {
                Ok(()) => return Ok(io),
                // Closed while it was idle: a request that may be sent
                // twice goes on a new connection.
                Err(Fail::Io(_)) if idempotent(method) => {}
                Err(e) => return Err(e),
            }
        }
        let stream = connect(url, self.public_only, deadline, interrupt)?;
        let tls = if url.tls {
            let settings = crate::tls::Settings {
                trust: &self.trust,
                client: self
                    .client
                    .then_some((self.cert.as_str(), self.key.as_str())),
            };
            let config =
                crate::tls::config(settings, crate::tls::Alpn::Http1).map_err(Fail::Invalid)?;
            let name = crate::tls::server_name(&url.host).map_err(Fail::Invalid)?;
            let conn = rustls::ClientConnection::new(config, name)
                .map_err(|e| Fail::Tls(crate::tls::describe(&e, &url.host)))?;
            Some(Box::new(conn))
        } else {
            None
        };
        let mut io = Io {
            stream,
            tls,
            deadline,
            interrupt,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            unclean: false,
            reused: false,
            got: false,
            http10: false,
            key,
        };
        if io.tls.is_some() {
            io.handshake(&url.host)?;
        }
        io.write_all(&out, &url.host)?;
        Ok(io)
    }

    /// The request's head: its line, `Host`, the headers, and how its body
    /// and the connection end.
    fn head(
        &self,
        url: &Url,
        method: &str,
        headers: &[Header],
        body: Outgoing<'_>,
        traceparent: Option<&str>,
        keep: Keep,
    ) -> String {
        let mut head = format!(
            "{method} {} HTTP/1.1\r\nHost: {}\r\n",
            url.target,
            url.authority()
        );
        let has = |name: &str| headers.iter().any(|h| h.name.eq_ignore_ascii_case(name));
        if !has("user-agent") {
            head.push_str(&format!("User-Agent: {USER_AGENT}\r\n"));
        }
        for h in headers {
            head.push_str(&format!("{}: {}\r\n", h.name, h.value));
        }
        if let Some(tp) = traceparent
            && !has("traceparent")
        {
            head.push_str(&format!("traceparent: {tp}\r\n"));
        }
        match body {
            Outgoing::Whole(body) => {
                if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
                    head.push_str(&format!("Content-Length: {}\r\n", body.len()));
                }
            }
            Outgoing::Chunked => head.push_str("Transfer-Encoding: chunked\r\n"),
        }
        // HTTP/1.1 keeps a connection unless one side says `close`.
        if keep == Keep::No {
            head.push_str("Connection: close\r\n");
        }
        head.push_str("\r\n");
        head
    }

    /// Which kept connections this call may use: those to the same place,
    /// made with the same settings.
    fn pool_key(&self, url: &Url) -> PoolKey {
        PoolKey {
            tls: url.tls,
            host: url.host.clone(),
            port: url.port,
            public_only: self.public_only,
            trust: self.trust.clone(),
            client: self.client,
            cert: self.cert.clone(),
            key: self.key.clone(),
        }
    }
}

/// Whether a request's connection is kept for the next one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// Closed after the response (`Connection: close`).
    No,
    /// Kept, and a kept one is used if there is one.
    Reuse,
    /// Kept, on a new connection: the second try of a request whose kept
    /// connection had been closed.
    New,
}

/// Whether a request may be sent twice with no more effect than once (RFC
/// 9110 §9.2.2), and so again when a kept connection turns out closed.
fn idempotent(method: &str) -> bool {
    matches!(
        method,
        "GET" | "HEAD" | "PUT" | "DELETE" | "OPTIONS" | "TRACE"
    )
}

// ------------------------------------------------ connections kept alive
//
// A connection whose response was read to its end is kept, idle, for the
// next call to the same place with the same settings (SPEC §13.6, "The
// client"): the next call saves the connecting and the TLS handshake.
//
// What other clients ran into, and what is done here:
// - Go keeps 2 idle connections a host by default, so a program that calls
//   one service from many tasks opens and closes connections all the time.
//   Here: [`PER_PLACE`].
// - A server closes a connection it kept as the client sends on it (Node's
//   ECONNRESET, Go's "server closed idle connection"). Here: a connection
//   is looked at before it is used ([`Idle::open`]); it is dropped a second
//   before the server said it would close it (`Keep-Alive: timeout`), and
//   after [`IDLE`] at most; and a request that may be sent twice is sent
//   again once, on a new connection, if no byte of a response came.
// - A response left half read, or with bytes after its end, poisons the
//   next request on the connection (request smuggling's other side). Here:
//   only a connection read exactly to the response's end is kept.
// - A connection made for one identity used for another. Here: the place
//   is the scheme, host and port, with what the call trusts, the
//   certificate it shows and `public_only`.

/// How long a connection is kept idle, at most (Go's and reqwest's 90 s).
const IDLE: Duration = Duration::from_secs(90);
/// How many idle connections are kept to one place, and to all.
const PER_PLACE: usize = 100;
const IN_ALL: usize = 1024;

#[derive(Clone, PartialEq, Eq, Hash)]
struct PoolKey {
    tls: bool,
    host: String,
    port: u16,
    public_only: bool,
    trust: String,
    client: bool,
    cert: String,
    key: String,
}

struct Idle {
    stream: TcpStream,
    tls: Option<Box<rustls::ClientConnection>>,
    until: Instant,
}

impl Idle {
    /// Whether the server has neither closed the connection nor sent
    /// anything on it while it was idle, looked at without waiting.
    fn open(&mut self) -> bool {
        use std::io::ErrorKind;
        if self.stream.set_nonblocking(true).is_err() {
            return false;
        }
        let open = match self.tls.as_deref_mut() {
            None => {
                let mut byte = [0u8; 1];
                matches!(self.stream.peek(&mut byte), Err(e) if e.kind() == ErrorKind::WouldBlock)
            }
            // TLS may have sent what is not the response's (a session
            // ticket): it is read, and the connection is open if that was
            // all.
            Some(tls) => loop {
                match tls.read_tls(&mut self.stream) {
                    Ok(0) => break false,
                    Ok(_) => match tls.process_new_packets() {
                        Ok(state)
                            if !state.peer_has_closed() && state.plaintext_bytes_to_read() == 0 => {
                        }
                        _ => break false,
                    },
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break true,
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break false,
                }
            },
        };
        open && self.stream.set_nonblocking(false).is_ok()
    }
}

/// The idle connections, by place; the last one kept is the first used.
#[derive(Default)]
struct Pool {
    idle: HashMap<PoolKey, Vec<Idle>>,
}

static POOL: LazyLock<Mutex<Pool>> = LazyLock::new(Mutex::default);

impl Pool {
    /// Drops the connections kept too long.
    fn prune(&mut self, now: Instant) {
        self.idle.retain(|_, list| {
            list.retain(|c| c.until > now);
            !list.is_empty()
        });
    }

    /// An idle connection to `key` that is still open.
    fn take(key: &PoolKey) -> Option<Idle> {
        loop {
            let mut idle = {
                let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
                pool.prune(Instant::now());
                let list = pool.idle.get_mut(key)?;
                let idle = list.pop()?;
                if list.is_empty() {
                    pool.idle.remove(key);
                }
                idle
            };
            if idle.open() {
                return Some(idle);
            }
        }
    }

    fn put(key: PoolKey, idle: Idle) {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        pool.prune(Instant::now());
        let all: usize = pool.idle.values().map(Vec::len).sum();
        let list = pool.idle.entry(key).or_default();
        if all < IN_ALL && list.len() < PER_PLACE {
            list.push(idle);
        }
    }
}

/// How long the server keeps an idle connection, from `Keep-Alive:
/// timeout=5, max=100`.
fn keep_alive_timeout(headers: &[(String, String)]) -> Option<Duration> {
    values(headers, "keep-alive")
        .iter()
        .flat_map(|v| v.split(','))
        .find_map(|part| {
            let (name, value) = part.split_once('=')?;
            name.trim()
                .eq_ignore_ascii_case("timeout")
                .then(|| value.trim().parse::<u64>().ok())?
        })
        .map(Duration::from_secs)
}

/// A response's headers, in the order they came.
type Headers = Vec<(String, String)>;

/// A request's body as it is sent: whole, with its length, or in chunks
/// that follow the head (`send_unfold`).
#[derive(Clone, Copy)]
enum Outgoing<'b> {
    Whole(&'b [u8]),
    Chunked,
}

fn is_token(b: &[u8]) -> bool {
    !b.is_empty()
        && b.iter().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

// ------------------------------------------------------- the connection

/// Whether an address is one anybody on the internet could reach, for
/// `public_only` (SPEC §13.6, "The client"): not this machine, a private
/// network, a link-local address (where clouds keep instance metadata), or
/// a range set aside for something else.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [x, y, ..] = a.octets();
            !(a.is_unspecified()
                || a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_broadcast()
                || a.is_multicast()
                || a.is_documentation()
                || x == 0
                || (x == 100 && (64..128).contains(&y))
                || (x == 192 && y == 0 && a.octets()[2] == 0)
                || (x == 198 && (y == 18 || y == 19))
                || x >= 240)
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let s = a.segments();
            !(a.is_unspecified()
                || a.is_loopback()
                || a.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                // NAT64: 64:ff9b::/96 (RFC 6052) and the local-use
                // 64:ff9b:1::/48 (RFC 8215), both inside 64:ff9b::/32.
                || (s[0] == 0x0064 && s[1] == 0xff9b)
                // Teredo, 2001::/32, which carries an IPv4 address inside.
                || (s[0] == 0x2001 && s[1] == 0x0000)
                || s[0] == 0x2002
                || (s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0))
        }
    }
}

/// Resolves the host and connects, on a thread of its own, so that the
/// wait ends at the deadline or when the task is cancelled, whatever the
/// system's resolver does.
fn connect(
    url: &Url,
    public_only: bool,
    deadline: Instant,
    interrupt: &Interrupt,
) -> Result<TcpStream, Fail> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (host, port) = (url.host.clone(), url.port);
    std::thread::spawn(move || {
        let _ = tx.send(resolve_and_connect(&host, port, public_only, deadline));
    });
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Fail::Timeout);
        }
        let slice = interrupt.slice().map_or(left, |s| s.min(left));
        match rx.recv_timeout(slice) {
            Ok(r) => return r,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if interrupt.why().is_some() {
                    return Err(Fail::Cancelled);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err(Fail::Connect(format!(
                    "cannot connect to {}:{port}",
                    url.host
                )));
            }
        }
    }
}

fn resolve_and_connect(
    host: &str,
    port: u16,
    public_only: bool,
    deadline: Instant,
) -> Result<TcpStream, Fail> {
    let addrs: Vec<SocketAddr> = match (host, port).to_socket_addrs() {
        Ok(a) => a.collect(),
        Err(e) => return Err(Fail::Dns(format!("cannot resolve {host}: {e}"))),
    };
    if addrs.is_empty() {
        return Err(Fail::Dns(format!("{host} has no address")));
    }
    let addrs: Vec<SocketAddr> = if public_only {
        let public: Vec<SocketAddr> = addrs.into_iter().filter(|a| is_public(a.ip())).collect();
        if public.is_empty() {
            return Err(Fail::Connect(format!(
                "{host} is not a public address, and the client calls only those (public_only)"
            )));
        }
        public
    } else {
        addrs
    };
    let mut last = None;
    for a in addrs {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Fail::Timeout);
        }
        match TcpStream::connect_timeout(&a, left) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => last = Some(Fail::Timeout),
            Err(e) => {
                last = Some(Fail::Connect(format!(
                    "cannot connect to {host}:{port}: {e}"
                )))
            }
        }
    }
    Err(last.unwrap_or_else(|| Fail::Connect(format!("cannot connect to {host}:{port}"))))
}

/// A connection's reads and writes, each up to the call's deadline, in
/// slices in a task that can be cancelled (SPEC §8.2), inside TLS for an
/// `https://` URL.
struct Io<'a> {
    stream: TcpStream,
    tls: Option<Box<rustls::ClientConnection>>,
    deadline: Instant,
    interrupt: &'a Interrupt,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    /// The TLS connection ended without the server's `close_notify`: a body
    /// read to the end may have been cut short by someone on the path.
    unclean: bool,
    /// The connection was kept from an earlier call.
    reused: bool,
    /// A byte of a response has come on it for this request.
    got: bool,
    /// The response is HTTP/1.0's, which closes the connection.
    http10: bool,
    /// Where the connection goes back to when the response has been read to
    /// its end: none for a call that closes it.
    key: Option<PoolKey>,
}

impl Io<'_> {
    /// Keeps the connection for the next call, if this one keeps
    /// connections and the response (whose `headers` these are) was read
    /// exactly to its end on a connection that goes on: not one whose body
    /// ran to the connection's end, nor one either side closes.
    fn release(self, headers: &[(String, String)]) {
        let Some(key) = self.key else { return };
        let closes = values(headers, "connection")
            .iter()
            .flat_map(|v| v.split(','))
            .any(|t| t.trim().eq_ignore_ascii_case("close"));
        if closes || self.http10 || self.eof || self.unclean || self.pos != self.buf.len() {
            return;
        }
        // A second less than the server says, for the request on its way.
        let idle = match keep_alive_timeout(headers) {
            Some(t) => t.saturating_sub(Duration::from_secs(1)).min(IDLE),
            None => IDLE,
        };
        if idle.is_zero() {
            return;
        }
        Pool::put(
            key,
            Idle {
                stream: self.stream,
                tls: self.tls,
                until: Instant::now() + idle,
            },
        );
    }

    /// Runs `op` on the socket (and the TLS connection) until it gives
    /// something other than a time-out.
    fn wait<R>(
        &mut self,
        host: &str,
        mut op: impl FnMut(&mut TcpStream, Option<&mut rustls::ClientConnection>) -> std::io::Result<R>,
    ) -> Result<R, Fail> {
        use std::io::ErrorKind;
        loop {
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Fail::Timeout);
            }
            let slice = self.interrupt.slice().map_or(left, |s| s.min(left));
            let _ = self.stream.set_read_timeout(Some(slice));
            let _ = self.stream.set_write_timeout(Some(slice));
            match op(&mut self.stream, self.tls.as_deref_mut()) {
                Ok(v) => return Ok(v),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if self.interrupt.why().is_some() {
                        return Err(Fail::Cancelled);
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(Fail::Io(format!("the connection to {host} failed: {e}"))),
            }
        }
    }

    /// The TLS handshake, before anything of the request is sent: the
    /// server's certificate is verified here. Its failures are `Tls`.
    fn handshake(&mut self, host: &str) -> Result<(), Fail> {
        let failed = |e: Fail| match e {
            Fail::Io(m) => Fail::Tls(m),
            e => e,
        };
        loop {
            let tls = self.tls.as_deref_mut().expect("a TLS connection");
            if tls.wants_write() {
                self.flush_tls(host).map_err(failed)?;
                continue;
            }
            if !tls.is_handshaking() {
                return Ok(());
            }
            self.read_tls(host).map_err(failed)?;
        }
    }

    /// Sends what TLS has to send.
    fn flush_tls(&mut self, host: &str) -> Result<(), Fail> {
        while self.tls.as_deref().is_some_and(|t| t.wants_write()) {
            let n = self.wait(host, |s, t| t.expect("a TLS connection").write_tls(s))?;
            if n == 0 {
                return Err(Fail::Io(format!(
                    "the connection to {host} took no more of the request"
                )));
            }
        }
        Ok(())
    }

    /// Reads what the server sent into TLS, and has TLS read it: false at
    /// the end of the connection. A TLS error (a certificate refused, an
    /// alert) ends the connection, its alert sent if it can be.
    fn read_tls(&mut self, host: &str) -> Result<bool, Fail> {
        let n = self.wait(host, |s, t| t.expect("a TLS connection").read_tls(s))?;
        let tls = self.tls.as_deref_mut().expect("a TLS connection");
        let handshaking = tls.is_handshaking();
        if let Err(e) = tls.process_new_packets() {
            let _ = tls.write_tls(&mut self.stream);
            // After the handshake, the request may have gone: in TLS 1.3
            // a server refuses the client's certificate only then.
            return Err(if handshaking {
                Fail::Tls(crate::tls::describe(&e, host))
            } else if matches!(e, rustls::Error::AlertReceived(_)) {
                Fail::Io(crate::tls::describe(&e, host))
            } else {
                Fail::Io(format!("the TLS connection to {host} failed: {e}"))
            });
        }
        if n == 0 && tls.is_handshaking() {
            return Err(Fail::Io(format!(
                "{host} closed the connection during the TLS handshake"
            )));
        }
        Ok(n > 0)
    }

    fn write_all(&mut self, mut bytes: &[u8], host: &str) -> Result<(), Fail> {
        while !bytes.is_empty() {
            let n = match self.tls.as_deref_mut() {
                // Taken whole into TLS's buffer, up to its limit, then sent
                // as records.
                Some(tls) => tls
                    .writer()
                    .write(bytes)
                    .map_err(|e| Fail::Io(format!("the connection to {host} failed: {e}")))?,
                None => self.wait(host, |s, _| s.write(bytes))?,
            };
            if self.tls.is_some() {
                self.flush_tls(host)?;
            }
            if n == 0 {
                return Err(Fail::Io(format!(
                    "the connection to {host} took no more of the request"
                )));
            }
            bytes = &bytes[n..];
        }
        Ok(())
    }

    /// Reads more into the buffer: false at the end of the response.
    fn fill(&mut self, host: &str) -> Result<bool, Fail> {
        if self.eof {
            return Ok(false);
        }
        if self.pos > 0 && self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        }
        let mut chunk = [0u8; 16 * 1024];
        let n = if self.tls.is_some() {
            self.fill_tls(&mut chunk, host)?
        } else {
            self.wait(host, |s, _| s.read(&mut chunk))?
        };
        if n == 0 {
            self.eof = true;
            return Ok(false);
        }
        self.got = true;
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(true)
    }

    /// What TLS has read of the response, reading more until there is some:
    /// 0 at its end.
    fn fill_tls(&mut self, chunk: &mut [u8], host: &str) -> Result<usize, Fail> {
        use std::io::ErrorKind;
        loop {
            let tls = self.tls.as_deref_mut().expect("a TLS connection");
            match tls.reader().read(chunk) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                // Closed without `close_notify`.
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                    self.unclean = true;
                    return Ok(0);
                }
                Err(e) => return Err(Fail::Io(format!("the connection to {host} failed: {e}"))),
            }
            self.flush_tls(host)?;
            // At the end, the reader says next how it ended.
            self.read_tls(host)?;
        }
    }

    /// A line of the head, without its CR LF; `used` counts the head's bytes.
    fn line(&mut self, used: &mut usize, host: &str) -> Result<Vec<u8>, Fail> {
        loop {
            if let Some(i) = self.buf[self.pos..].iter().position(|c| *c == b'\n') {
                let end = self.pos + i;
                *used += i + 1;
                if *used > MAX_HEAD {
                    return Err(Fail::TooLarge(format!(
                        "the head of the response from {host} is larger than {MAX_HEAD} bytes"
                    )));
                }
                if end == self.pos || self.buf[end - 1] != b'\r' {
                    return Err(protocol(format!(
                        "a line of the response from {host} ends without CR LF"
                    )));
                }
                let line = self.buf[self.pos..end - 1].to_vec();
                self.pos = end + 1;
                return Ok(line);
            }
            if *used + (self.buf.len() - self.pos) > MAX_HEAD {
                return Err(Fail::TooLarge(format!(
                    "the head of the response from {host} is larger than {MAX_HEAD} bytes"
                )));
            }
            if !self.fill(host)? {
                // Closed before a byte of the response: the server may
                // have acted on the request, which `Io` says.
                if *used == 0 && self.pos == self.buf.len() {
                    return Err(Fail::Io(format!(
                        "the connection to {host} closed before a response came"
                    )));
                }
                return Err(protocol(format!(
                    "the connection to {host} closed before the response's head ended"
                )));
            }
        }
    }

    /// Bytes of a body that goes on, at most `max`: those that have come,
    /// waiting for some only where there are none.
    fn some(&mut self, max: u64, host: &str) -> Result<&[u8], Fail> {
        if self.pos == self.buf.len() && !self.fill(host)? {
            return Err(protocol(format!(
                "the connection to {host} closed before the response's body ended"
            )));
        }
        let from = self.pos;
        self.pos += max.min((self.buf.len() - from) as u64) as usize;
        Ok(&self.buf[from..self.pos])
    }

    /// Exactly `n` bytes.
    fn take(&mut self, n: usize, host: &str) -> Result<Vec<u8>, Fail> {
        let mut out = Vec::with_capacity(n.min(1 << 20));
        while out.len() < n {
            if self.pos == self.buf.len() && !self.fill(host)? {
                return Err(protocol(format!(
                    "the connection to {host} closed before the response's body ended"
                )));
            }
            let k = (n - out.len()).min(self.buf.len() - self.pos);
            out.extend_from_slice(&self.buf[self.pos..self.pos + k]);
            self.pos += k;
        }
        Ok(out)
    }
}

// --------------------------------------------------------- the response

/// A response, as the guest reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.body.len() + 256);
        let mut put = |s: &[u8]| {
            out.extend_from_slice(format!("{}:", s.len()).as_bytes());
            out.extend_from_slice(s);
        };
        put(self.status.to_string().as_bytes());
        put(self.headers.len().to_string().as_bytes());
        for (n, v) in &self.headers {
            put(n.as_bytes());
            put(v.as_bytes());
        }
        out.extend_from_slice(&self.body);
        out
    }
}

/// Reads a response: its head, strictly, and its body, by its length, in
/// chunks, or up to the connection's end. An interim response (1xx) is
/// passed over.
fn read_response(
    io: &mut Io,
    head_only: bool,
    max_body: usize,
    host: &str,
) -> Result<Answer, Fail> {
    let (status, headers) = read_head(io, host)?;
    let body = read_body(io, status, &headers, head_only, max_body, host)?;
    Ok(Answer {
        status,
        headers,
        body,
    })
}

/// Reads a response's head, strictly: its status and headers. An interim
/// response (1xx) is passed over.
fn read_head(io: &mut Io, host: &str) -> Result<(u16, Vec<(String, String)>), Fail> {
    loop {
        let mut used = 0;
        let status_line = io.line(&mut used, host)?;
        let status = status_of(&status_line, host)?;
        io.http10 = status_line.starts_with(b"HTTP/1.0");
        let headers = read_headers(io, &mut used, host)?;
        if status == 101 {
            return Err(protocol(format!(
                "{host} answered 101 (switching protocols), which was not asked for"
            )));
        }
        if status >= 200 {
            return Ok((status, headers));
        }
    }
}

/// `HTTP/1.1 200 OK` (or `HTTP/1.0`): the status.
fn status_of(line: &[u8], host: &str) -> Result<u16, Fail> {
    let bad = || {
        protocol(format!(
            "the response from {host} does not begin with a status line (HTTP/1.1 200 OK)"
        ))
    };
    let rest = line
        .strip_prefix(b"HTTP/1.1 ")
        .or_else(|| line.strip_prefix(b"HTTP/1.0 "))
        .ok_or_else(bad)?;
    if rest.len() < 3 || (rest.len() > 3 && rest[3] != b' ') {
        return Err(bad());
    }
    if !rest[..3].iter().all(u8::is_ascii_digit) {
        return Err(bad());
    }
    if rest[3..]
        .iter()
        .any(|c| (*c < 0x20 && *c != b'\t') || *c == 0x7f)
    {
        return Err(bad());
    }
    let status: u16 = std::str::from_utf8(&rest[..3])
        .unwrap()
        .parse()
        .map_err(|_| bad())?;
    if !(100..=599).contains(&status) {
        return Err(bad());
    }
    Ok(status)
}

fn read_headers(io: &mut Io, used: &mut usize, host: &str) -> Result<Vec<(String, String)>, Fail> {
    let mut headers = Vec::new();
    loop {
        let line = io.line(used, host)?;
        if line.is_empty() {
            return Ok(headers);
        }
        headers.push(header_of(&line, host)?);
    }
}

/// `Name: value`: a name that is a token right before the colon, and a
/// value without control characters, its spaces around it dropped.
fn header_of(line: &[u8], host: &str) -> Result<(String, String), Fail> {
    if line[0] == b' ' || line[0] == b'\t' {
        return Err(protocol(format!(
            "a header from {host} goes on over a line break (obs-fold), which RFC 9112 refuses"
        )));
    }
    let colon = line
        .iter()
        .position(|c| *c == b':')
        .ok_or_else(|| protocol(format!("a header from {host} has no colon")))?;
    let name = &line[..colon];
    if !is_token(name) {
        return Err(protocol(format!(
            "a header's name from {host} is not a word (a space before the colon among them)"
        )));
    }
    let value = &line[colon + 1..];
    if value
        .iter()
        .any(|c| (*c < 0x20 && *c != b'\t') || *c == 0x7f)
    {
        return Err(protocol(format!(
            "a header from {host} has a control character in its value"
        )));
    }
    let value = value.trim_ascii();
    let value = std::str::from_utf8(value)
        .map_err(|_| protocol(format!("a header's value from {host} is not UTF-8")))?;
    Ok((
        String::from_utf8(name.to_vec()).unwrap_or_default(),
        value.to_string(),
    ))
}

fn values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect()
}

/// What bounds a body that is read: `max_body` for a whole one, or a
/// fold's `limit`.
#[derive(Clone, Copy)]
struct Bound {
    max: u64,
    /// What the limit is called in the error.
    name: &'static str,
}

impl Bound {
    fn too_large(self, host: &str) -> Fail {
        Fail::TooLarge(format!(
            "the body of the response from {host} is larger than {} bytes ({})",
            self.max, self.name
        ))
    }
}

/// How a response's body ends, and how much of it is still to come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    /// It has none, or it ended.
    Done,
    /// By its `Content-Length`: the bytes still to come.
    Length(u64),
    /// In chunks: the bytes still to come of the current one, or 0 where
    /// the next one's size is to come.
    Chunked(u64),
    /// In chunks: the CR LF after a chunk's bytes is to come.
    ChunkEnd,
    /// In chunks: the last was read, and the trailers are to come.
    Trailers,
    /// At the end of the connection.
    ToEnd,
}

/// How the body of a response with `status` and `headers` ends. A response
/// with both a length and chunks, more than one length, or another coding,
/// is refused: two readers could take it for different bodies. A length
/// larger than `bound` is refused before the body is read.
fn framing(
    status: u16,
    headers: &[(String, String)],
    head_only: bool,
    bound: Bound,
    host: &str,
) -> Result<Framing, Fail> {
    if head_only || status == 204 || status == 304 {
        return Ok(Framing::Done);
    }
    let lengths = values(headers, "content-length");
    let codings = values(headers, "transfer-encoding");
    if !lengths.is_empty() && !codings.is_empty() {
        return Err(protocol(format!(
            "the response from {host} has both a Content-Length and a Transfer-Encoding"
        )));
    }
    if !codings.is_empty() {
        if codings.len() > 1 || !codings[0].eq_ignore_ascii_case("chunked") {
            return Err(protocol(format!(
                "the response from {host} has a Transfer-Encoding other than chunked"
            )));
        }
        return Ok(Framing::Chunked(0));
    }
    match lengths.as_slice() {
        [] => Ok(Framing::ToEnd),
        [one] => {
            if one.is_empty() || one.len() > 19 || !one.bytes().all(|c| c.is_ascii_digit()) {
                return Err(protocol(format!(
                    "the response from {host} has a Content-Length that is not a number"
                )));
            }
            let n: u64 = one.parse().unwrap_or(u64::MAX);
            if n > bound.max {
                return Err(bound.too_large(host));
            }
            Ok(Framing::Length(n))
        }
        _ => Err(protocol(format!(
            "the response from {host} has more than one Content-Length"
        ))),
    }
}

/// The whole body, at most `max` bytes.
fn read_body(
    io: &mut Io,
    status: u16,
    headers: &[(String, String)],
    head_only: bool,
    max: usize,
    host: &str,
) -> Result<Vec<u8>, Fail> {
    let bound = Bound {
        max: max as u64,
        name: "max_body",
    };
    let mut framing = framing(status, headers, head_only, bound, host)?;
    let mut out = Vec::new();
    let mut read = 0;
    loop {
        let piece = next_piece(io, &mut framing, 1 << 20, &mut read, bound, host)?;
        if piece.is_empty() {
            return Ok(out);
        }
        out.extend_from_slice(&piece);
    }
}

/// The next piece of a body: what of it has come, `want` bytes at most, and
/// empty only at its end. It waits for the first byte and for no more, so a
/// server that sends its answer little by little (server-sent events, a
/// model's words) is read as it sends. A chunked body's pieces run across
/// its chunks, and its trailers are passed over. `read` counts the body's
/// bytes so far, which may not pass `bound`.
fn next_piece(
    io: &mut Io,
    framing: &mut Framing,
    want: usize,
    read: &mut u64,
    bound: Bound,
    host: &str,
) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::new();
    while out.len() < want {
        // With something to give, only what is here already is read on.
        if !out.is_empty() {
            let here = &io.buf[io.pos..];
            let waits = match framing {
                Framing::Done => false,
                Framing::Chunked(0) => !here.contains(&b'\n'),
                Framing::ChunkEnd => here.len() < 2,
                Framing::Trailers => true,
                Framing::Length(left) => *left > 0 && here.is_empty(),
                Framing::Chunked(_) | Framing::ToEnd => here.is_empty(),
            };
            if waits {
                break;
            }
        }
        let room = (want - out.len()) as u64;
        match *framing {
            Framing::Done => break,
            Framing::Length(0) => *framing = Framing::Done,
            Framing::Length(left) => {
                let came = io.some(left.min(room), host)?;
                out.extend_from_slice(came);
                *framing = Framing::Length(left - came.len() as u64);
            }
            Framing::Chunked(0) => {
                let line = io.line(&mut 0, host)?;
                let size_text = match line.iter().position(|c| *c == b';') {
                    Some(i) => &line[..i],
                    None => &line[..],
                };
                if size_text.is_empty()
                    || size_text.len() > 15
                    || !size_text.iter().all(u8::is_ascii_hexdigit)
                {
                    return Err(protocol(format!(
                        "a chunk's size from {host} is not a hexadecimal number"
                    )));
                }
                let size = u64::from_str_radix(std::str::from_utf8(size_text).unwrap(), 16)
                    .map_err(|_| protocol("a chunk's size is too large"))?;
                if size == 0 {
                    *framing = Framing::Trailers;
                    continue;
                }
                if *read + out.len() as u64 + size > bound.max {
                    return Err(bound.too_large(host));
                }
                *framing = Framing::Chunked(size);
            }
            Framing::Chunked(left) => {
                let came = io.some(left.min(room), host)?;
                out.extend_from_slice(came);
                *framing = match left - came.len() as u64 {
                    0 => Framing::ChunkEnd,
                    left => Framing::Chunked(left),
                };
            }
            Framing::ChunkEnd => {
                if io.take(2, host)? != b"\r\n" {
                    return Err(protocol(format!(
                        "a chunk from {host} is not followed by CR LF"
                    )));
                }
                *framing = Framing::Chunked(0);
            }
            Framing::Trailers => {
                // Not kept, up to the blank line.
                let mut used = 0;
                loop {
                    let t = io.line(&mut used, host)?;
                    if t.is_empty() {
                        break;
                    }
                    header_of(&t, host)?;
                }
                *framing = Framing::Done;
            }
            Framing::ToEnd => {
                if io.pos == io.buf.len() && !io.fill(host)? {
                    *framing = Framing::Done;
                    if io.unclean {
                        return Err(Fail::Io(format!(
                            "{host} ended the TLS connection without close_notify, so the body, read to the end, may have been cut short"
                        )));
                    }
                    break;
                }
                out.extend_from_slice(io.some(room, host)?);
                if *read + out.len() as u64 > bound.max {
                    return Err(bound.too_large(host));
                }
            }
        }
    }
    *read += out.len() as u64;
    Ok(out)
}

// ------------------------------------------------------- bodies in pieces
//
// Beneath the prelude's `http_fold_body` and `http_send_unfold`, which
// `std/http`'s `send_fold`, `get_fold` and `send_unfold` call (SPEC §13.6,
// "Bodies in pieces"); and `get_range`, one call. The loop that calls the
// program's function is the prelude's, so the host never calls into the
// program. A file is opened again for each piece; a connection cannot be,
// so the host holds it between the calls, by a handle of the task that
// opened it. It is closed at the body's end, on an error or a cancellation,
// by `http_close` after a `Stop`, and when the task ends (a trap too).

/// The most bytes a piece of a body is: 64 KiB.
pub const CHUNK: usize = 64 * 1024;

/// The piece size: [`CHUNK`], or a test's (`AYU_TEST_HTTP_CHUNK`, which
/// only the tests set: a small body read in many pieces).
#[doc(hidden)]
pub fn chunk_size() -> usize {
    static SIZE: LazyLock<usize> = LazyLock::new(|| {
        std::env::var("AYU_TEST_HTTP_CHUNK")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(CHUNK)
    });
    *SIZE
}

/// A connection between two calls: an [`Io`] without the call's interrupt.
struct Parked {
    stream: TcpStream,
    tls: Option<Box<rustls::ClientConnection>>,
    deadline: Instant,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    unclean: bool,
}

impl Io<'_> {
    fn park(self) -> Parked {
        Parked {
            stream: self.stream,
            tls: self.tls,
            deadline: self.deadline,
            buf: self.buf,
            pos: self.pos,
            eof: self.eof,
            unclean: self.unclean,
        }
    }
}

impl Parked {
    /// The connection, for a call that `interrupt` may end.
    fn io(self, interrupt: &Interrupt) -> Io<'_> {
        Io {
            stream: self.stream,
            tls: self.tls,
            deadline: self.deadline,
            interrupt,
            buf: self.buf,
            pos: self.pos,
            eof: self.eof,
            unclean: self.unclean,
            reused: false,
            got: true,
            http10: false,
            key: None,
        }
    }
}

/// What a held connection is doing.
#[derive(Clone, Copy)]
enum Doing {
    /// Reading a response's body for a fold: how it ends, how much of it
    /// was read, and the fold's limit.
    Reading {
        framing: Framing,
        read: u64,
        limit: u64,
    },
    /// Sending a request's body in chunks: then the response is read whole,
    /// at most `max_body` of it.
    Sending { max_body: usize, head_only: bool },
}

/// A connection the host holds between calls.
struct Held {
    task: u64,
    host: String,
    /// Out while a call of it runs (on a thread of its own on greent).
    conn: Option<Parked>,
    doing: Doing,
}

/// The connections held, by handle.
static HELD: LazyLock<Mutex<HashMap<i64, Held>>> = LazyLock::new(Mutex::default);

/// How many connections [`HELD`] holds, so that a task that ends holding
/// none (nearly every one) does not take its lock, the whole process's
/// (see `fs::WRITING`).
static HOLDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A new handle, unique in the process.
fn new_handle() -> i64 {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NEXT: AtomicI64 = AtomicI64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Closes the connection of `handle`.
fn drop_held(handle: i64) {
    let held = HELD.lock().unwrap().remove(&handle);
    if held.is_some() {
        HOLDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
    drop(held);
}

/// The task `task` has ended: the connections it held are closed.
pub(crate) fn end_task(task: u64) {
    if HOLDING.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        return;
    }
    let handles: Vec<i64> = HELD
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, h)| h.task == task)
        .map(|(h, _)| *h)
        .collect();
    handles.into_iter().for_each(drop_held);
}

/// Takes the connection of `handle`, which `task` holds, for a call: it,
/// its host, and what it is doing.
fn take_held(handle: i64, task: u64) -> Result<(Parked, String, Doing), Fail> {
    let mut held = HELD.lock().unwrap();
    match held.get_mut(&handle) {
        Some(h) if h.task == task => match h.conn.take() {
            Some(c) => Ok((c, h.host.clone(), h.doing)),
            None => Err(invalid("the body is in use by another call")),
        },
        _ => Err(invalid("the body is not open (a bug in the prelude)")),
    }
}

/// Puts the connection of `handle` back after a call; if the task ended
/// meanwhile, it is closed.
fn put_back(handle: i64, conn: Parked, doing: Doing) {
    if let Some(h) = HELD.lock().unwrap().get_mut(&handle) {
        h.conn = Some(conn);
        h.doing = doing;
    }
}

/// Holds `io` for `task`: its handle.
fn hold(io: Io, task: u64, host: &str, doing: Doing) -> i64 {
    let handle = new_handle();
    HOLDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    HELD.lock().unwrap().insert(
        handle,
        Held {
            task,
            host: host.to_string(),
            conn: Some(io.park()),
            doing,
        },
    );
    handle
}

impl Call {
    /// `http_open`: sends the request, follows redirects as the client
    /// says (the responses before the last are dropped unread), and reads
    /// the last response's head; the handle of the connection its body is
    /// read from, and the head, as `<handle>:` and [`Answer::encode`]
    /// without a body. Only a success (2xx) is folded: another status's
    /// body is read whole, as `http_send` reads it (within `max_body`), and
    /// left after the head, with the handle 0, which has no pieces.
    fn open(
        &self,
        limit: u64,
        task: u64,
        interrupt: &Interrupt,
        traceparent: Option<&str>,
        peers: Option<&Peers>,
    ) -> Result<Vec<u8>, Fail> {
        let bound = Bound {
            max: limit,
            name: "the fold's limit",
        };
        let (status, headers, handle) = self.follow(
            interrupt,
            traceparent,
            peers,
            &[],
            false,
            |mut io, method, status, headers, host| {
                let head_only = method == "HEAD";
                if !(200..300).contains(&status) {
                    let body = read_body(&mut io, status, headers, head_only, self.max_body, host)?;
                    return Ok((0, body));
                }
                let framing = framing(status, headers, head_only, bound, host)?;
                let doing = Doing::Reading {
                    framing,
                    read: 0,
                    limit,
                };
                Ok((hold(io, task, host, doing), Vec::new()))
            },
        )?;
        let (handle, body) = handle;
        let head = Answer {
            status,
            headers,
            body,
        };
        let mut out = format!("{handle}:").into_bytes();
        out.extend_from_slice(&head.encode());
        Ok(out)
    }

    /// `http_range`: the `len` bytes of the body from `from`, by `Range`. A
    /// 206 must say it holds them (`Content-Range` starting at `from`, and
    /// ending no later than the range asked), and may end early at the
    /// resource's end; a 200 is the whole body, read up to the range's end
    /// and no further, which must be within `max_body` (`TooLarge`
    /// otherwise, before it is read), and the range is cut out of it. Any
    /// other status is read as `http_send` reads it.
    fn range(
        &self,
        from: u64,
        len: u64,
        interrupt: &Interrupt,
        traceparent: Option<&str>,
        peers: Option<&Peers>,
    ) -> Result<Answer, Fail> {
        if self
            .headers
            .iter()
            .any(|h| h.name.eq_ignore_ascii_case("range"))
        {
            return Err(invalid(
                "the request has a Range, and get_range writes its own",
            ));
        }
        if len > self.max_body as u64 {
            return Err(Fail::TooLarge(format!(
                "the range of {len} bytes is larger than the client's max_body, {}",
                self.max_body
            )));
        }
        let last = from.saturating_add(len - 1);
        let range = Header {
            name: "Range".to_string(),
            value: format!("bytes={from}-{last}"),
            secret: false,
        };
        let (status, headers, body) = self.follow(
            interrupt,
            traceparent,
            peers,
            &[range],
            self.keep_alive,
            |mut io, method, status, headers, host| match status {
                206 => {
                    let (first, end) = content_range(headers, host)?;
                    if first != from || end < first || end > last {
                        return Err(protocol(format!(
                            "{host} answered 206 with bytes {first} to {end}, not the range asked, {from} to {last}"
                        )));
                    }
                    let body = read_body(
                        &mut io,
                        status,
                        headers,
                        false,
                        (end - first + 1) as usize,
                        host,
                    )?;
                    if body.len() as u64 != end - first + 1 {
                        return Err(protocol(format!(
                            "the body of the 206 from {host} is not the {} bytes its Content-Range says",
                            end - first + 1
                        )));
                    }
                    // Kept: a file is read in many ranges, one a call.
                    io.release(headers);
                    Ok(body)
                }
                200 => {
                    if from.saturating_add(len) > self.max_body as u64 {
                        return Err(Fail::TooLarge(format!(
                            "{host} answered 200 without the range, and the range ends past the client's max_body, {}",
                            self.max_body
                        )));
                    }
                    let bound = Bound {
                        max: u64::MAX,
                        name: "",
                    };
                    let mut framing = framing(status, headers, false, bound, host)?;
                    let mut read = 0;
                    // What comes before the range is read and dropped.
                    while read < from {
                        let want = (from - read).min(1 << 20) as usize;
                        if next_piece(&mut io, &mut framing, want, &mut read, bound, host)?
                            .is_empty()
                        {
                            return Ok(Vec::new());
                        }
                    }
                    let mut out = Vec::new();
                    while (out.len() as u64) < len {
                        let want = (len - out.len() as u64) as usize;
                        let piece = next_piece(&mut io, &mut framing, want, &mut read, bound, host)?;
                        if piece.is_empty() {
                            break;
                        }
                        out.extend_from_slice(&piece);
                    }
                    Ok(out)
                }
                _ => read_body(
                    &mut io,
                    status,
                    headers,
                    method == "HEAD",
                    self.max_body,
                    host,
                ),
            },
        )?;
        Ok(Answer {
            status,
            headers,
            body,
        })
    }

    /// `http_begin`: connects, and sends the request's head, its body to
    /// follow in chunks; the connection's handle. A redirect is not
    /// followed: the body cannot be sent again.
    fn begin(
        &self,
        task: u64,
        interrupt: &Interrupt,
        traceparent: Option<&str>,
        peers: Option<&Peers>,
    ) -> Result<i64, Fail> {
        if let Some(peers) = peers {
            peers
                .check_connect(&self.url.host, self.url.port)
                .map_err(Fail::Connect)?;
        }
        let io = self.start(
            &self.url,
            &self.method,
            &self.headers,
            Outgoing::Chunked,
            self.deadline(),
            interrupt,
            traceparent,
            Keep::No,
        )?;
        let doing = Doing::Sending {
            max_body: self.max_body,
            head_only: self.method == "HEAD",
        };
        Ok(hold(io, task, &self.url.host, doing))
    }
}

/// `Content-Range: bytes <first>-<last>/<size or *>`: the first and last.
fn content_range(headers: &[(String, String)], host: &str) -> Result<(u64, u64), Fail> {
    let bad = || {
        protocol(format!(
            "the 206 from {host} has no Content-Range of one range (bytes first-last/size)"
        ))
    };
    let ranges = values(headers, "content-range");
    let [value] = ranges.as_slice() else {
        return Err(bad());
    };
    let rest = value.strip_prefix("bytes ").ok_or_else(bad)?;
    let (span, _) = rest.split_once('/').ok_or_else(bad)?;
    let (a, b) = span.split_once('-').ok_or_else(bad)?;
    let number = |s: &str| {
        if s.is_empty() || s.len() > 19 || !s.bytes().all(|c| c.is_ascii_digit()) {
            return Err(bad());
        }
        s.parse::<u64>().map_err(|_| bad())
    };
    Ok((number(a)?, number(b)?))
}

/// `http_chunk`: the next piece of the body `handle` reads; empty at its
/// end, when the connection is closed, as it is on an error.
fn chunk(handle: i64, task: u64, interrupt: &Interrupt) -> Result<Vec<u8>, Fail> {
    if interrupt.why().is_some() {
        drop_held(handle);
        return Err(Fail::Cancelled);
    }
    let (conn, host, doing) = take_held(handle, task)?;
    let Doing::Reading {
        mut framing,
        mut read,
        limit,
    } = doing
    else {
        drop_held(handle);
        return Err(invalid("the body is not being read (a bug in the prelude)"));
    };
    let mut io = conn.io(interrupt);
    let bound = Bound {
        max: limit,
        name: "the fold's limit",
    };
    match next_piece(&mut io, &mut framing, chunk_size(), &mut read, bound, &host) {
        Ok(piece) if !piece.is_empty() => {
            put_back(
                handle,
                io.park(),
                Doing::Reading {
                    framing,
                    read,
                    limit,
                },
            );
            Ok(piece)
        }
        r => {
            drop(io);
            drop_held(handle);
            r
        }
    }
}

/// `http_write`: one chunk of the body `handle` sends.
fn write_chunk(handle: i64, task: u64, bytes: &[u8], interrupt: &Interrupt) -> Result<(), Fail> {
    if interrupt.why().is_some() {
        drop_held(handle);
        return Err(Fail::Cancelled);
    }
    let (conn, host, doing) = take_held(handle, task)?;
    if bytes.is_empty() {
        // An empty chunk would end the body.
        put_back(handle, conn, doing);
        return Ok(());
    }
    let mut io = conn.io(interrupt);
    let mut out = format!("{:x}\r\n", bytes.len()).into_bytes();
    out.extend_from_slice(bytes);
    out.extend_from_slice(b"\r\n");
    match io.write_all(&out, &host) {
        Ok(()) => {
            put_back(handle, io.park(), doing);
            Ok(())
        }
        Err(e) => {
            drop(io);
            drop_held(handle);
            Err(e)
        }
    }
}

/// `http_finish`: ends the body `handle` sends, and reads the response.
/// The connection is closed after, whatever happens.
fn finish(handle: i64, task: u64, interrupt: &Interrupt) -> Result<Answer, Fail> {
    if interrupt.why().is_some() {
        drop_held(handle);
        return Err(Fail::Cancelled);
    }
    let (conn, host, doing) = take_held(handle, task)?;
    drop_held(handle);
    let Doing::Sending {
        max_body,
        head_only,
    } = doing
    else {
        return Err(invalid("the body is not being sent (a bug in the prelude)"));
    };
    let mut io = conn.io(interrupt);
    io.write_all(b"0\r\n\r\n", &host)?;
    read_response(&mut io, head_only, max_body, &host)
}

/// The outcome of a call whose answer is bytes, or a [`Fail`] as the guest
/// reads it.
fn answered(r: Result<Vec<u8>, Fail>) -> Outcome {
    left(r.map_err(|e| e.text()))
}

/// Under `ayu test` no call is made (see `http_send`).
fn unsupported() -> Fail {
    Fail::Unsupported(
        "ayu test makes no HTTP calls: its time and its schedule are the test's own (SPEC §8.5); test the code around the call, or record a run and replay it".to_string(),
    )
}

/// What every call that starts a request needs from the caller: the
/// request, read; whether the run is a test; what may end its waits; the
/// trace's `traceparent`; the program's `[net]`; and the task.
struct Starting {
    call: Result<Call, Fail>,
    testing: bool,
    interrupt: Interrupt,
    parent: Option<String>,
    peers: Option<Arc<Peers>>,
    task: u64,
}

fn starting<T: Data>(caller: &mut Caller<'_, T>, request: i32) -> (Starting, Vec<u8>) {
    let memory = caller.get_export("memory");
    let raw = read_object(caller, memory, request as u32 as i64, 8).unwrap_or_default();
    let call = Call::decode(&raw);
    let testing = super::sched::sched_of(caller).is_some()
        || caller.data_mut().host().virtual_clock.is_some();
    let interrupt = Interrupt::of(caller);
    let parent = caller
        .data_mut()
        .host()
        .trace
        .as_ref()
        .and_then(|r| r.current_ids(0))
        .map(|(trace, span)| format!("00-{trace}-{span}-01"));
    let peers = super::peers_for(caller);
    let task = caller.data_mut().host().task.0;
    (
        Starting {
            call,
            testing,
            interrupt,
            parent,
            peers,
            task,
        },
        raw,
    )
}

impl Starting {
    /// What a recording keeps of the call, with `more` after it.
    fn asked(&self, more: &[Arg]) -> Asked {
        match &self.call {
            Ok(call) => call.asked_with(more),
            Err(e) => Asked::new(&[Arg::Text(&e.text())]),
        }
    }

    /// Runs `f` on the call, unless it could not be read or the run is a
    /// test.
    fn run<R>(
        &self,
        f: impl FnOnce(&Call, &Interrupt, Option<&str>, Option<&Peers>) -> Result<R, Fail>,
    ) -> Result<R, Fail> {
        match &self.call {
            Err(e) => Err(e.clone()),
            Ok(_) if self.testing => Err(unsupported()),
            Ok(call) => f(
                call,
                &self.interrupt,
                self.parent.as_deref(),
                self.peers.as_deref(),
            ),
        }
    }

    /// `METHOD url`: what a recording names a body by.
    fn name(&self) -> String {
        match &self.call {
            Ok(call) => format!("{} {}", call.method, call.url.full()),
            Err(_) => "an unread request".to_string(),
        }
    }
}

/// What a recording names the body of `handle` by: the request that
/// opened it (`GET http://...`), which this task's host keeps.
fn body_name<T: Data>(caller: &mut Caller<'_, T>, handle: i64) -> String {
    caller
        .data_mut()
        .host()
        .http_bodies
        .get(&handle)
        .cloned()
        .unwrap_or_default()
}

/// Annotates the client span open now, as `http_send` does.
fn annotate<T: Data>(caller: &mut Caller<'_, T>, raw: &[u8], o: &Outcome) {
    if let Some(rec) = caller.data_mut().host().trace.as_mut() {
        rec.annotate_client(client_note(raw, o));
    }
}

/// Links `http_range`, `http_open`, `http_chunk`, `http_close`,
/// `http_begin`, `http_write` and `http_finish` of `ayu:net`. Each runs on
/// greent's blocking pool, as `http_send` does.
fn link_pieces<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    linker
        .func_wrap(
            "ayu:net",
            "http_range",
            |mut caller: Caller<'_, T>,
             request: i32,
             from: i64,
             len: i64|
             -> wasmtime::Result<i64> {
                let (start, raw) = starting(&mut caller, request);
                let o = blocking_call(
                    &mut caller,
                    "http.range",
                    start,
                    |s| s.asked(&[Arg::Int(from), Arg::Int(len)]),
                    move |s| {
                        let (Ok(from), Ok(len)) = (u64::try_from(from), u64::try_from(len)) else {
                            return answered(Err(invalid(
                                "a range starts at 0 or after, and has a byte or more",
                            )));
                        };
                        if len == 0 {
                            return answered(Err(invalid("a range has a byte or more")));
                        }
                        answered(s.run(|call, i, p, peers| {
                            call.range(from, len, i, p, peers).map(|a| a.encode())
                        }))
                    },
                )?;
                annotate(&mut caller, &raw, &o);
                caller.data_mut().host().pending = o.bytes;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:net",
            "http_open",
            |mut caller: Caller<'_, T>, request: i32, limit: i64| -> wasmtime::Result<i64> {
                let (start, raw) = starting(&mut caller, request);
                let name = start.name();
                let o = blocking_call(
                    &mut caller,
                    "http.open",
                    start,
                    |s| s.asked(&[Arg::Int(limit)]),
                    move |s| {
                        let limit = u64::try_from(limit).unwrap_or(0);
                        answered(s.run(|call, i, p, peers| call.open(limit, s.task, i, p, peers)))
                    },
                )?;
                // The head, after the handle, is what the span notes.
                let handle = o
                    .bytes
                    .iter()
                    .position(|c| *c == b':')
                    .filter(|_| o.ret >= 0)
                    .and_then(|i| {
                        let h = std::str::from_utf8(&o.bytes[..i])
                            .ok()?
                            .parse::<i64>()
                            .ok()?;
                        Some((h, i))
                    });
                let note = match handle {
                    Some((h, i)) => {
                        if h > 0 {
                            caller.data_mut().host().http_bodies.insert(h, name);
                        }
                        Outcome {
                            ret: o.ret,
                            bytes: o.bytes[i + 1..].to_vec(),
                            error: None,
                        }
                    }
                    None => o.clone(),
                };
                annotate(&mut caller, &raw, &note);
                caller.data_mut().host().pending = o.bytes;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:net",
            "http_chunk",
            |mut caller: Caller<'_, T>, handle: i64| -> wasmtime::Result<i64> {
                let name = body_name(&mut caller, handle);
                let task = caller.data_mut().host().task.0;
                let interrupt = Interrupt::of(&mut caller);
                let o = blocking_call(
                    &mut caller,
                    "http.chunk",
                    (name, interrupt),
                    // Named by the request, so that a replay missing the
                    // piece says which body it was (SPEC §12.8).
                    |(name, _)| Asked::new(&[Arg::Text(name), Arg::Int(handle)]),
                    move |(_, interrupt)| answered(chunk(handle, task, interrupt)),
                )?;
                if o.ret <= 0 {
                    caller.data_mut().host().http_bodies.remove(&handle);
                }
                caller.data_mut().host().pending = o.bytes;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:net",
            "http_close",
            |mut caller: Caller<'_, T>, handle: i64| -> wasmtime::Result<i64> {
                let name = body_name(&mut caller, handle);
                let task = caller.data_mut().host().task.0;
                let o = blocking_call(
                    &mut caller,
                    "http.close",
                    name,
                    |name| Asked::new(&[Arg::Text(name), Arg::Int(handle)]),
                    move |_| {
                        if HELD
                            .lock()
                            .unwrap()
                            .get(&handle)
                            .is_some_and(|h| h.task == task)
                        {
                            drop_held(handle);
                        }
                        value(0)
                    },
                )?;
                caller.data_mut().host().http_bodies.remove(&handle);
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:net",
            "http_begin",
            |mut caller: Caller<'_, T>, request: i32| -> wasmtime::Result<i64> {
                let (start, _) = starting(&mut caller, request);
                let name = start.name();
                let o = blocking_call(
                    &mut caller,
                    "http.begin",
                    start,
                    |s| s.asked(&[]),
                    move |s| match s.run(|call, i, p, peers| call.begin(s.task, i, p, peers)) {
                        Ok(h) => value(h),
                        Err(e) => left(Err(e.text())),
                    },
                )?;
                if o.ret >= 0 {
                    caller.data_mut().host().http_bodies.insert(o.ret, name);
                }
                caller.data_mut().host().pending = o.bytes;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:net",
            "http_write",
            |mut caller: Caller<'_, T>, handle: i64, bytes: i32| -> wasmtime::Result<i64> {
                let memory = caller.get_export("memory");
                let bytes =
                    read_object(&mut caller, memory, bytes as u32 as i64, 8).unwrap_or_default();
                let name = body_name(&mut caller, handle);
                let task = caller.data_mut().host().task.0;
                let interrupt = Interrupt::of(&mut caller);
                let o = blocking_call(
                    &mut caller,
                    "http.write",
                    (name, bytes, interrupt),
                    // What it sent is kept by its hash and length (SPEC
                    // §12.8): a replay compares what the program sends.
                    |(name, bytes, _)| {
                        Asked::new(&[Arg::Text(name), Arg::Int(handle)]).wrote_hash(bytes)
                    },
                    move |(_, bytes, interrupt)| match write_chunk(handle, task, bytes, interrupt) {
                        Ok(()) => value(0),
                        Err(e) => left(Err(e.text())),
                    },
                )?;
                if o.ret < 0 {
                    caller.data_mut().host().http_bodies.remove(&handle);
                }
                caller.data_mut().host().pending = o.bytes;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    linker
        .func_wrap(
            "ayu:net",
            "http_finish",
            |mut caller: Caller<'_, T>, handle: i64| -> wasmtime::Result<i64> {
                let name = body_name(&mut caller, handle);
                let task = caller.data_mut().host().task.0;
                let interrupt = Interrupt::of(&mut caller);
                let o = blocking_call(
                    &mut caller,
                    "http.finish",
                    (name, interrupt),
                    |(name, _)| Asked::new(&[Arg::Text(name), Arg::Int(handle)]),
                    move |(_, interrupt)| {
                        answered(finish(handle, task, interrupt).map(|a| a.encode()))
                    },
                )?;
                caller.data_mut().host().http_bodies.remove(&handle);
                caller.data_mut().host().pending = o.bytes;
                Ok(o.ret)
            },
        )
        .map_err(e)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_read_strictly() {
        let u = Url::parse("http://Example.com:8080/a/b?x=1&y=%20").unwrap();
        assert_eq!(u.host, "example.com");
        assert_eq!(u.port, 8080);
        assert_eq!(u.target, "/a/b?x=1&y=%20");
        assert_eq!(Url::parse("http://h").unwrap().target, "/");
        assert_eq!(Url::parse("http://h?q").unwrap().target, "/?q");
        let v6 = Url::parse("http://[::1]:9/").unwrap();
        assert!(v6.ipv6);
        assert_eq!(v6.authority(), "[::1]:9");
        let refused = |s: &str| match Url::parse(s) {
            Err(Fail::Invalid(m)) => m,
            other => panic!("{s}: {other:?}"),
        };
        assert!(refused("http://h/a b").contains("a space"));
        assert!(refused("http://h/a\r\nb").contains("control character"));
        assert!(refused("http://u:p@h/").contains("credentials"));
        assert!(refused("http://h/#x").contains("fragment"));
        assert!(refused("http://h:0/").contains("port"));
        assert!(refused("http://h:/").contains("port"));
        assert!(refused("http://h:99999/").contains("port"));
        assert!(refused("http://h/a|b").contains("`|`"));
        assert!(refused("http://h/%zz").contains("hex"));
        assert!(refused("http://h/%2").contains("hex"));
        assert!(refused("ftp://h/").contains("scheme"));
        assert!(refused("h/x").contains("absolute"));
        assert!(refused("http:///x").contains("no host"));
        assert!(refused("http://h%41/").contains("host"));
        // A host name is what RFC 1123 writes, as std/url reads it.
        assert!(refused("http://a_b/").contains("host"));
        assert!(refused("http://a~b/").contains("host"));
        // A fragment is read, and then refused: it is never sent.
        assert!(refused("http://h/#a b").contains("a space"));
        assert!(refused("http://h/#a|b").contains("`|`"));
        assert!(refused("http://h/#").contains("fragment"));
        let tls = Url::parse("HTTPS://h/x").unwrap();
        assert!(tls.tls);
        assert_eq!(
            (tls.port, tls.authority(), tls.full()),
            (443, "h".to_string(), "https://h/x".to_string())
        );
        assert_eq!(Url::parse("https://h:80/").unwrap().authority(), "h:80");
        assert_eq!(Url::parse("http://h:443/").unwrap().authority(), "h:443");
        // Never the URL itself in a message.
        assert!(!refused("http://h/?token=secret value").contains("secret"));
        // An IPv4 address only as a strict dotted quad: a host whose last
        // label is all digits or starts with `0x` is one, or is refused.
        for h in [
            "2130706433",
            "0x7f.1",
            "0X7F.1",
            "0x7f000001",
            "0x7f.0.0.1",
            "017700000001",
            "0177.0.0.1",
            "127.1",
            "127.0.0.01",
            "1.2.3.4.5",
            "256.0.0.1",
            "01.2.3.4",
            "1.2.3.0x4",
            "example.123",
            "a.0x1",
            "example.0xyz",
            "a.0x",
        ] {
            assert!(refused(&format!("http://{h}/")).contains("IPv4"), "{h}");
        }
        // No empty label, and no empty host.
        for h in [
            "example.com.",
            "example.com.:80",
            ".example.com",
            "a..b",
            ".",
            "..",
        ] {
            assert!(
                refused(&format!("http://{h}/")).contains("empty label"),
                "{h}"
            );
        }
        assert!(refused("http://:80/").contains("no host"));
        for h in [
            "1password.com",
            "3com.com",
            "a.1b",
            "a.0a",
            "10.example",
            "example.x123",
            "0.0.0.0",
            "255.255.255.255",
            "10.0.0.7",
        ] {
            assert_eq!(Url::parse(&format!("http://{h}/")).unwrap().host, h);
        }
    }

    #[test]
    fn locations_resolve_against_the_url() {
        let base = Url::parse("http://h:81/a/b/c?q").unwrap();
        let at = |l: &str| base.resolve(l).unwrap();
        assert_eq!(at("/x").target, "/x");
        assert_eq!(at("/x").port, 81);
        assert_eq!(at("d").target, "/a/b/d");
        assert_eq!(at("../d?z").target, "/a/d?z");
        assert_eq!(at("?z").target, "/a/b/c?z");
        assert_eq!(at("").target, "/a/b/c?q");
        assert_eq!(at("//o/p").host, "o");
        assert_eq!(at("//o/p").port, 80);
        assert_eq!(at("http://o:5/p#f").target, "/p");
        assert!(base.resolve("https://o/").unwrap().tls);
        assert!(!at("//o/p").tls);
        assert!(base.resolve("mailto:x@y").is_err());
        // From https, a reference keeps the scheme; another origin is another
        // scheme too.
        let secure = Url::parse("https://h/a").unwrap();
        let next = secure.resolve("//o/p").unwrap();
        assert!(next.tls && next.port == 443);
        assert!(secure.resolve("/b").unwrap().tls);
        assert!(!secure.same_origin(&Url::parse("http://h:443/a").unwrap()));
        assert!(secure.same_origin(&secure.resolve("/b").unwrap()));
    }

    #[test]
    fn public_addresses() {
        let public = |s: &str| is_public(s.parse().unwrap());
        for p in [
            "8.8.8.8",
            "1.1.1.1",
            "2606:4700::1111",
            // Next to the ranges refused below, and public.
            "2001:1::1",
            "64:ff9a::1",
        ] {
            assert!(public(p), "{p}");
        }
        for p in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "::",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "2001:db8::1",
            // Ranges that carry an IPv4 address inside: 6to4, NAT64 (the
            // well-known prefix and local use), and Teredo.
            "2002:7f00:1::1",
            "64:ff9b::7f00:1",
            "64:ff9b:1::a00:1",
            "64:ff9b:1:ffff::1",
            "2001::1",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
        ] {
            assert!(!public(p), "{p}");
        }
    }

    #[test]
    fn requests_decode_and_refuse_what_could_split_them() {
        fn enc(method: &str, url: &str, headers: &[(&str, &str, &str)], body: &[u8]) -> Vec<u8> {
            enc_tls(method, url, ["", "", ""], headers, body)
        }
        fn enc_tls(
            method: &str,
            url: &str,
            tls: [&str; 3],
            headers: &[(&str, &str, &str)],
            body: &[u8],
        ) -> Vec<u8> {
            let mut out = Vec::new();
            let mut put = |s: &str| out.extend_from_slice(format!("{}:{s}", s.len()).as_bytes());
            put(method);
            put(url);
            put("30000");
            put("100");
            put("0");
            put("0");
            put(tls[0]);
            put(if tls[1].is_empty() { "0" } else { "1" });
            put(tls[1]);
            put(tls[2]);
            put("1");
            put(&headers.len().to_string());
            for (k, n, v) in headers {
                put(k);
                put(n);
                put(v);
            }
            out.extend_from_slice(body);
            out
        }
        let c = Call::decode(&enc(
            "POST",
            "http://h/x",
            &[("h", "X-A", "1"), ("s", "X-Key", "k")],
            b"body",
        ))
        .unwrap();
        assert_eq!(c.body, b"body");
        assert!(c.headers[1].secret);
        let asked = c.asked();
        assert!(asked.args.contains("X-Key: ***"), "{}", asked.args);
        assert!(asked.args.contains("X-A: 1"), "{}", asked.args);
        let auth = Call::decode(&enc(
            "GET",
            "http://h/",
            &[("h", "Authorization", "Bearer t")],
            b"",
        ))
        .unwrap();
        assert!(!auth.asked().args.contains("Bearer t"));
        let refused =
            |h: &[(&str, &str, &str)]| match Call::decode(&enc("GET", "http://h/", h, b"")) {
                Err(Fail::Invalid(m)) => m,
                other => panic!("{other:?}"),
            };
        assert!(refused(&[("h", "X-A", "a\r\nX-B: b")]).contains("line break"));
        assert!(refused(&[("h", "X A", "a")]).contains("name"));
        assert!(refused(&[("h", "Content-Length", "1")]).contains("itself"));
        assert!(refused(&[("h", "Host", "o")]).contains("itself"));
        assert!(refused(&[("h", "X-A", " a")]).contains("space"));
        assert!(matches!(
            Call::decode(&enc("GE T", "http://h/", &[], b"")),
            Err(Fail::Invalid(_))
        ));
        // A recording keeps the certificates' hashes, and nothing of the
        // client's key; without them, what it keeps is as before TLS.
        let tls = Call::decode(&enc_tls(
            "GET",
            "https://h/",
            ["CA-PEM", "CERT-PEM", "KEY-PEM"],
            &[],
            b"",
        ))
        .unwrap();
        let asked = tls.asked().args;
        assert!(asked.contains("https://h/"), "{asked}");
        assert!(
            asked.contains(&format!(" trust={}", crate::tls::short_hash("CA-PEM"))),
            "{asked}"
        );
        assert!(asked.contains(" client_cert="), "{asked}");
        assert!(!asked.contains("PEM"), "{asked}");
        let plain = Call::decode(&enc("GET", "http://h/", &[], b"")).unwrap();
        assert!(
            plain.asked().args.ends_with("public_only=false\""),
            "{}",
            plain.asked().args
        );
    }
}
