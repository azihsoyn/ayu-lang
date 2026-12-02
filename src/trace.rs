//! Tracing and profiling (SPEC §12.7).
//!
//! Compiled modules call `ayu:trace.enter(site)` and `exit(site)` at the entry
//! and exit of every function while the host has set the global `ayu_trace`.
//! The runner records those calls as [`Event`]s. This module turns them into
//! spans and writes them out: in the Chrome trace event format (for Perfetto),
//! as a per-function profile with folded stacks (for flame graphs), or as
//! OpenTelemetry spans sent over OTLP/HTTP with JSON encoding.

use crate::json::quote;
use crate::runtime::SiteRecord;
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::hash::BuildHasher;
use std::io::{Read, Write};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// One call of `enter` or `exit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub site: u32,
    pub enter: bool,
    /// Nanoseconds since the recording started.
    pub at: u64,
}

/// Trace events of one run.
#[derive(Debug, Clone)]
pub struct Recording {
    started: Instant,
    /// Wall-clock start, for OpenTelemetry timestamps.
    pub start_unix_nanos: u64,
    pub events: Vec<Event>,
}

impl Recording {
    pub fn start() -> Self {
        Recording {
            started: Instant::now(),
            start_unix_nanos: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64),
            events: Vec::new(),
        }
    }

    pub fn record(&mut self, site: u32, enter: bool) {
        let at = self.started.elapsed().as_nanos() as u64;
        self.events.push(Event { site, enter, at });
    }

    pub fn now(&self) -> u64 {
        self.started.elapsed().as_nanos() as u64
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub name: String,
    pub line: usize,
    pub col: usize,
    /// Nanoseconds since the recording started.
    pub start: u64,
    pub end: u64,
    pub parent: Option<usize>,
    /// Set if the span never exited because the program stopped inside it.
    pub error: Option<String>,
}

/// Pairs enter and exit events into spans, in the order they started. Spans
/// still open at `end` (the program stopped) are closed there and marked as
/// errors. The innermost one carries `failure`, the reason it stopped.
pub fn spans(events: &[Event], sites: &[SiteRecord], end: u64, failure: Option<&str>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for e in events {
        if e.enter {
            let site = (e.site as usize).checked_sub(1).and_then(|i| sites.get(i));
            out.push(Span {
                name: site.map_or_else(|| format!("site {}", e.site), |s| s.func.clone()),
                line: site.map_or(0, |s| s.line),
                col: site.map_or(0, |s| s.col),
                start: e.at,
                end: e.at,
                parent: open.last().copied(),
                error: None,
            });
            open.push(out.len() - 1);
        } else if let Some(i) = open.pop() {
            out[i].end = e.at;
        }
    }
    let innermost = open.last().copied();
    for i in open {
        out[i].end = end;
        out[i].error = Some(if Some(i) == innermost {
            failure
                .unwrap_or("the program stopped in this call")
                .to_string()
        } else {
            "the program stopped in a call made from here".to_string()
        });
    }
    out
}

/// The Chrome trace event format, which Perfetto and `chrome://tracing` open.
pub fn chrome_json(spans: &[Span], file: &str) -> String {
    let mut out = String::from("{\"displayTimeUnit\":\"ms\",\"traceEvents\":[");
    for (i, s) in spans.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write!(
            out,
            "{{\"name\":{},\"ph\":\"X\",\"pid\":1,\"tid\":1,\"ts\":{:.3},\"dur\":{:.3},\"args\":{{\"code.filepath\":{},\"code.lineno\":{},\"code.column\":{}{}}}}}",
            quote(&s.name),
            s.start as f64 / 1000.0,
            (s.end - s.start) as f64 / 1000.0,
            quote(file),
            s.line,
            s.col,
            s.error.as_ref().map_or(String::new(), |e| format!(",\"error\":{}", quote(e)))
        )
        .unwrap();
    }
    out.push_str("]}\n");
    out
}

/// Time per function.
pub struct Profile {
    /// A table of the functions that took the most time.
    pub table: String,
    /// Folded stacks (`main;fib;fib 1234`, in microseconds of self time), which
    /// flame graph tools such as inferno, speedscope and `flamegraph.pl` read.
    pub folded: String,
}

