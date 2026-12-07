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

use super::Data;
use super::cancel::Interrupt;
use super::memory::{link_take, read_object};
use super::record::{blocking_call, left};
use crate::peers::Peers;
use crate::replay::{Arg, Asked, Outcome};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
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

/// Links `ayu:net.http_send` and `ayu:net.take`.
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
                let peers = caller.data_mut().host().peers();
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
    let mut attrs = vec![("http.request.method", Attr::Str(method.clone()))];
    if let Some(url) = url {
        attrs.push(("server.address", Attr::Str(url.host.clone())));
        attrs.push(("server.port", Attr::Int(i64::from(url.port))));
        attrs.push(("url.scheme", Attr::Str(url.scheme().to_string())));
    }
    let mut error = None;
    if o.ret >= 0 {
        if let Some((status, _)) = netstring(&o.bytes, 0)
            && let Ok(code) = std::str::from_utf8(status).unwrap_or("").parse::<i64>()
        {
            attrs.push(("http.response.status_code", Attr::Int(code)));
            if code >= 400 {
                error = Some(code.to_string());
            }
        }
    } else {
        let kind = o.bytes.split(|b| *b == b'\n').next().unwrap_or_default();
        error = Some(String::from_utf8_lossy(kind).into_owned());
    }
    if let Some(e) = &error {
        attrs.push(("error.type", Attr::Str(e.clone())));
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
            headers,
            body,
        })
    }

    /// What a recording keeps of the call: everything it asked, with the
    /// values of sensitive headers as `***`, the certificates by their hash
    /// (they are public, and long), and never the client's key.
    fn asked(&self) -> Asked {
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
        Asked::new(&[
            Arg::Text(&self.method),
            Arg::Text(&url),
            Arg::Text(&headers.join("\n")),
            Arg::Text(&settings),
        ])
        .wrote(&self.body)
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
        if let Some(peers) = peers {
            peers
                .check_connect(&self.url.host, self.url.port)
                .map_err(Fail::Connect)?;
        }
        // (A timeout too large to add is a year: the host does not trust the
        // guest's contract to have kept it small.)
        let now = Instant::now();
        let deadline = now
            .checked_add(self.timeout)
            .unwrap_or(now + Duration::from_secs(365 * 24 * 3600));
        let mut url = self.url.clone();
        let mut method = self.method.clone();
        let mut headers = self.headers.clone();
        let mut body = self.body.clone();
        let mut hop = 0;
        loop {
            let answer = self.exchange(
                &url,
                &method,
                &headers,
                &body,
                deadline,
                interrupt,
                traceparent,
            )?;
            let redirect = matches!(answer.status, 301 | 302 | 303 | 307 | 308);
            if self.redirects == 0 || !redirect {
                return Ok(answer);
            }
            let locations: Vec<&String> = answer
                .headers
                .iter()
                .filter(|(n, _)| n.eq_ignore_ascii_case("location"))
                .map(|(_, v)| v)
                .collect();
            let location = match locations.as_slice() {
                [] => return Ok(answer),
                [one] => one.as_str(),
                _ => {
                    return Err(Fail::Redirect(format!(
                        "a {} from {} has more than one Location",
                        answer.status, url.host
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
                        "a {} from {} has a Location that is not an http:// or https:// URL",
                        answer.status, url.host
                    )));
                }
            };
            if let Some(peers) = peers {
                peers.check_redirect(&next.host, next.port).map_err(|e| {
                    Fail::Redirect(format!("a {} from {} {e}", answer.status, url.host))
                })?;
            }
            // What was asked inside TLS is not sent on in the clear.
            if url.tls && !next.tls {
                return Err(Fail::Redirect(format!(
                    "a {} from {} is to an http:// URL, and the client does not follow https to http",
                    answer.status, url.host
                )));
            }
            if !url.same_origin(&next) {
                headers.retain(|h| !h.sensitive());
            }
            // A 303 is fetched with GET, and a 301 or 302 after a POST too,
            // as browsers do; a 307 or 308 repeats the request as it was.
            if (answer.status == 303 && method != "HEAD")
                || (matches!(answer.status, 301 | 302) && method == "POST")
            {
                method = "GET".to_string();
                body.clear();
                headers.retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
            }
            url = next;
        }
    }

    /// One request on a connection of its own, and its response.
    #[allow(clippy::too_many_arguments)]
    fn exchange(
        &self,
        url: &Url,
        method: &str,
        headers: &[Header],
        body: &[u8],
        deadline: Instant,
        interrupt: &Interrupt,
        traceparent: Option<&str>,
    ) -> Result<Answer, Fail> {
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
        if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("Connection: close\r\n\r\n");
        let mut io = Io {
            stream,
            tls,
            deadline,
            interrupt,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            unclean: false,
        };
        if io.tls.is_some() {
            io.handshake(&url.host)?;
        }
        let mut out = head.into_bytes();
        out.extend_from_slice(body);
        io.write_all(&out, &url.host)?;
        read_response(&mut io, method == "HEAD", self.max_body, &url.host)
    }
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
}

