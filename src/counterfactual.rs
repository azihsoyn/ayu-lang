//! Counterfactual replay: `ayu replay <recording> --override <selector>=<value>`
//! and `--inject <selector>=<fault>` (SPEC §12.8).
//!
//! A recording is replayed with some of its recorded answers changed, next
//! to a faithful replay of it, and the two outcomes are compared. A
//! selector names recorded calls the way the recording does: by their
//! name (`db.query`, `fs.read`, `read`), their place among the calls of
//! that name (`#3`, or `#*` for all), and optionally the task
//! (`0.1/read#2`, the task's second `read`). A value is in the recording's
//! own encoding: the JSON rows of a `db.query`, the text of a `fs.read`, the
//! number of a `clock.now`. A fault is one of the failures the call can
//! return, which the program must already handle.
//!
//! The replay never makes a call: after a change the program may ask for
//! something the recording has no answer for, and it stops there (see
//! [`Replay::call`]).

use crate::json::quote;
use crate::replay::{Call, Header, LEFT, Outcome, REDACTED, Replay, Seen, Wrote, shown};
use std::collections::HashMap;
use std::path::Path;

/// One change asked for on the command line.
#[derive(Debug, Clone)]
pub enum Change {
    /// `--override <selector>=<value>`.
    Override(String),
    /// `--inject <selector>=<fault>`.
    Inject(String),
}

/// What a call's answer is, which says what a value or a fault means for it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    /// A number: `clock.now`.
    Number,
    /// `true` or `false`: `fs.exists`.
    Flag,
    /// A text, or a failure (its message): `fs.read`, `db.query`.
    Text,
    /// A number (a handle, a count), or a failure: `db.exec`.
    Count,
    /// `ok`, or a failure: `fs.write`.
    Done,
    /// The network's: a handle, a text, or `ok`; or its error.
    NetHandle,
    NetText,
    NetDone,
}

/// The shape of the calls of `kind` that can be changed. `log.write` cannot:
/// its answer is the program's own output.
fn shape(kind: &str) -> Option<Shape> {
    Some(match kind {
        "clock.now" | "clock.unique" | "clock.monotonic" | "random.bits" | "random.secure"
        | "env.arg_count" | "port" => Shape::Number,
        "fs.exists" | "is_open" => Shape::Flag,
        "env.arg" | "env.list" | "env.lookup" | "fs.read" | "fs.list" | "fs.local_zone"
        | "db.query" => Shape::Text,
        "db.open" | "db.begin" | "db.exec" | "db.commit" | "db.rollback" | "db.close" => {
            Shape::Count
        }
        "fs.write" => Shape::Done,
        "listen" | "listen_on" | "accept" => Shape::NetHandle,
        "read" | "read_bytes" => Shape::NetText,
        "write" | "write_bytes" | "set_deadline" => Shape::NetDone,
        _ => return None,
    })
}

/// The faults a call of `kind` can return, as written after `=`.
fn faults(kind: &str) -> &'static [&'static str] {
    const DB_STATEMENT: &[&str] = &[
        "error:<message or the driver's JSON>",
        "timeout",
        "cancelled",
        "unique[:<constraint>]",
        "foreign_key[:<constraint>]",
        "not_null[:<column>]",
        "check[:<constraint>]",
        "conflict",
        "closed",
    ];
    match kind {
        "fs.read" | "fs.list" | "fs.write" => &["error:<message>"],
        "env.lookup" | "fs.local_zone" => &["missing"],
        "db.query" | "db.exec" => DB_STATEMENT,
        "db.begin" => &["error:<message>", "cancelled", "closed"],
        "db.commit" | "db.rollback" => &["error:<message>", "conflict", "closed"],
        "db.close" => &["error:<message>"],
        "db.open" => &["error:<message>", "connect[:<message>]"],
        "listen" | "listen_on" => &["error:<message>"],
        "accept" => &["error:<message>", "cancelled"],
        "read" | "read_bytes" | "write" | "write_bytes" => {
            &["error:<message>", "timeout", "cancelled"]
        }
        _ => &[],
    }
}

/// Answers `--list` does not show: an environment holds secrets, and a
/// list is pasted into issues. The recording itself still holds them.
/// Whether a recording kept a call's answer out: sealed, as the program
/// made it a `Secret` or a `PII`, or redacted.
fn kept_out(o: &Outcome) -> bool {
    matches!(o.error.as_deref(), Some(REDACTED | crate::replay::SEALED))
}