pub fn profile(spans: &[Span]) -> Profile {
    let dur = |s: &Span| s.end - s.start;
    let mut child_time = vec![0u64; spans.len()];
    for s in spans {
        if let Some(p) = s.parent {
            child_time[p] += dur(s);
        }
    }
    #[derive(Default)]
    struct Row {
        calls: u64,
        self_ns: u64,
        total_ns: u64,
    }
    let mut rows: HashMap<&str, Row> = HashMap::new();
    let mut folded: BTreeMap<String, u64> = BTreeMap::new();
    let mut paths: Vec<String> = Vec::with_capacity(spans.len());
    for (i, s) in spans.iter().enumerate() {
        let self_ns = dur(s).saturating_sub(child_time[i]);
        // A recursive call's time is already part of its outermost call's total.
        let mut recursive = false;
        let mut p = s.parent;
        while let Some(j) = p {
            if spans[j].name == s.name {
                recursive = true;
                break;
            }
            p = spans[j].parent;
        }
        let row = rows.entry(&s.name).or_default();
        row.calls += 1;
        row.self_ns += self_ns;
        if !recursive {
            row.total_ns += dur(s);
        }
        let path = match s.parent {
            Some(p) => format!("{};{}", paths[p], s.name),
            None => s.name.clone(),
        };
        *folded.entry(path.clone()).or_default() += self_ns;
        paths.push(path);
    }

    let mut rows: Vec<(&str, Row)> = rows.into_iter().collect();
    rows.sort_by(|a, b| b.1.self_ns.cmp(&a.1.self_ns).then(a.0.cmp(b.0)));
    let total: u64 = spans.iter().filter(|s| s.parent.is_none()).map(dur).sum();
    let ms = |ns: u64| format!("{:.3}ms", ns as f64 / 1e6);
    let mut table = format!(
        "profile: {} in {} calls\n{:>12} {:>12} {:>10}  function\n",
        ms(total),
        spans.len(),
        "self",
        "total",
        "calls"
    );
    for (name, r) in rows.iter().take(20) {
        writeln!(
            table,
            "{:>12} {:>12} {:>10}  {name}",
            ms(r.self_ns),
            ms(r.total_ns),
            r.calls
        )
        .unwrap();
    }
    if rows.len() > 20 {
        writeln!(table, "  ... and {} more functions", rows.len() - 20).unwrap();
    }
    let folded = folded
        .into_iter()
        .filter(|(_, ns)| *ns > 0)
        .map(|(path, ns)| format!("{path} {}\n", ns.div_ceil(1000)))
        .collect();
    Profile { table, folded }
}

/// OpenTelemetry spans in the OTLP/JSON encoding.
pub fn otlp_json(spans: &[Span], service: &str, file: &str, start_unix_nanos: u64) -> String {
    let ids = std::collections::hash_map::RandomState::new();
    let trace_id = format!(
        "{:016x}{:016x}",
        ids.hash_one(("trace", 0u8)),
        ids.hash_one(("trace", 1u8))
    );
    let span_id = |i: usize| format!("{:016x}", ids.hash_one(("span", i)));
    let mut out = String::new();
    for (i, s) in spans.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let parent = s.parent.map_or(String::new(), |p| {
            format!(",\"parentSpanId\":\"{}\"", span_id(p))
        });
        let status = s.error.as_ref().map_or(String::new(), |e| {
            format!(",\"status\":{{\"code\":2,\"message\":{}}}", quote(e))
        });
        write!(
            out,
            "{{\"traceId\":\"{trace_id}\",\"spanId\":\"{}\"{parent},\"name\":{},\"kind\":1,\"startTimeUnixNano\":\"{}\",\"endTimeUnixNano\":\"{}\",\"attributes\":[{},{},{}]{status}}}",
            span_id(i),
            quote(&s.name),
            start_unix_nanos + s.start,
            start_unix_nanos + s.end,
            attr_str("code.function", &s.name),
            attr_str("code.filepath", file),
            attr_int("code.lineno", s.line as i64),
        )
        .unwrap();
    }
    format!(
        "{{\"resourceSpans\":[{{\"resource\":{{\"attributes\":[{}]}},\"scopeSpans\":[{{\"scope\":{{\"name\":\"ayu\",\"version\":\"{}\"}},\"spans\":[{out}]}}]}}]}}",
        attr_str("service.name", service),
        env!("CARGO_PKG_VERSION")
    )
}

fn attr_str(key: &str, v: &str) -> String {
    format!(
        "{{\"key\":{},\"value\":{{\"stringValue\":{}}}}}",
        quote(key),
        quote(v)
    )
}

fn attr_int(key: &str, v: i64) -> String {
    format!(
        "{{\"key\":{},\"value\":{{\"intValue\":\"{v}\"}}}}",
        quote(key)
    )
}

/// The OTLP traces endpoint from the standard environment variables, if any.
pub fn otlp_endpoint() -> Option<String> {
    if let Ok(url) = std::env::var("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT")
        && !url.is_empty()
    {
        return Some(url);
    }
    let base = std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
        .ok()
        .filter(|u| !u.is_empty())?;
    Some(format!("{}/v1/traces", base.trim_end_matches('/')))
}

/// Sends an OTLP/JSON payload with HTTP POST. Only plain `http://` is supported,
/// which is what a local collector listens on (port 4318 by default).
pub fn export_otlp(url: &str, body: &str) -> Result<()> {
    if let Ok(p) = std::env::var("OTEL_EXPORTER_OTLP_PROTOCOL")
        && !p.is_empty()
        && p != "http/json"
    {
        bail!("OTEL_EXPORTER_OTLP_PROTOCOL={p} is not supported yet; ayu exports http/json");
    }
    let Some(rest) = url.strip_prefix("http://") else {
        bail!(
            "only http:// OTLP endpoints are supported yet (got {url}); point it at a local collector"
        );
    };
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/v1/traces"),
    };
    let addr = if host.contains(':') {
        host.to_string()
    } else {
        format!("{host}:80")
    };
    let mut stream = std::net::TcpStream::connect(&addr)
        .with_context(|| format!("connecting to the OTLP endpoint {url}"))?;
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let status = response.lines().next().unwrap_or("");
    match status.split_whitespace().nth(1) {
        Some(code) if code.starts_with('2') => Ok(()),
        _ => bail!("the OTLP endpoint {url} answered: {status}"),
    }
}