impl Io<'_> {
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
    loop {
        let mut used = 0;
        let status_line = io.line(&mut used, host)?;
        let status = status_of(&status_line, host)?;
        let headers = read_headers(io, &mut used, host)?;
        if status == 101 {
            return Err(protocol(format!(
                "{host} answered 101 (switching protocols), which was not asked for"
            )));
        }
        if status < 200 {
            continue;
        }
        let no_body = head_only || status == 204 || status == 304;
        let body = if no_body {
            Vec::new()
        } else {
            read_body(io, &headers, max_body, host)?
        };
        return Ok(Answer {
            status,
            headers,
            body,
        });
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

fn too_large(host: &str, max: usize) -> Fail {
    Fail::TooLarge(format!(
        "the body of the response from {host} is larger than {max} bytes (max_body)"
    ))
}

/// The body: by `Content-Length`, in chunks, or to the end. A response
/// with both, more than one length, or another coding, is refused: two
/// readers could take it for different bodies.
fn read_body(
    io: &mut Io,
    headers: &[(String, String)],
    max: usize,
    host: &str,
) -> Result<Vec<u8>, Fail> {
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
        return read_chunked(io, max, host);
    }
    match lengths.as_slice() {
        [] => {
            let mut out = io.buf[io.pos..].to_vec();
            io.pos = io.buf.len();
            while io.fill(host)? {
                out.extend_from_slice(&io.buf[io.pos..]);
                io.pos = io.buf.len();
                if out.len() > max {
                    return Err(too_large(host, max));
                }
            }
            if out.len() > max {
                return Err(too_large(host, max));
            }
            if io.unclean {
                return Err(Fail::Io(format!(
                    "{host} ended the TLS connection without close_notify, so the body, read to the end, may have been cut short"
                )));
            }
            Ok(out)
        }
        [one] => {
            if one.is_empty() || one.len() > 19 || !one.bytes().all(|c| c.is_ascii_digit()) {
                return Err(protocol(format!(
                    "the response from {host} has a Content-Length that is not a number"
                )));
            }
            let n: u64 = one.parse().unwrap_or(u64::MAX);
            if n > max as u64 {
                return Err(too_large(host, max));
            }
            io.take(n as usize, host)
        }
        _ => Err(protocol(format!(
            "the response from {host} has more than one Content-Length"
        ))),
    }
}

fn read_chunked(io: &mut Io, max: usize, host: &str) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::new();
    let mut used = 0;
    loop {
        let line = io.line(&mut used, host)?;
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
        let size = usize::from_str_radix(std::str::from_utf8(size_text).unwrap(), 16)
            .map_err(|_| protocol("a chunk's size is too large"))?;
        if size == 0 {
            // Trailers, which are not kept, up to the blank line.
            loop {
                let t = io.line(&mut used, host)?;
                if t.is_empty() {
                    return Ok(out);
                }
                header_of(&t, host)?;
            }
        }
        if out.len() + size > max {
            return Err(too_large(host, max));
        }
        out.extend_from_slice(&io.take(size, host)?);
        if io.take(2, host)? != b"\r\n" {
            return Err(protocol(format!(
                "a chunk from {host} is not followed by CR LF"
            )));
        }
        // A chunk's size line counts towards nothing but itself.
        used = 0;
    }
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
