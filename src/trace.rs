//! Tracing and profiling (SPEC §12.7).
//!
//! Compiled modules call `ayu:trace.enter(site)` and `exit(site)` at the entry
//! and exit of every function while the host has set the global `ayu_trace`
//! and the program has not turned tracing off (see [`TraceControl`]).
//! The runner records those calls as [`Event`]s. This module turns them into
//! spans and writes them out: in the Chrome trace event format (for Perfetto),
//! as a per-function profile with folded stacks (for flame graphs), or as
//! OpenTelemetry spans sent over OTLP/HTTP with JSON encoding.

use crate::json::quote;
use crate::runtime::SiteRecord;
use crate::semconv::{Name, Otel, Version};
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::hash::BuildHasher;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// One call of `enter` or `exit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub site: u32,
    pub enter: bool,
    /// Nanoseconds since the recording started.
    pub at: u64,
}

/// What the program decides about its trace at run time, shared by every
/// thread of a run (SPEC §12.7, "Turning tracing on and off"): whether
/// tracing is on, and the share of traces kept. Only the program changes it,
/// through `set_tracing` and `set_trace_sampling`; the host never does on
/// its own.
///
/// A thread notices a change at its next trace point: each thread keeps the
/// `epoch` it last saw, and a new one means tracing was turned off since
/// then, so the spans it had open ended at `off_at` (see
/// [`Recording::record`]).
#[derive(Debug)]
pub struct TraceControl {
    started: Instant,
    on: AtomicBool,
    /// How many times `on` has changed.
    epoch: AtomicU64,
    /// When tracing was last turned off, in nanoseconds since `started`.
    off_at: AtomicU64,
    /// A trace is kept if its sampling key is below this, or it is `u64::MAX`.
    threshold: AtomicU64,
    /// Held while a change is made, so that the guest's cell (see
    /// `codegen::TRACE_OFF`) and `on` end up agreeing.
    pub changing: Mutex<()>,
}

impl TraceControl {
    fn new(started: Instant) -> Self {
        TraceControl {
            started,
            on: AtomicBool::new(true),
            epoch: AtomicU64::new(0),
            off_at: AtomicU64::new(0),
            threshold: AtomicU64::new(threshold(sampler_ratio())),
            changing: Mutex::new(()),
        }
    }

    /// Turns tracing on or off; whether that changed it.
    pub fn set_on(&self, on: bool) -> bool {
        if self.on.swap(on, Ordering::SeqCst) == on {
            return false;
        }
        if !on {
            let now = self.started.elapsed().as_nanos() as u64;
            self.off_at.store(now, Ordering::SeqCst);
        }
        self.epoch.fetch_add(1, Ordering::SeqCst);
        true
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Acquire)
    }

    /// Keeps `ratio` of the traces that start from now on (0 to 1).
    pub fn set_ratio(&self, ratio: f64) {
        self.threshold.store(threshold(ratio), Ordering::Relaxed);
    }

    pub fn ratio(&self) -> f64 {
        match self.threshold.load(Ordering::Relaxed) {
            u64::MAX => 1.0,
            t => t as f64 / TWO_64,
        }
    }

    fn keeps(&self, key: u64) -> bool {
        let t = self.threshold.load(Ordering::Relaxed);
        t == u64::MAX || key < t
    }
}

const TWO_64: f64 = 18_446_744_073_709_551_616.0;

fn threshold(ratio: f64) -> u64 {
    if ratio >= 1.0 {
        u64::MAX
    } else if ratio > 0.0 {
        (ratio * TWO_64) as u64
    } else {
        0
    }
}

/// The share of traces kept at the start, from the standard
/// `OTEL_TRACES_SAMPLER` (and `OTEL_TRACES_SAMPLER_ARG`): `always_off` keeps
/// none, `traceidratio` and `parentbased_traceidratio` the ratio given (1 if
/// it is missing or not a number from 0 to 1), anything else all.
fn sampler_ratio() -> f64 {
    let sampler = std::env::var("OTEL_TRACES_SAMPLER").unwrap_or_default();
    match sampler.trim() {
        "always_off" | "parentbased_always_off" => 0.0,
        "traceidratio" | "parentbased_traceidratio" => std::env::var("OTEL_TRACES_SAMPLER_ARG")
            .ok()
            .and_then(|a| a.trim().parse::<f64>().ok())
            .filter(|r| (0.0..=1.0).contains(r))
            .unwrap_or(1.0),
        _ => 1.0,
    }
}