/// What a report says of the value given for a call whose answer the
/// recording kept out: not the value, but, for a sealed one, whether it is
/// the one recorded (its fingerprint is the same).
fn given_for(recorded: &Outcome, given: &Outcome) -> String {
    if recorded.error.as_deref() != Some(crate::replay::SEALED) {
        return "(given)".to_string();
    }
    let fingerprint = format!(
        "{}:{}",
        crate::replay::sha256(&given.bytes),
        given.bytes.len()
    );
    if given.error.is_none()
        && fingerprint.as_bytes() == crate::replay::fingerprint(&recorded.bytes)
    {
        "(given, the recorded value)".to_string()
    } else {
        "(given, not the recorded value)".to_string()
    }
}

fn hidden(kind: &str) -> bool {
    matches!(kind, "env.lookup" | "env.list")
}

/// Which recorded calls a selector names.
#[derive(Debug, PartialEq)]
struct Selector {
    task: Option<String>,
    kind: String,
    nth: Nth,
}

#[derive(Debug, PartialEq)]
enum Nth {
    One(usize),
    All,
    /// No `#`: the only call of the kind.
    Only,
}

fn selector(s: &str) -> Result<Selector, String> {
    let (task, rest) = match s.split_once('/') {
        Some((t, rest)) => (Some(t.to_string()), rest),
        None => (None, s),
    };
    let (kind, nth) = match rest.split_once('#') {
        None => (rest, Nth::Only),
        Some((k, "*")) => (k, Nth::All),
        Some((k, n)) => match n.parse::<usize>() {
            Ok(n) if n > 0 => (k, Nth::One(n)),
            _ => {
                return Err(format!(
                    "{s}: `#` is followed by a call's number, from 1, or `*` for every one"
                ));
            }
        },
    };
    if kind.is_empty() || task.as_deref() == Some("") {
        return Err(format!(
            "{s}: a selector is `[<task>/]<call>[#<n>|#*]`, such as `db.query#2` or `0.1/read#*`"
        ));
    }
    Ok(Selector {
        task,
        kind: kind.to_string(),
        nth,
    })
}

/// A recorded call's answer, as a value or a fault is written.
fn answer(kind: &str, o: &Outcome) -> String {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let failed = |m: String| format!("error:{m}");
    let Some(shape) = shape(kind) else {
        return format!("{} {}", o.ret, shown(&o.bytes));
    };
    if o.error.as_deref() == Some(REDACTED) {
        return "redacted".to_string();
    }
    if o.error.as_deref() == Some(crate::replay::SEALED) {
        return "sealed".to_string();
    }
    if let Some(e) = &o.error {
        return failed(e.clone());
    }
    match shape {
        Shape::Text | Shape::Count | Shape::Done if o.ret < 0 => {
            if matches!(kind, "env.lookup" | "fs.local_zone") && o.ret == -1 && o.bytes.is_empty() {
                "missing".to_string()
            } else {
                failed(text(&o.bytes))
            }
        }
        _ if hidden(kind) => "***".to_string(),
        Shape::Number | Shape::Count | Shape::NetHandle => o.ret.to_string(),
        Shape::Flag => (o.ret != 0).to_string(),
        Shape::Text | Shape::NetText => shown(&o.bytes),
        Shape::Done | Shape::NetDone => "ok".to_string(),
    }
}

/// The selector that names `c` alone, among all the recording's calls.
fn name(c: &Call) -> String {
    format!("{}#{}", c.name, c.nth)
}

