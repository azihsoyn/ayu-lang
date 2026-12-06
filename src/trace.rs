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

/// Trace events of one thread of a run. The recording of the thread that made
/// the call also holds those of the tasks it spawned, in `threads`.
#[derive(Debug, Clone)]
pub struct Recording {
    started: Instant,
    /// Wall-clock start, for OpenTelemetry timestamps.
    pub start_unix_nanos: u64,
    /// What the run's trace id and its spans' ids are made from (see
    /// [`trace_id`] and [`span_id`]), shared by its threads, so that a log
    /// line names the spans that are exported.
    pub seed: u64,
    pub events: Vec<Event>,
    /// 0 for the thread that made the call; spawned tasks have their wasi-threads id.
    pub tid: u32,
    /// For a spawned task: the thread that spawned it, and the span that was
    /// open there (its index among that thread's spans), if any.
    pub parent: Option<(u32, Option<usize>)>,
    /// The recordings of spawned tasks, collected when the run ends.
    pub threads: Vec<Recording>,
    /// For a spawned task: when its thread ended, and why it failed, if it did.
    pub ended: Option<u64>,
    pub failure: Option<String>,
    /// Indices of the spans open now, innermost last.
    open: Vec<usize>,
    entered: usize,
}

impl Recording {
    pub fn start() -> Self {
        Recording {
            started: Instant::now(),
            start_unix_nanos: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64),
            seed: std::collections::hash_map::RandomState::new().hash_one("trace"),
            events: Vec::new(),
            tid: 0,
            parent: None,
            threads: Vec::new(),
            ended: None,
            failure: None,
            open: Vec::new(),
            entered: 0,
        }
    }

    /// A recording for task `tid`, spawned from the span open in this one now.
    /// It shares this recording's clock.
    pub fn spawned(&self, tid: u32) -> Recording {
        Recording {
            events: Vec::new(),
            tid,
            parent: Some((self.tid, self.open.last().copied())),
            threads: Vec::new(),
            ended: None,
            failure: None,
            open: Vec::new(),
            entered: 0,
            ..*self
        }
    }

    pub fn record(&mut self, site: u32, enter: bool) {
        let at = self.started.elapsed().as_nanos() as u64;
        self.events.push(Event { site, enter, at });
        if enter {
            self.open.push(self.entered);
            self.entered += 1;
        } else {
            self.open.pop();
        }
    }

    pub fn now(&self) -> u64 {
        self.started.elapsed().as_nanos() as u64
    }

    /// The trace id and the id of a span open now: the innermost, or with
    /// `up` the one `up` calls out from it (a log line names the function
    /// that called `log_info`, not `log_info`).
    pub fn current_ids(&self, up: usize) -> Option<(String, String)> {
        let open = *self.open.iter().rev().nth(up).or(self.open.last())?;
        Some((trace_id(self.seed), span_id(self.seed, self.tid, open)))
    }
}

/// A run's trace id: 32 hex digits.
pub fn trace_id(seed: u64) -> String {
    format!("{:016x}{:016x}", mix(seed ^ 0x7472), mix(seed ^ 0x6163))
}

/// The id of span `seq` of thread `tid` (its place among that thread's
/// spans, in the order they started): 16 hex digits, never all zeros.
pub fn span_id(seed: u64, tid: u32, seq: usize) -> String {
    let id = mix(seed ^ mix(((tid as u64) << 40) ^ seq as u64 ^ 0x5370_616e));
    format!("{:016x}", id.max(1))
}

/// splitmix64's finalizer.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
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
    /// The thread the span ran on: 0 for the thread that made the call. A
    /// task's first span has its parent on the thread that spawned it.
    pub tid: u32,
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
                tid: 0,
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

/// The spans of a whole run: the calling thread's, then each spawned task's,
/// with a task's first spans parented to the span that spawned it.
pub fn all_spans(
    rec: &Recording,
    sites: &[SiteRecord],
    end: u64,
    failure: Option<&str>,
) -> Vec<Span> {
    let mut out = spans(&rec.events, sites, end, failure);
    let mut offsets: HashMap<u32, usize> = HashMap::from([(rec.tid, 0)]);
    let mut threads: Vec<&Recording> = rec.threads.iter().collect();
    // A task's id is larger than the id of the thread that spawned it.
    threads.sort_by_key(|t| t.tid);
    for t in threads {
        let base = out.len();
        offsets.insert(t.tid, base);
        let parent = t
            .parent
            .and_then(|(ptid, span)| Some(offsets.get(&ptid)? + span?));
        let t_end = t.ended.unwrap_or(end);
        for mut s in spans(&t.events, sites, t_end, t.failure.as_deref()) {
            s.tid = t.tid;
            s.parent = s.parent.map(|p| p + base).or(parent);
            out.push(s);
        }
    }
    out
}