/// Where a spawned task's outermost spans belong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// To no trace: each starts a trace of its own.
    None,
    /// To the trace of the span that spawned the task (its key).
    Span(u64),
    /// To a trace that is not kept: they are not kept either.
    Dropped,
}

/// Trace events of one thread of a run. The recording of the thread that made
/// the call also holds those of the tasks it spawned, in `threads`.
#[derive(Debug, Clone)]
pub struct Recording {
    started: Instant,
    /// Wall-clock start, for OpenTelemetry timestamps.
    pub start_unix_nanos: u64,
    /// What the run's trace ids and their spans' ids are made from (see
    /// [`trace_key`] and [`span_id`]), shared by its threads, so that a log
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
    /// What the program decided, shared by the run's threads.
    pub control: Arc<TraceControl>,
    /// The control's epoch when this thread last looked.
    epoch: u64,
    /// How deep the thread is in calls that are not kept: those of a trace
    /// that was not sampled.
    dropped: usize,
    /// Where this task's next outermost span belongs.
    link: Link,
    /// The outermost spans before this index belong to `parent`'s trace;
    /// once tracing has been turned off, later ones start traces of their own.
    linked_until: usize,
    /// The key of the trace the open spans belong to.
    trace: u64,
    /// This thread's name in the spawn tree (`0`, `0.1`, ...), the same in a
    /// replay, and how many traces have started on it: what decides which
    /// are sampled.
    name: String,
    roots: u64,
    /// What the host said of some of this thread's spans: an HTTP client
    /// call's (see [`Recording::annotate_client`]), by the span's place
    /// among the thread's spans.
    pub notes: Vec<(usize, ClientNote)>,
}

/// An attribute's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attr {
    Str(String),
    Int(i64),
}

/// A span that is an HTTP client call (SPEC §13.6, "The client"): kind
/// `CLIENT`, named by the method, with OpenTelemetry's HTTP client
/// attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientNote {
    pub name: String,
    pub attrs: Vec<(crate::semconv::Name, Attr)>,
    /// What went wrong, if anything: the span's status is an error then.
    pub error: Option<String>,
}