/// `value` as the answer of a call of `kind`.
fn value(kind: &str, shape: Shape, value: &str) -> Result<Outcome, String> {
    let number = || {
        value.parse::<i64>().map_err(|_| {
            format!(
                "{kind} answers a number (an Int), not {value:?}; a failure is given with --inject"
            )
        })
    };
    let ok = || {
        if value == "ok" {
            Ok(())
        } else {
            Err(format!(
                "{kind} answers only `ok`; a failure is given with --inject ({})",
                faults(kind).join(", ")
            ))
        }
    };
    let text = |v: &str| Outcome {
        ret: v.len() as i64,
        bytes: v.as_bytes().to_vec(),
        error: None,
    };
    Ok(match shape {
        Shape::Number | Shape::NetHandle => Outcome {
            ret: number()?,
            ..Outcome::default()
        },
        Shape::Count => match number()? {
            n if n >= 0 => Outcome {
                ret: n,
                ..Outcome::default()
            },
            _ => return Err(format!("{kind} answers a number from 0")),
        },
        Shape::Flag => Outcome {
            ret: match value {
                "true" => 1,
                "false" => 0,
                _ => return Err(format!("{kind} answers `true` or `false`")),
            },
            ..Outcome::default()
        },
        Shape::Text | Shape::NetText => {
            if kind == "db.query"
                && !matches!(crate::json::parse(value), Ok(crate::json::Value::Arr(_)))
            {
                return Err(format!(
                    "db.query answers its rows as a JSON array of objects, such as [{{\"id\":1}}], not {value:?}"
                ));
            }
            text(value)
        }
        Shape::Done | Shape::NetDone => {
            ok()?;
            Outcome::default()
        }
    })
}

/// `fault` as the answer of a call of `kind`: a failure it can return.
fn fault(kind: &str, shape: Shape, fault: &str) -> Result<Outcome, String> {
    let (name, arg) = match fault.split_once(':') {
        Some((n, a)) => (n, Some(a)),
        None => (fault, None),
    };
    let allowed = faults(kind);
    if allowed.is_empty() {
        return Err(format!(
            "{kind} cannot fail in a way the program handles: there is no fault to inject (--override changes its answer)"
        ));
    }
    let known = allowed.iter().any(|f| {
        let f = f.split([':', '[']).next().unwrap_or(f);
        f == name
    });
    if !known {
        return Err(format!(
            "{kind} cannot return `{name}`: what it can return is {}",
            allowed.join(", ")
        ));
    }
    let given = arg;
    let arg = |default: &str| {
        given
            .filter(|a| !a.is_empty())
            .unwrap_or(default)
            .to_string()
    };
    // A failure left for the guest as text (`left` in the runtime).
    let left = |text: String| Outcome {
        ret: -1 - text.len() as i64,
        bytes: text.into_bytes(),
        error: None,
    };
    let net = |text: String| Outcome {
        error: Some(text),
        ..Outcome::default()
    };
    let what = if kind.starts_with("write") {
        "write"
    } else {
        "read"
    };
    Ok(match (shape, name) {
        (Shape::Text, "missing") => Outcome {
            ret: -1,
            ..Outcome::default()
        },
        (Shape::NetHandle | Shape::NetText | Shape::NetDone, n) => net(match n {
            "timeout" => format!("{what}: the connection's deadline passed"),
            "cancelled" => "cancelled".to_string(),
            _ => arg("failed"),
        }),
        _ if kind.starts_with("db.") => left(db_error(name, arg)?),
        _ => {
            let Some(message) = given.filter(|a| !a.is_empty()) else {
                return Err(format!("{kind}: say what failed: error:<message>"));
            };
            left(message.to_string())
        }
    })
}

/// A `Db` error as the driver gives it: JSON, as `std/db` reads it into a
/// `db.Error` (`unique` is `Error::Unique`).
fn db_error(name: &str, arg: impl Fn(&str) -> String) -> Result<String, String> {
    let error = |kind: &str, code: Option<&str>, message: &str, constraint: Option<&str>| {
        let mut members = vec![format!("\"kind\":{}", quote(kind))];
        if let Some(code) = code {
            members.push(format!("\"code\":{}", quote(code)));
        }
        members.push(format!("\"message\":{}", quote(message)));
        if let Some(c) = constraint {
            members.push(format!("\"constraint\":{}", quote(c)));
        }
        format!("{{{}}}", members.join(","))
    };
    let constraint = |code: &str, message: &str, c: &str| {
        error("constraint", Some(code), &message.replace("{}", c), Some(c))
    };
    Ok(match name {
        "error" => {
            let message = arg("failed");
            if message.starts_with('{') {
                crate::json::parse(&message)
                    .map_err(|e| format!("error:{message}: not the driver's JSON: {e}"))?;
                message
            } else {
                error("query", None, &message, None)
            }
        }
        "timeout" => error(
            "timeout",
            Some("57014"),
            "canceling statement due to statement timeout",
            None,
        ),
        "cancelled" => error("cancelled", None, "cancelled", None),
        "unique" => constraint(
            "23505",
            "duplicate key value violates unique constraint \"{}\"",
            &arg("unique"),
        ),
        "foreign_key" => constraint(
            "23503",
            "insert or update violates foreign key constraint \"{}\"",
            &arg("foreign_key"),
        ),
        "check" => constraint(
            "23514",
            "new row violates check constraint \"{}\"",
            &arg("check"),
        ),
        "not_null" => error(
            "constraint",
            Some("23502"),
            &format!(
                "null value in column \"{}\" violates not-null constraint",
                arg("column")
            ),
            None,
        ),
        "conflict" => error(
            "query",
            Some("40001"),
            "could not serialize access due to concurrent update",
            None,
        ),
        "closed" => error(
            "closed",
            None,
            "the handle is closed: its pool was closed, or its transaction ended",
            None,
        ),
        _ => error("connect", None, &arg("connection refused"), None),
    })
}