/// The Chrome trace event format, which Perfetto and `chrome://tracing` open.
/// Each thread is a track, and an arrow leads from a span to each task it spawned.
pub fn chrome_json(spans: &[Span], file: &str) -> String {
    let mut out = String::from("{\"displayTimeUnit\":\"ms\",\"traceEvents\":[");
    let mut tids: Vec<u32> = spans.iter().map(|s| s.tid).collect();
    tids.sort_unstable();
    tids.dedup();
    for tid in &tids {
        let name = if *tid == 0 {
            "main".to_string()
        } else {
            format!("task {tid}")
        };
        write!(
            out,
            "{{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":1,\"tid\":{tid},\"args\":{{\"name\":{}}}}},",
            quote(&name)
        )
        .unwrap();
    }
    for (i, s) in spans.iter().enumerate() {
        if let Some(p) = s.parent
            && spans[p].tid != s.tid
        {
            write!(
                out,
                "{{\"name\":\"spawn\",\"cat\":\"spawn\",\"ph\":\"s\",\"id\":{i},\"pid\":1,\"tid\":{},\"ts\":{:.3}}},{{\"name\":\"spawn\",\"cat\":\"spawn\",\"ph\":\"f\",\"bp\":\"e\",\"id\":{i},\"pid\":1,\"tid\":{},\"ts\":{:.3}}},",
                spans[p].tid,
                s.start as f64 / 1000.0,
                s.tid,
                s.start as f64 / 1000.0,
            )
            .unwrap();
        }
    }
    for (i, s) in spans.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write!(
            out,
            "{{\"name\":{},\"ph\":\"X\",\"pid\":1,\"tid\":{},\"ts\":{:.3},\"dur\":{:.3},\"args\":{{\"code.filepath\":{},\"code.lineno\":{},\"code.column\":{}{}}}}}",
            quote(&s.name),
            s.tid,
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
    // Self time subtracts only children on the same thread: a spawned task
    // runs alongside the span that spawned it.
    let mut child_time = vec![0u64; spans.len()];
    for s in spans {
        if let Some(p) = s.parent
            && spans[p].tid == s.tid
        {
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
    let mut threads: Vec<u32> = spans.iter().map(|s| s.tid).collect();
    threads.sort_unstable();
    threads.dedup();
    let on_threads = if threads.len() > 1 {
        format!(
            " on {} threads (times add up across threads, so they can exceed the run)",
            threads.len()
        )
    } else {
        String::new()
    };
    let mut table = format!(
        "profile: {} in {} calls{on_threads}\n{:>12} {:>12} {:>10}  function\n",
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
/// What a run spent on one pattern a performance lint rule found (see
/// `lint::Watch`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cost {
    /// Calls of the function the pattern is in.
    pub calls: u64,
    /// Calls of the callee made inside them, in all and at most in one.
    pub inner: u64,
    pub most: u64,
    /// Time spent: in the callee's calls, or with no callee, in the
    /// function's own code (its self time).
    pub ns: u64,
}

/// Measures the calls of `callee` inside each call of `func` (at any depth,
/// as `map` calls the function it is given; not inside a nested call of
/// `func`, which is measured for itself), or with no callee, `func`'s self
/// time. Names are compared without type arguments.
pub fn cost(spans: &[Span], func: &str, callee: Option<&str>) -> Cost {
    let base = |n: &str| n.split('[').next().unwrap_or(n).to_string();
    let names: Vec<String> = spans.iter().map(|s| base(&s.name)).collect();
    let dur = |s: &Span| s.end - s.start;
    // The innermost call of `func` around each span (the span itself counts).
    let mut owner: Vec<Option<usize>> = Vec::with_capacity(spans.len());
    for (i, s) in spans.iter().enumerate() {
        let o = if names[i] == func {
            Some(i)
        } else {
            s.parent
                .filter(|p| spans[*p].tid == s.tid)
                .and_then(|p| owner[p])
        };
        owner.push(o);
    }
    let mut c = Cost::default();
    let mut per_call: HashMap<usize, u64> = HashMap::new();
    let mut child_time: HashMap<usize, u64> = HashMap::new();
    for (i, s) in spans.iter().enumerate() {
        if names[i] == func {
            c.calls += 1;
        }
        match callee {
            Some(callee) => {
                // Only the outermost call of the callee counts its time.
                let outer = s.parent.is_none_or(|p| names[p] != callee);
                if names[i] == callee
                    && outer
                    && let Some(o) = s.parent.and_then(|p| owner[p])
                {
                    c.inner += 1;
                    c.ns += dur(s);
                    *per_call.entry(o).or_default() += 1;
                }
            }
            None => {
                if let Some(p) = s.parent
                    && names[p] == func
                    && spans[p].tid == s.tid
                {
                    *child_time.entry(p).or_default() += dur(s);
                }
            }
        }
    }
    if callee.is_none() {
        c.ns = spans
            .iter()
            .enumerate()
            .filter(|(i, _)| names[*i] == func)
            .map(|(i, s)| dur(s).saturating_sub(child_time.get(&i).copied().unwrap_or(0)))
            .sum();
    }
    c.most = per_call.values().copied().max().unwrap_or(0);
    c
}

/// The time of the whole run: its outermost spans, on the calling thread.
pub fn run_time(spans: &[Span]) -> u64 {
    spans
        .iter()
        .filter(|s| s.parent.is_none() && s.tid == 0)
        .map(|s| s.end - s.start)
        .sum()
}

/// The spans as OTLP/JSON. Their ids come from `seed` (the recording's), as
/// those of log lines do: a thread's spans are together in `spans`, in the
/// order they started.
pub fn otlp_json(
    spans: &[Span],
    service: &str,
    file: &str,
    start_unix_nanos: u64,
    seed: u64,
) -> String {
    let trace_id = trace_id(seed);
    let mut seqs = Vec::with_capacity(spans.len());
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for s in spans {
        let n = counts.entry(s.tid).or_default();
        seqs.push(*n);
        *n += 1;
    }
    let span_id = |i: usize| span_id(seed, spans[i].tid, seqs[i]);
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
            "{{\"traceId\":\"{trace_id}\",\"spanId\":\"{}\"{parent},\"name\":{},\"kind\":1,\"startTimeUnixNano\":\"{}\",\"endTimeUnixNano\":\"{}\",\"attributes\":[{},{},{},{}]{status}}}",
            span_id(i),
            quote(&s.name),
            start_unix_nanos + s.start,
            start_unix_nanos + s.end,
            attr_str("code.function", &s.name),
            attr_str("code.filepath", file),
            attr_int("code.lineno", s.line as i64),
            attr_int("thread.id", s.tid as i64),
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