impl Recording {
    pub fn start() -> Self {
        let started = Instant::now();
        let seed = std::collections::hash_map::RandomState::new().hash_one("trace");
        Recording {
            started,
            start_unix_nanos: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64),
            seed,
            events: Vec::new(),
            tid: 0,
            parent: None,
            threads: Vec::new(),
            ended: None,
            failure: None,
            open: Vec::new(),
            entered: 0,
            control: Arc::new(TraceControl::new(started)),
            epoch: 0,
            dropped: 0,
            link: Link::None,
            linked_until: usize::MAX,
            trace: seed,
            name: "0".to_string(),
            roots: 0,
            notes: Vec::new(),
        }
    }

    /// A recording for task `tid`, named `name`, spawned from the span open
    /// in this one now. It shares this recording's clock and control.
    pub fn spawned(&self, tid: u32, name: &str) -> Recording {
        let epoch = self.control.epoch.load(Ordering::Acquire);
        // Spans this thread has open but has not seen end (tracing was
        // turned off since) are no parents.
        let (parent, link) = if epoch != self.epoch {
            (None, Link::None)
        } else if self.dropped > 0 {
            (None, Link::Dropped)
        } else if let Some(&open) = self.open.last() {
            (Some((self.tid, Some(open))), Link::Span(self.trace))
        } else {
            (None, Link::None)
        };
        Recording {
            started: self.started,
            start_unix_nanos: self.start_unix_nanos,
            seed: self.seed,
            events: Vec::new(),
            tid,
            parent,
            threads: Vec::new(),
            ended: None,
            failure: None,
            open: Vec::new(),
            entered: 0,
            control: self.control.clone(),
            epoch,
            dropped: 0,
            link,
            linked_until: usize::MAX,
            trace: self.seed,
            name: name.to_string(),
            roots: 0,
            notes: Vec::new(),
        }
    }

    /// A trace point's `enter` or `exit`.
    ///
    /// While tracing is on, every call of a kept trace is recorded. A span
    /// with no span open around it on its thread (nor, for a task's, on the
    /// thread that spawned it) starts a trace, and the sampler decides there
    /// whether the whole trace is kept, so a sampled trace is kept whole or
    /// not at all. Turning tracing off ends the spans open on every thread
    /// at that moment, and starts no more: the guest stops calling (see
    /// `codegen::TRACE_OFF`), so a thread catches up at its next call after
    /// tracing is turned on again, or when the run ends.
    pub fn record(&mut self, site: u32, enter: bool) {
        let epoch = self.control.epoch.load(Ordering::Acquire);
        if epoch != self.epoch {
            self.settle(epoch);
        }
        let at = self.now();
        if !enter {
            if self.dropped > 0 {
                self.dropped -= 1;
            } else if self.open.pop().is_some() {
                self.events.push(Event { site, enter, at });
            }
            // Otherwise the call began before tracing was turned off.
            return;
        }
        if !self.control.is_on() {
            return;
        }
        if self.dropped > 0 {
            self.dropped += 1;
            return;
        }
        if self.open.is_empty() {
            match self.link {
                Link::Dropped => {
                    self.dropped = 1;
                    return;
                }
                Link::Span(trace) => self.trace = trace,
                Link::None => {
                    let key = mix(fnv(self.name.as_bytes()) ^ mix(self.roots));
                    self.roots += 1;
                    if !self.control.keeps(key) {
                        self.dropped = 1;
                        return;
                    }
                    self.trace = trace_key(self.seed, self.tid, self.entered);
                }
            }
        }
        self.events.push(Event { site, enter, at });
        self.open.push(self.entered);
        self.entered += 1;
    }

    /// Catches up with the control: tracing was turned off (and perhaps on
    /// again) since this thread last looked, so the spans it has open ended
    /// then, and a task's later spans no longer belong to its parent's trace.
    fn settle(&mut self, epoch: u64) {
        let ends = self.ends();
        self.events.extend(ends);
        self.open.clear();
        self.dropped = 0;
        self.link = Link::None;
        self.linked_until = self.linked_until.min(self.entered);
        self.epoch = epoch;
    }

    /// The exits of the spans open now, at the time tracing was last turned
    /// off (not before this thread's last event).
    fn ends(&self) -> Vec<Event> {
        let off = self.control.off_at.load(Ordering::SeqCst);
        let at = off.max(self.events.last().map_or(0, |e| e.at));
        let end = Event {
            site: 0,
            enter: false,
            at,
        };
        vec![end; self.open.len()]
    }

    /// The events, with the ends of the spans that tracing being turned off
    /// ended when this thread had not looked since.
    fn settled_events(&self) -> std::borrow::Cow<'_, [Event]> {
        if self.open.is_empty() || self.control.epoch.load(Ordering::Acquire) == self.epoch {
            return std::borrow::Cow::Borrowed(&self.events);
        }
        let mut events = self.events.clone();
        events.extend(self.ends());
        std::borrow::Cow::Owned(events)
    }

    pub fn now(&self) -> u64 {
        self.started.elapsed().as_nanos() as u64
    }

    /// Says that the span open now is an HTTP client call.
    pub fn annotate_client(&mut self, note: ClientNote) {
        if self.control.epoch.load(Ordering::Acquire) != self.epoch {
            return;
        }
        if let Some(&open) = self.open.last() {
            self.notes.push((open, note));
        }
    }

    /// The trace id and the id of a span open now: the innermost, or with
    /// `up` the one `up` calls out from it (a log line names the function
    /// that called `log_info`, not `log_info`).
    pub fn current_ids(&self, up: usize) -> Option<(String, String)> {
        if self.control.epoch.load(Ordering::Acquire) != self.epoch {
            return None;
        }
        let open = *self.open.iter().rev().nth(up).or(self.open.last())?;
        Some((trace_id(self.trace), span_id(self.seed, self.tid, open)))
    }
}