/// A change made: to which call, and its answer before and after.
#[derive(Debug, Clone)]
pub struct Applied {
    pub call: String,
    pub thread: String,
    pub recorded: String,
    pub now: String,
    pub injected: bool,
}

/// The answers `changes` give, by the recorded call they replace (its
/// `seq`), and what each changed. An error says what is wrong with a
/// change, before anything runs.
pub fn resolve(
    calls: &[Call],
    changes: &[Change],
) -> Result<(HashMap<usize, Outcome>, Vec<Applied>), String> {
    let mut answers = HashMap::new();
    let mut applied = Vec::new();
    for change in changes {
        let (text, injected) = match change {
            Change::Override(t) => (t, false),
            Change::Inject(t) => (t, true),
        };
        let flag = if injected { "--inject" } else { "--override" };
        let Some((sel, given)) = text.split_once('=') else {
            let what = if injected { "fault" } else { "value" };
            return Err(format!(
                "{flag} {text}: expected <selector>=<{what}>, such as db.query#1=..."
            ));
        };
        let sel = selector(sel)?;
        let kind = sel.kind.as_str();
        let of_kind: Vec<&Call> = calls.iter().filter(|c| c.name == kind).collect();
        let Some(shape) = shape(kind) else {
            return Err(if kind == "log.write" {
                "log.write cannot be changed: its answer is the program's own log line".to_string()
            } else {
                let mut kinds: Vec<&str> = calls
                    .iter()
                    .map(|c| c.name.as_str())
                    .filter(|k| shape(k).is_some())
                    .collect();
                kinds.sort();
                kinds.dedup();
                format!(
                    "{kind} is not a call this recording has, or one that can be changed; it has {} (`ayu replay <recording> --list` lists them)",
                    kinds.join(", ")
                )
            });
        };
        // What the change means for a call of the kind, before whether
        // the recording has one: a fault it cannot return is wrong anyway.
        let outcome = if injected {
            fault(kind, shape, given)?
        } else {
            value(kind, shape, given)?
        };
        let candidates: Vec<&Call> = of_kind
            .iter()
            .copied()
            .filter(|c| sel.task.as_ref().is_none_or(|t| *t == c.thread))
            .collect();
        let place = match &sel.task {
            Some(t) => format!(" in task {t}"),
            None => String::new(),
        };
        let picked: Vec<&Call> = match sel.nth {
            Nth::All => candidates.clone(),
            Nth::One(n) => candidates
                .iter()
                .copied()
                .filter(|c| {
                    if sel.task.is_some() {
                        c.nth_in_thread == n
                    } else {
                        c.nth == n
                    }
                })
                .collect(),
            Nth::Only if candidates.len() > 1 => {
                return Err(format!(
                    "{kind}{place} names {} calls: say which, {kind}#1 to {kind}#{}, or {kind}#* for every one",
                    candidates.len(),
                    candidates.len()
                ));
            }
            Nth::Only => candidates.clone(),
        };
        if picked.is_empty() {
            return Err(match candidates.len() {
                0 => format!("the recording has no {kind} call{place}"),
                n => format!(
                    "the recording has {n} {kind} call{}{place}: there is no #{}",
                    if n == 1 { "" } else { "s" },
                    match sel.nth {
                        Nth::One(k) => k,
                        _ => 0,
                    }
                ),
            });
        }
        for c in picked {
            if answers.insert(c.seq, outcome.clone()).is_some() {
                return Err(format!("{} is changed twice", name(c)));
            }
            applied.push(Applied {
                call: name(c),
                thread: c.thread.clone(),
                recorded: answer(kind, &c.outcome),
                // A value given for one the recording kept out (sealed or
                // redacted) is as secret as it was: the report does not
                // show it.
                now: if kept_out(&c.outcome) {
                    given_for(&c.outcome, &outcome)
                } else if hidden(kind) && !injected {
                    shown(given.as_bytes())
                } else {
                    answer(kind, &outcome)
                },
                injected,
            });
        }
    }
    Ok((answers, applied))
}

/// `ayu replay --list`: the calls that can be changed, one a line.
pub fn list(calls: &[Call]) -> String {
    let rows: Vec<[String; 4]> = calls
        .iter()
        .filter(|c| shape(&c.name).is_some())
        .map(|c| {
            [
                name(c),
                c.thread.clone(),
                c.shown(),
                answer(&c.name, &c.outcome),
            ]
        })
        .collect();
    if rows.is_empty() {
        return "the recording has no call that can be changed\n".to_string();
    }
    let head = ["selector", "task", "call", "answer"].map(String::from);
    let width = |i: usize| {
        rows.iter()
            .chain([&head])
            .map(|r| r[i].chars().count())
            .max()
            .unwrap_or(0)
    };
    let (w0, w1, w2) = (width(0), width(1), width(2));
    let mut out = String::new();
    for r in [&head].into_iter().chain(&rows) {
        let line = format!("{:w0$}  {:w1$}  {:w2$}  {}", r[0], r[1], r[2], r[3]);
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// `ayu replay --list --json`.
pub fn list_json(calls: &[Call]) -> String {
    let rows: Vec<String> = calls
        .iter()
        .filter(|c| shape(&c.name).is_some())
        .map(|c| {
            format!(
                "{{\"selector\":{},\"task\":{},\"call\":{},\"nth\":{},\"nth_in_task\":{},\"asked\":{},\"answer\":{},\"faults\":[{}]}}",
                quote(&name(c)),
                quote(&c.thread),
                quote(&c.name),
                c.nth,
                c.nth_in_thread,
                c.asked.as_ref().map_or("null".to_string(), |a| quote(&a.args)),
                quote(&answer(&c.name, &c.outcome)),
                faults(&c.name)
                    .iter()
                    .map(|f| quote(f))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect();
    format!("[{}]\n", rows.join(","))
}

/// How a run ended.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ending {
    /// What the program printed, its log lines included.
    pub output: Vec<String>,
    /// What the entry function returned, if it returns a value.
    pub result: Option<String>,
    /// Why it failed: a trap with its backtrace, a contract violation, or
    /// the call where a counterfactual replay left the recording.
    pub failure: Option<String>,
    /// The recording ends here: it was cut short (a server stopped with ^C).
    pub cut_short: bool,
}

impl Ending {
    fn shown(&self) -> String {
        if self.cut_short {
            return "the recording ends here (it was cut short)".to_string();
        }
        match (&self.failure, &self.result) {
            (Some(f), _) => format!("failed: {f}"),
            (None, Some(v)) => format!("returned {v}"),
            (None, None) => "returned".to_string(),
        }
    }

    fn json(&self) -> String {
        let output: Vec<String> = self.output.iter().map(|l| quote(l)).collect();
        let opt = |v: &Option<String>| v.as_ref().map_or("null".to_string(), |v| quote(v));
        format!(
            "{{\"output\":[{}],\"result\":{},\"failure\":{},\"cut_short\":{}}}",
            output.join(","),
            opt(&self.result),
            opt(&self.failure),
            self.cut_short
        )
    }
}

/// What a counterfactual replay found.
#[derive(Debug, Clone)]
pub struct Report {
    pub recording: String,
    pub changes: Vec<Applied>,
    /// The faithful replay's ending, and the counterfactual one's.
    pub recorded: Ending,
    pub counterfactual: Ending,
    pub seen: Seen,
    /// What to warn about the recording (see [`Replay::warning`]).
    pub warning: Option<String>,
    /// The program the counterfactual run is of, when it is not the
    /// recorded one (`--against`).
    pub against: Option<String>,
    /// How many recorded calls the counterfactual run did not make, of
    /// those the faithful replay made: a new version that reads a file
    /// once where the old one read it twice makes one fewer.
    pub not_made: usize,
    /// Of those, the calls that keep their order (writes, connections,
    /// ...: [`crate::replay::Order::Kept`]): what the run did outside
    /// changed, so it is not the same.
    pub kept_not_made: usize,
}

/// Replays `recording` faithfully and with `changes`, and compares them.
/// With `record`, the counterfactual run is recorded there.
pub fn run(recording: &Path, changes: &[Change], record: Option<&Path>) -> Result<Report, String> {
    run_against(recording, changes, record, None)
}

/// [`run`], with the counterfactual run made by `against`, another build:
/// its name, and its module, built as `ayu run --record` builds one. It is
/// given the recorded answers, as the recorded module is, and makes no call
/// of its own: at the first call the recording has no answer for (another
/// call, or the same with other arguments), it stops (SPEC §12.8,
/// "Regression replay").
pub fn run_against(
    recording: &Path,
    changes: &[Change],
    record: Option<&Path>,
    against: Option<(&str, &[u8])>,
) -> Result<Report, String> {
    let (faithful, header) = Replay::load(recording)?;
    let warning = faithful.warning(&header);
    let (mut changed, _) = Replay::load(recording)?;
    let (answers, applied) = resolve(&faithful.calls(), changes)?;
    changed
        .counterfactual(answers, record.map(|p| (p, &header)))
        .map_err(|e| format!("{}: {e}", record.map_or(recording, |p| p).display()))?;
    // Another build may make its calls in another order: matched by content.
    if against.is_some() {
        changed.match_by_content();
    }
    let (recorded, faithful) = replay(faithful, &header, &header.wasm);
    let module = against.map_or(header.wasm.as_slice(), |(_, m)| m);
    let (counterfactual, changed) = replay(changed, &header, module);
    changed.finish();
    let mut seen = changed.seen();
    let kept = |calls: Vec<crate::replay::Call>| {
        calls
            .iter()
            .filter(|c| crate::replay::order_of(&c.name) == crate::replay::Order::Kept)
            .count()
    };
    let not_made = changed.calls().len().saturating_sub(faithful.calls().len()) + seen.passed_over;
    let kept_not_made = kept(changed.calls()).saturating_sub(kept(faithful.calls()));
    // Once a thread left the recording, the others stop with `LEFT`; the
    // run's failure is the call where it left, if that is not what it says.
    let mut counterfactual = counterfactual;
    if let (Some(why), Some(f)) = (&seen.unmodeled, &counterfactual.failure)
        && f.contains(LEFT)
    {
        counterfactual.failure = Some(why.clone());
    }
    seen.writes.sort_by(|a: &Wrote, b| a.call.cmp(&b.call));
    Ok(Report {
        recording: recording.display().to_string(),
        changes: applied,
        recorded,
        counterfactual,
        seen,
        warning,
        against: against.map(|(name, _)| name.to_string()),
        not_made,
        kept_not_made,
    })
}

/// Replays `recording` on `module`, another build, as `--against` does:
/// with the recorded answers only, matched by content, and nothing real
/// touched. Gives the host as the run left it, however it ended (at a call
/// the recording has no answer for, it stops): what
/// [`crate::diff_inputs::record_replayed`] reads the arguments it recorded
/// from. Nothing is printed.
pub fn host_against(recording: &Path, module: &[u8]) -> Result<crate::runtime::Host, String> {
    let (mut r, header) = Replay::load(recording)?;
    r.counterfactual(HashMap::new(), None)
        .map_err(|e| format!("{}: {e}", recording.display()))?;
    r.match_by_content();
    let options = crate::runtime::RunOptions {
        replay: Some(std::sync::Arc::new(r)),
        debug: header.debug,
        hash_seed: header.hash_seed,
        ..crate::runtime::RunOptions::default()
    };
    match crate::runtime::run_with(module, &header.entry, &header.args, options) {
        Ok((_, host)) => Ok(host),
        Err(e) => match e.downcast::<crate::runtime::Failure>() {
            Ok(f) => Ok(f.host),
            Err(e) => Err(e.to_string()),
        },
    }
}

/// Runs a replay of `module` without printing, and says how it ended.
fn replay(r: Replay, header: &Header, module: &[u8]) -> (Ending, std::sync::Arc<Replay>) {
    let r = std::sync::Arc::new(r);
    let options = crate::runtime::RunOptions {
        replay: Some(r.clone()),
        debug: header.debug,
        hash_seed: header.hash_seed,
        ..crate::runtime::RunOptions::default()
    };
    let printed = |host: &crate::runtime::Host| host.output.iter().map(|v| v.to_string()).collect();
    let mut ending = match crate::runtime::run_with(module, &header.entry, &header.args, options) {
        Ok((result, host)) => Ending {
            output: printed(&host),
            result: result.map(|v| v.to_string()),
            ..Ending::default()
        },
        Err(e) => match e.downcast::<crate::runtime::Failure>() {
            Ok(f) => Ending {
                output: printed(&f.host),
                failure: Some(f.message),
                ..Ending::default()
            },
            Err(e) => Ending {
                failure: Some(e.to_string()),
                ..Ending::default()
            },
        },
    };
    if ending
        .failure
        .as_deref()
        .is_some_and(|m| m.contains(crate::replay::END))
    {
        ending.failure = None;
        ending.cut_short = true;
    }
    (ending, r)
}

impl Report {
    /// Whether the counterfactual run ended as the recorded one did, and
    /// wrote what it wrote.
    pub fn same(&self) -> bool {
        self.recorded == self.counterfactual
            && self.seen.writes.is_empty()
            && self.kept_not_made() == 0
    }

    /// How many recorded writes, connections and other calls that keep
    /// their order the run did not make, when that means something: it did
    /// not leave the recording.
    pub fn kept_not_made(&self) -> usize {
        if self.seen.unmodeled.is_some() {
            0
        } else {
            self.kept_not_made
        }
    }

    /// How many recorded calls the counterfactual run did not make, when
    /// that means something: it did not leave the recording.
    pub fn fewer_calls(&self) -> usize {
        if self.seen.unmodeled.is_some() {
            0
        } else {
            self.not_made
        }
    }

    pub fn text(&self) -> String {
        let mut out = match &self.against {
            Some(p) => format!("replay of {} against {p}", self.recording),
            None => format!("counterfactual replay of {}", self.recording),
        };
        out.push_str(if self.changes.is_empty() && self.against.is_some() {
            "\n"
        } else {
            ", with:\n"
        });
        for c in &self.changes {
            let how = if c.injected { "injected" } else { "overridden" };
            out.push_str(&format!(
                "  {} (task {}): {} -> {}  ({how})\n",
                c.call, c.thread, c.recorded, c.now
            ));
        }
        let ending = |out: &mut String, title: &str, e: &Ending| {
            out.push_str(&format!("\n{title}:\n"));
            for line in e.output.iter().flat_map(|l| l.split('\n')) {
                out.push_str(&format!("  | {line}\n"));
            }
            let shown = e.shown();
            let mut lines = shown.lines();
            out.push_str(&format!("  {}\n", lines.next().unwrap_or_default()));
            for l in lines {
                out.push_str(&format!("    {l}\n"));
            }
        };
        ending(&mut out, "recorded (a faithful replay)", &self.recorded);
        match &self.against {
            Some(p) => ending(&mut out, p, &self.counterfactual),
            None => ending(&mut out, "counterfactual", &self.counterfactual),
        }
        if !self.seen.writes.is_empty() {
            out.push_str("\nwrites that wrote something else (the recorded answer was kept):\n");
            for w in &self.seen.writes {
                out.push_str(&format!(
                    "  {} (task {}): recorded {}, now {}\n",
                    w.call, w.thread, w.recorded, w.now
                ));
            }
        }
        out.push('\n');
        out.push_str(&self.summary());
        out.push('\n');
        out
    }

    /// One line: the same outcome, or how it differs.
    pub fn summary(&self) -> String {
        if self.same() {
            let mut how = Vec::new();
            if self.fewer_calls() > 0 {
                how.push(format!(
                    "{} of the recorded calls not made",
                    self.fewer_calls()
                ));
            }
            if self.seen.reordered > 0 {
                how.push(format!("{} made in another order", self.seen.reordered));
            }
            return if how.is_empty() {
                "the same outcome as recorded".to_string()
            } else {
                format!("the same outcome as recorded, with {}", how.join(" and "))
            };
        }
        let (a, b) = (&self.recorded, &self.counterfactual);
        let mut parts = Vec::new();
        if a.output != b.output {
            let line = a
                .output
                .iter()
                .zip(&b.output)
                .take_while(|(x, y)| x == y)
                .count()
                + 1;
            parts.push(format!("the output differs from line {line}"));
        }
        if a.shown() != b.shown() {
            parts.push(if self.seen.unmodeled.is_some() {
                "the run left the recording (an unmodeled call)".to_string()
            } else {
                "it ends differently".to_string()
            });
        }
        if !self.seen.writes.is_empty() {
            parts.push(format!("{} write(s) differ", self.seen.writes.len()));
        }
        if self.kept_not_made() > 0 {
            parts.push(format!(
                "{} recorded write(s) or other call(s) that keep their order not made",
                self.kept_not_made()
            ));
        }
        parts.join("; ")
    }

    pub fn json(&self) -> String {
        let changes: Vec<String> = self
            .changes
            .iter()
            .map(|c| {
                format!(
                    "{{\"call\":{},\"task\":{},\"recorded\":{},\"now\":{},\"injected\":{}}}",
                    quote(&c.call),
                    quote(&c.thread),
                    quote(&c.recorded),
                    quote(&c.now),
                    c.injected
                )
            })
            .collect();
        let writes: Vec<String> = self
            .seen
            .writes
            .iter()
            .map(|w| {
                format!(
                    "{{\"call\":{},\"task\":{},\"recorded\":{},\"now\":{}}}",
                    quote(&w.call),
                    quote(&w.thread),
                    quote(&w.recorded),
                    quote(&w.now)
                )
            })
            .collect();
        format!(
            "{{\"recording\":{},\"against\":{},\"changes\":[{}],\"recorded\":{},\"counterfactual\":{},\"unmodeled\":{},\"writes\":[{}],\"not_made\":{},\"reordered\":{},\"kept_not_made\":{},\"same\":{}}}\n",
            quote(&self.recording),
            self.against
                .as_ref()
                .map_or("null".to_string(), |p| quote(p)),
            changes.join(","),
            self.recorded.json(),
            self.counterfactual.json(),
            self.seen
                .unmodeled
                .as_ref()
                .map_or("null".to_string(), |u| quote(u)),
            writes.join(","),
            self.fewer_calls(),
            self.seen.reordered,
            self.kept_not_made(),
            self.same()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_name_calls_as_the_recording_does() {
        assert_eq!(
            selector("db.query#3").unwrap(),
            Selector {
                task: None,
                kind: "db.query".into(),
                nth: Nth::One(3)
            }
        );
        assert_eq!(
            selector("0.1/read#*").unwrap(),
            Selector {
                task: Some("0.1".into()),
                kind: "read".into(),
                nth: Nth::All
            }
        );
        assert_eq!(selector("clock.now").unwrap().nth, Nth::Only);
        assert!(selector("db.query#0").is_err());
        assert!(selector("/read").is_err());
    }

    #[test]
    fn faults_are_typed_by_what_the_call_returns() {
        let unique = fault("db.exec", Shape::Count, "unique:users_email_key").unwrap();
        let text = String::from_utf8(unique.bytes.clone()).unwrap();
        assert_eq!(unique.ret, -1 - text.len() as i64);
        assert!(text.contains(r#""code":"23505""#), "{text}");
        assert!(text.contains(r#""constraint":"users_email_key""#), "{text}");
        let timeout = fault("read", Shape::NetText, "timeout").unwrap();
        assert_eq!(
            timeout.error.as_deref(),
            Some("read: the connection's deadline passed")
        );
        let e = fault("accept", Shape::NetHandle, "timeout").unwrap_err();
        assert!(e.contains("accept cannot return `timeout`"), "{e}");
        let e = fault("clock.now", Shape::Number, "timeout").unwrap_err();
        assert!(e.contains("no fault to inject"), "{e}");
        assert!(fault("fs.read", Shape::Text, "error").is_err());
        assert_eq!(fault("env.lookup", Shape::Text, "missing").unwrap().ret, -1);
    }

    #[test]
    fn values_are_in_the_recordings_encoding() {
        assert_eq!(value("clock.now", Shape::Number, "5").unwrap().ret, 5);
        assert!(value("clock.now", Shape::Number, "soon").is_err());
        let rows = value("db.query", Shape::Text, r#"[{"id":1}]"#).unwrap();
        assert_eq!(rows.bytes, br#"[{"id":1}]"#);
        assert!(value("db.query", Shape::Text, "1").is_err());
        assert!(value("write", Shape::NetDone, "ok").is_ok());
    }
}