/// The key of the trace whose first span is span `seq` of thread `tid`:
/// what its id is made from (see [`trace_id`]). The first span of the
/// thread that made the call has the run's seed, so a run traced from start
/// to end is one trace, with the id it always had.
pub fn trace_key(seed: u64, tid: u32, seq: usize) -> u64 {
    if tid == 0 && seq == 0 {
        seed
    } else {
        mix(seed ^ mix(((tid as u64) << 40) ^ seq as u64 ^ 0x5472_6163))
    }
}

/// FNV-1a, for a thread's name.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
    })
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
    /// Set if the span is an HTTP client call.
    pub client: Option<ClientNote>,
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
                client: None,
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
    let mut out = spans(&rec.settled_events(), sites, end, failure);
    noted(&mut out, 0, rec);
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
        let events = t.settled_events();
        for (seq, mut s) in spans(&events, sites, t_end, t.failure.as_deref())
            .into_iter()
            .enumerate()
        {
            s.tid = t.tid;
            let linked = parent.filter(|_| seq < t.linked_until);
            s.parent = s.parent.map(|p| p + base).or(linked);
            out.push(s);
        }
        noted(&mut out, base, t);
    }
    out
}

/// Puts the notes of `rec`, whose spans start at `base` in `out`, on them.
fn noted(out: &mut [Span], base: usize, rec: &Recording) {
    for (seq, note) in &rec.notes {
        if let Some(s) = out.get_mut(base + seq) {
            s.client = Some(note.clone());
        }
    }
}

/// The Chrome trace event format, which Perfetto and `chrome://tracing` open.
/// Each thread is a track, and an arrow leads from a span to each task it spawned.
pub fn chrome_json(spans: &[Span], file: &str) -> String {
    let events = chrome_events(1, spans, file, 0);
    format!(
        "{{\"displayTimeUnit\":\"ms\",\"traceEvents\":[{}]}}\n",
        events.join(",")
    )
}

/// The traced runs of tests (`ayu test --trace`, SPEC §12.2) in the Chrome
/// trace event format: each run is a process of its own, named by the
/// test, and they are placed by when they ran. Each run comes with its
/// package's path. A failed run's span says where it failed, as the
/// OTLP export does, not with what values.
pub fn chrome_tests_json(runs: &[(String, TestRun)]) -> String {
    let start = runs
        .iter()
        .map(|(_, r)| r.start_unix_nanos)
        .min()
        .unwrap_or(0);
    let mut events = Vec::new();
    for (i, (file, run)) in runs.iter().enumerate() {
        let pid = i + 1;
        let name = if run.failed {
            format!("{} (failed)", run.name)
        } else {
            run.name.clone()
        };
        events.push(format!(
            "{{\"name\":\"process_name\",\"ph\":\"M\",\"pid\":{pid},\"args\":{{\"name\":{}}}}}",
            quote(&name)
        ));
        events.push(format!(
            "{{\"name\":\"process_sort_index\",\"ph\":\"M\",\"pid\":{pid},\"args\":{{\"sort_index\":{pid}}}}}"
        ));
        events.extend(chrome_events(
            pid,
            &run.spans,
            file,
            run.start_unix_nanos - start,
        ));
    }
    format!(
        "{{\"displayTimeUnit\":\"ms\",\"traceEvents\":[{}]}}\n",
        events.join(",")
    )
}

/// The events of one process: its threads' names, the arrows to the tasks
/// spawned, and the spans, `offset` nanoseconds later than they started.
fn chrome_events(pid: usize, spans: &[Span], file: &str, offset: u64) -> Vec<String> {
    let at = |t: u64| (t + offset) as f64 / 1000.0;
    let mut out = Vec::new();
    let mut tids: Vec<u32> = spans.iter().map(|s| s.tid).collect();
    tids.sort_unstable();
    tids.dedup();
    for tid in &tids {
        let name = if *tid == 0 {
            "main".to_string()
        } else {
            format!("task {tid}")
        };
        out.push(format!(
            "{{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":{pid},\"tid\":{tid},\"args\":{{\"name\":{}}}}}",
            quote(&name)
        ));
    }
    for (i, s) in spans.iter().enumerate() {
        if let Some(p) = s.parent
            && spans[p].tid != s.tid
        {
            out.push(format!(
                "{{\"name\":\"spawn\",\"cat\":\"spawn\",\"ph\":\"s\",\"id\":{i},\"pid\":{pid},\"tid\":{},\"ts\":{:.3}}},{{\"name\":\"spawn\",\"cat\":\"spawn\",\"ph\":\"f\",\"bp\":\"e\",\"id\":{i},\"pid\":{pid},\"tid\":{},\"ts\":{:.3}}}",
                spans[p].tid,
                at(s.start),
                s.tid,
                at(s.start),
            ));
        }
    }
    for s in spans {
        out.push(format!(
            "{{\"name\":{},\"ph\":\"X\",\"pid\":{pid},\"tid\":{},\"ts\":{:.3},\"dur\":{:.3},\"args\":{{{}:{},{}:{},\"code.column\":{}{}}}}}",
            quote(&s.name),
            s.tid,
            at(s.start),
            (s.end - s.start) as f64 / 1000.0,
            // The Chrome trace is not OpenTelemetry's; its arguments keep
            // the names they had.
            quote(Name::CodeFile.key(Version::V1_26).unwrap_or_default()),
            quote(file),
            quote(Name::CodeLine.key(Version::V1_26).unwrap_or_default()),
            s.line,
            s.col,
            s.error.as_ref().map_or(String::new(), |e| format!(",\"error\":{}", quote(e)))
                + &s.client.as_ref().map_or(String::new(), |c| {
                    c.attrs
                        .iter()
                        .filter_map(|(k, v)| Some((k.key(Version::V1_26)?, v)))
                        .map(|(k, v)| match v {
                            Attr::Str(t) => format!(",{}:{}", quote(k), quote(t)),
                            Attr::Int(n) => format!(",{}:{n}", quote(k)),
                        })
                        .collect()
                })
        ));
    }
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
/// order they started, after those of the thread that spawned it. Each span
/// without a parent starts a trace (see [`trace_key`]).
pub fn otlp_json(
    spans: &[Span],
    service: &str,
    file: &str,
    start_unix_nanos: u64,
    seed: u64,
    otel: Otel,
) -> String {
    // Each attribute under each key the program's version writes it as.
    let attr = |name: Name, v: &Attr| -> String {
        otel.keys(name)
            .into_iter()
            .map(|k| match v {
                Attr::Str(t) => format!(",{}", attr_str(k, t)),
                Attr::Int(n) => format!(",{}", attr_int(k, *n)),
            })
            .collect()
    };
    let mut seqs = Vec::with_capacity(spans.len());
    let mut counts: HashMap<u32, usize> = HashMap::new();
    let mut traces: Vec<String> = Vec::with_capacity(spans.len());
    for (i, s) in spans.iter().enumerate() {
        let n = counts.entry(s.tid).or_default();
        seqs.push(*n);
        *n += 1;
        // A parent comes before its children.
        let trace = match s.parent.filter(|p| *p < i) {
            Some(p) => traces[p].clone(),
            None => trace_id(trace_key(seed, s.tid, seqs[i])),
        };
        traces.push(trace);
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
        let failed = s
            .error
            .as_ref()
            .or(s.client.as_ref().and_then(|c| c.error.as_ref()));
        let status = failed.map_or(String::new(), |e| {
            format!(",\"status\":{{\"code\":2,\"message\":{}}}", quote(e))
        });
        // An HTTP client call is a span of kind CLIENT (3), named by its
        // method, with its attributes after the code's.
        let (name, kind, extra) = match &s.client {
            Some(c) => {
                let attrs: String = c.attrs.iter().map(|(k, v)| attr(*k, v)).collect();
                (c.name.as_str(), 3, attrs)
            }
            None => (s.name.as_str(), 1, String::new()),
        };
        write!(
            out,
            "{{\"traceId\":\"{}\",\"spanId\":\"{}\"{parent},\"name\":{},\"kind\":{kind},\"startTimeUnixNano\":\"{}\",\"endTimeUnixNano\":\"{}\",\"attributes\":[{}{extra}]{status}}}",
            traces[i],
            span_id(i),
            quote(name),
            start_unix_nanos + s.start,
            start_unix_nanos + s.end,
            [
                attr(Name::CodeFunction, &Attr::Str(s.name.clone())),
                attr(Name::CodeFile, &Attr::Str(file.to_string())),
                attr(Name::CodeLine, &Attr::Int(s.line as i64)),
                attr(Name::ThreadId, &Attr::Int(s.tid as i64)),
            ]
            .concat()
            .trim_start_matches(','),
        )
        .unwrap();
    }
    format!(
        "{{\"resourceSpans\":[{{\"resource\":{{\"attributes\":[{}]}},\"scopeSpans\":[{{\"scope\":{{\"name\":\"ayu\",\"version\":\"{}\"}},\"spans\":[{out}],\"schemaUrl\":{schema}}}],\"schemaUrl\":{schema}}}]}}",
        attr(Name::ServiceName, &Attr::Str(service.to_string())).trim_start_matches(','),
        env!("CARGO_PKG_VERSION"),
        schema = quote(&otel.version.schema_url()),
    )
}

/// One traced run of a test or a case, for [`otlp_test_json`], or of a
/// bench, for [`otlp_bench_json`].
#[derive(Debug, Clone)]
pub struct TestRun {
    /// The test's name; a case's is `test / case`.
    pub name: String,
    /// What its code did, from [`all_spans`]. A failure marks the call it
    /// stopped in, never with the failure's text.
    pub spans: Vec<Span>,
    /// When it started and ended, on the wall clock.
    pub start_unix_nanos: u64,
    pub end_unix_nanos: u64,
    pub failed: bool,
}

/// What a failed test's span says: that it failed and where, not the
/// failure's text, which may hold the values an `assert_eq` compared.
pub const TEST_FAILED: &str = "the test failed in this call";

/// The traced runs of one package's tests as OTLP/JSON (SPEC §12.7), as
/// `service`'s: one
/// trace, whose root span is the suite (named `suite`, the package), with
/// a span for each run of a test under it and what the run's code did
/// under that. The trace's id comes from `seed`, which is drawn for each
/// `ayu test`, so two runs of the same tests are two traces. Only `status`
/// says that a test failed; the `test.*` attributes, still in development
/// in OpenTelemetry, are written with `otel-development`.
pub fn otlp_test_json(
    service: &str,
    suite: &str,
    runs: &[TestRun],
    seed: u64,
    otel: Otel,
) -> String {
    let any_failed = runs.iter().any(|r| r.failed);
    let suite_status = if any_failed { "failure" } else { "success" };
    otlp_runs_json(
        service,
        suite,
        vec![
            (Name::TestSuiteName, Attr::Str(suite.to_string())),
            (Name::TestSuiteRunStatus, Attr::Str(suite_status.into())),
        ],
        &|run| {
            let status = if run.failed { "fail" } else { "pass" };
            vec![
                (Name::TestCaseName, Attr::Str(run.name.clone())),
                (Name::TestCaseResultStatus, Attr::Str(status.into())),
            ]
        },
        runs,
        seed,
        otel,
    )
}

/// The traced round of each bench as OTLP/JSON (SPEC §12.11), as
/// `service`'s: one trace, whose root span is `ayu bench` of `program`,
/// with a span for each bench, named by its `ayu.bench.name`, and what its
/// code did under that. The trace's id comes from `seed`.
pub fn otlp_bench_json(
    service: &str,
    program: &str,
    runs: &[TestRun],
    seed: u64,
    otel: Otel,
) -> String {
    otlp_runs_json(
        service,
        &format!("ayu bench {program}"),
        Vec::new(),
        &|run| vec![(Name::BenchName, Attr::Str(run.name.clone()))],
        runs,
        seed,
        otel,
    )
}

/// Runs as one trace: a root span named `root`, a span for each run
/// under it, and what the run's code did under that.
fn otlp_runs_json(
    service: &str,
    root: &str,
    root_attrs: Vec<(Name, Attr)>,
    run_attrs: &dyn Fn(&TestRun) -> Vec<(Name, Attr)>,
    runs: &[TestRun],
    seed: u64,
    otel: Otel,
) -> String {
    let attr = |name: Name, v: &Attr| -> String {
        otel.keys(name)
            .into_iter()
            .map(|k| match v {
                Attr::Str(t) => format!(",{}", attr_str(k, t)),
                Attr::Int(n) => format!(",{}", attr_int(k, *n)),
            })
            .collect()
    };
    let trace = trace_id(seed);
    let mut next = 0;
    let mut new_id = || {
        next += 1;
        span_id(seed, 0, next)
    };
    let failed = |yes: bool| {
        if yes {
            ",\"status\":{\"code\":2}".to_string()
        } else {
            String::new()
        }
    };
    let span = |id: &str,
                parent: Option<&str>,
                name: &str,
                kind: u8,
                start: u64,
                end: u64,
                attrs: String,
                status: String| {
        let parent = parent.map_or(String::new(), |p| format!(",\"parentSpanId\":\"{p}\""));
        format!(
            "{{\"traceId\":\"{trace}\",\"spanId\":\"{id}\"{parent},\"name\":{},\"kind\":{kind},\"startTimeUnixNano\":\"{start}\",\"endTimeUnixNano\":\"{end}\",\"attributes\":[{}]{status}}}",
            quote(name),
            attrs.trim_start_matches(','),
        )
    };
    let suite_id = new_id();
    let mut out = Vec::new();
    for run in runs {
        let run_id = new_id();
        out.push(span(
            &run_id,
            Some(&suite_id),
            &run.name,
            1,
            run.start_unix_nanos,
            run.end_unix_nanos,
            run_attrs(run).iter().map(|(k, v)| attr(*k, v)).collect(),
            failed(run.failed),
        ));
        let ids: Vec<String> = run.spans.iter().map(|_| new_id()).collect();
        for (i, s) in run.spans.iter().enumerate() {
            let parent = s.parent.map_or(&run_id, |p| &ids[p]);
            let (name, kind, extra) = match &s.client {
                Some(c) => {
                    let attrs: String = c.attrs.iter().map(|(k, v)| attr(*k, v)).collect();
                    (c.name.as_str(), 3, attrs)
                }
                None => (s.name.as_str(), 1, String::new()),
            };
            let error = s.error.is_some() || s.client.as_ref().is_some_and(|c| c.error.is_some());
            out.push(span(
                &ids[i],
                Some(parent),
                name,
                kind,
                run.start_unix_nanos + s.start,
                run.start_unix_nanos + s.end,
                [
                    attr(Name::CodeFunction, &Attr::Str(s.name.clone())),
                    attr(Name::CodeLine, &Attr::Int(s.line as i64)),
                    attr(Name::ThreadId, &Attr::Int(s.tid as i64)),
                    extra,
                ]
                .concat(),
                failed(error),
            ));
        }
    }
    let start = runs.iter().map(|r| r.start_unix_nanos).min().unwrap_or(0);
    let end = runs.iter().map(|r| r.end_unix_nanos).max().unwrap_or(start);
    let any_failed = runs.iter().any(|r| r.failed);
    out.insert(
        0,
        span(
            &suite_id,
            None,
            root,
            1,
            start,
            end,
            root_attrs.iter().map(|(k, v)| attr(*k, v)).collect(),
            failed(any_failed),
        ),
    );
    format!(
        "{{\"resourceSpans\":[{{\"resource\":{{\"attributes\":[{}]}},\"scopeSpans\":[{{\"scope\":{{\"name\":\"ayu\",\"version\":\"{}\"}},\"spans\":[{}],\"schemaUrl\":{schema}}}],\"schemaUrl\":{schema}}}]}}",
        attr(Name::ServiceName, &Attr::Str(service.to_string())).trim_start_matches(','),
        env!("CARGO_PKG_VERSION"),
        out.join(","),
        schema = quote(&otel.version.schema_url()),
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

/// The OTLP metrics endpoint from the standard environment variables, if
/// any: `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT`, or `/v1/metrics` under
/// `OTEL_EXPORTER_OTLP_ENDPOINT`.
pub fn otlp_metrics_endpoint() -> Option<String> {
    if let Ok(url) = std::env::var("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT")
        && !url.is_empty()
    {
        return Some(url);
    }
    let base = std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
        .ok()
        .filter(|u| !u.is_empty())?;
    Some(format!("{}/v1/metrics", base.trim_end_matches('/')))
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
