//! `ayu certificate`: the evidence of a change, for review (SPEC §7.1, "Change
//! certificate"). For a program or a package, between two versions: what the
//! change does to its public API (`ayu compat`), which functions behave the
//! same (`ayu diff`, proved) and how the rest compare on inputs (`--inputs`),
//! and what its tests do before and after (`ayu test`: each result, and the
//! work, the instructions each ran, which is the same at each run).
//!
//! Each part is this `ayu` run on the part's command, so a certificate says
//! what those commands say. It reports and exits with 0; `--strict` exits
//! with 1 if a part found a difference (a breaking change without its bump, a
//! function that behaves differently, a test whose result or output changed).
//! A certificate is made to be shown in a pull request, so it never holds a
//! test's output: only that it changed.
//!
//! Recorded runs (`.ayurec`) in the program's directory and in its
//! `recordings/`, and each `--replay=<file>`, are replayed on the new version
//! (`ayu replay --against`, SPEC §12.8), with the recorded answers only. Of
//! each, the certificate says only whether the outcome is the same, or where
//! it differs (a line number, a count): never what the run printed or was
//! given, so a recording of a real run can be checked without showing it.

use anyhow::{Context, Result, bail};
use ayu::cli::USAGE;
use ayu::json::{self, Value, quote};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{GitTree, latest_tag, std_package_dir};

/// The most tests the table of changed work lists.
const WORK_SHOWN: usize = 15;

struct Args {
    old: String,
    new: Option<String>,
    program: String,
    json: bool,
    strict: bool,
    from: Vec<String>,
    replay: Vec<String>,
}

fn parse(args: &[String]) -> Result<Args> {
    let mut json = false;
    let mut strict = false;
    let mut from = Vec::new();
    let mut replay = Vec::new();
    let mut rest: Vec<&str> = Vec::new();
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            "--strict" => strict = true,
            f if f.starts_with("--from=") => from.push(f["--from=".len()..].to_string()),
            f if f.starts_with("--replay=") => replay.push(f["--replay=".len()..].to_string()),
            f if f.starts_with("--") => bail!("unknown flag {f}\n{USAGE}"),
            r => rest.push(r),
        }
    }
    // [<old-rev> [<new-rev>]] [<program>], as `ayu compat` reads them.
    let program = match rest.last() {
        Some(p) if Path::new(p).exists() => rest.pop().unwrap().to_string(),
        _ => ".".to_string(),
    };
    let (old, new) = match rest.as_slice() {
        [] => (latest_tag().unwrap_or_else(|| "HEAD".to_string()), None),
        [old] => (old.to_string(), None),
        [old, new] => (old.to_string(), Some(new.to_string())),
        _ => bail!("{USAGE}"),
    };
    Ok(Args {
        old,
        new,
        program,
        json,
        strict,
        from,
        replay,
    })
}

/// This `ayu` run with `args`: its exit status and what it printed.
fn ayu(args: &[&str]) -> Result<(bool, String)> {
    let exe = std::env::current_exe().context("finding the running ayu")?;
    let out = Command::new(exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .context("running ayu")?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((out.status.success(), text))
}

/// The revisions and the program, as each command takes them.
fn revs<'a>(a: &'a Args, program: &'a str) -> Vec<&'a str> {
    let mut v = vec![a.old.as_str()];
    if let Some(n) = &a.new {
        v.push(n);
    }
    v.push(program);
    v
}

/// `ayu compat`, as JSON; or why it could not run.
fn api(a: &Args) -> std::result::Result<Value, String> {
    let mut args = vec!["compat"];
    args.extend(revs(a, &a.program));
    args.push("--json");
    let (_, out) = ayu(&args).map_err(|e| e.to_string())?;
    // A failing `compat` (a breaking change without its bump) still prints
    // its report; an error prints no JSON.
    out.lines()
        .find(|l| l.starts_with('{'))
        .and_then(|l| json::parse(l).ok())
        .ok_or_else(|| last_lines(&out))
}

/// The last lines of a command that failed, for the reader.
fn last_lines(out: &str) -> String {
    let lines: Vec<&str> = out.lines().collect();
    lines[lines.len().saturating_sub(10)..].join("\n")
}

/// What `ayu diff --all --inputs` said, line by line, by kind.
#[derive(Default)]
struct Behavior {
    same: usize,
    different: Vec<String>,
    not_compared: Vec<String>,
    inputs: Vec<String>,
    other: Vec<String>,
    /// What `ayu diff` said of the functions in the changed lines, first,
    /// as a reviewer reads those.
    touched: Vec<String>,
}

impl Behavior {
    /// Whether a function was found to behave differently, by a proof or
    /// on an input.
    fn differs(&self) -> bool {
        !self.different.is_empty()
            || self
                .inputs
                .iter()
                .any(|l| l.starts_with("inputs: different"))
    }
}

fn behavior(a: &Args) -> std::result::Result<Behavior, String> {
    let mut args = vec!["diff"];
    args.extend(revs(a, &a.program));
    args.extend(["--all", "--inputs"]);
    // The arguments the program's own tests pass are recorded (a standard
    // package has no tests of its own here: `--from` names programs).
    let own = format!("--from={}", a.program);
    if std_package_dir(&a.program).is_none() {
        args.push(&own);
    }
    // And the arguments the recorded runs call the changed functions with,
    // replayed on the new version: shown only as which call of which
    // recording.
    let from: Vec<String> = a
        .from
        .iter()
        .cloned()
        .chain(if std_package_dir(&a.program).is_none() {
            recordings(a)
        } else {
            Vec::new()
        })
        .map(|p| format!("--from={p}"))
        .collect();
    args.extend(from.iter().map(String::as_str));
    let (ok, out) = ayu(&args).map_err(|e| e.to_string())?;
    if !ok {
        return Err(last_lines(&out));
    }
    // A program's standard packages come with the compiler, not with the
    // change: only its own functions are counted (a standard package's
    // are its own).
    let own = |line: &str| {
        std_package_dir(&a.program).is_some()
            || !line
                .split_once(": '")
                .is_some_and(|(_, rest)| rest.starts_with("std/"))
    };
    let mut b = Behavior::default();
    let changed = changed_functions(a);
    for line in out.lines().filter(|l| own(l)) {
        let line = without_trees(line);
        if !line.starts_with("inputs: ")
            && entry_name(&line).is_some_and(|n| changed.iter().any(|c| c == n))
        {
            b.touched.push(line.clone());
        }
        match line.split(": ").next().unwrap_or("") {
            "same" => b.same += 1,
            "different" => b.different.push(line),
            "not compared" => b.not_compared.push(line),
            // The counts are written again below.
            _ if line.starts_with("inputs: ") && !is_count(&line) => b.inputs.push(line),
            "contract changed" | "signature changed" | "added" | "removed" => b.other.push(line),
            _ => {}
        }
    }
    Ok(b)
}

/// The name the source writes of an entry of `ayu diff`: of
/// `same: 'std/json:Value.eq': ...` it is `eq`, after the last `.` or `:`.
fn entry_name(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once('\'')?;
    let (name, _) = rest.split_once('\'')?;
    name.rsplit(['.', ':']).next()
}

/// The functions in the lines the change changed: those a hunk of
/// `git diff` starts in (git names the `fn` line above it) and those whose
/// `fn` line changed.
fn changed_functions(a: &Args) -> Vec<String> {
    let mut args = vec!["diff", "--no-ext-diff", "-U0", a.old.as_str()];
    if let Some(n) = &a.new {
        args.push(n);
    }
    args.extend(["--", a.program.as_str()]);
    let Ok(out) = Command::new("git").args(&args).output() else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let text = if line.starts_with("@@") {
            // `@@ -1,2 +1,3 @@ fn name(...)`
            line.splitn(3, "@@").nth(2).unwrap_or("")
        } else if (line.starts_with('+') || line.starts_with('-'))
            && !line.starts_with("+++")
            && !line.starts_with("---")
        {
            &line[1..]
        } else {
            continue;
        };
        let text = text.trim_start();
        let text = text.strip_prefix("pub ").unwrap_or(text);
        let Some(rest) = text.strip_prefix("fn ") else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// `line` with the directory `ayu diff` extracted a version into
/// (`/tmp/ayu-diff-12-0/x/map/main.ayu`) written as `<version>/x/map/main.ayu`:
/// the reader's paths, not this machine's.
fn without_trees(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find("ayu-diff-") {
        let start = rest[..i].rfind([' ', '(', '`', '\'']).map_or(0, |s| s + 1);
        let end = rest[i..].find('/').map_or(rest.len(), |e| i + e);
        out.push_str(&rest[..start]);
        out.push_str("<version>");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// `n` with its thousands apart: `1,234,567`.
fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `inputs: 3 the same, 0 different, 1 not run`: a count, not a finding.
fn is_count(line: &str) -> bool {
    line.strip_prefix("inputs: ")
        .and_then(|r| r.split(' ').next())
        .is_some_and(|n| n.parse::<usize>().is_ok())
}

/// A test as `ayu test --json` reports it.
struct Test {
    result: String,
    output: String,
    work: Option<u64>,
}

/// Each test of the program at `path`, by its name (a second test of the
/// same name gets ` (2)`); or why there are none.
fn tests_at(path: &Path) -> std::result::Result<BTreeMap<String, Test>, String> {
    let path = path.to_string_lossy();
    let (_, out) = ayu(&["test", &path, "--json"]).map_err(|e| e.to_string())?;
    let mut found = BTreeMap::new();
    for line in out.lines().filter(|l| l.starts_with('{')) {
        let Ok(t) = json::parse(line) else { continue };
        let Some(name) = t.get("test").and_then(Value::as_str) else {
            continue;
        };
        let mut key = name.to_string();
        let mut n = 1;
        while found.contains_key(&key) {
            n += 1;
            key = format!("{name} ({n})");
        }
        let work = match t.get("work") {
            Some(Value::Num(w)) if *w >= 0.0 => Some(*w as u64),
            _ => None,
        };
        found.insert(
            key,
            Test {
                result: t
                    .get("result")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                output: t.get("output").map(Value::render).unwrap_or_default(),
                work,
            },
        );
    }
    if found.is_empty() {
        return Err(last_lines(&out));
    }
    Ok(found)
}

/// The tests before and after, compared.
#[derive(Default)]
struct Tests {
    same: usize,
    /// (test, what changed)
    changed: Vec<(String, String)>,
    /// (test, work before, work after), for the tests in both.
    work: Vec<(String, u64, u64)>,
    /// Why a version has no tests, when the other has.
    unrun: Option<String>,
}

fn tests(a: &Args, old_tree: &GitTree, new_tree: Option<&GitTree>) -> Tests {
    let old = tests_at(&old_tree.path_of(&a.program));
    let new = tests_at(&match new_tree {
        Some(t) => t.path_of(&a.program),
        None => PathBuf::from(&a.program),
    });
    let (old, new) = match (old, new) {
        (Ok(o), Ok(n)) => (o, n),
        (Err(_), Err(_)) => {
            return Tests {
                unrun: Some("no tests in either version".to_string()),
                ..Tests::default()
            };
        }
        (o, n) => {
            let say = |r: &std::result::Result<_, String>| match r {
                Ok(_) => "ran".to_string(),
                Err(e) => format!("none ({})", e.lines().last().unwrap_or("")),
            };
            return Tests {
                unrun: Some(format!("before: {}; after: {}", say(&o), say(&n))),
                ..Tests::default()
            };
        }
    };
    let mut t = Tests::default();
    let names: std::collections::BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for name in names {
        let (Some(o), Some(n)) = (old.get(name), new.get(name)) else {
            let only = if new.contains_key(name) {
                "new"
            } else {
                "removed"
            };
            t.changed.push((name.clone(), only.to_string()));
            continue;
        };
        if o.result != n.result {
            t.changed.push((
                name.clone(),
                format!("{} before, {} after", o.result, n.result),
            ));
        } else if o.output != n.output {
            t.changed
                .push((name.clone(), "its output changed".to_string()));
        } else {
            t.same += 1;
        }
        if let (Some(wo), Some(wn)) = (o.work, n.work) {
            t.work.push((name.clone(), wo, wn));
        }
    }
    t
}

impl Tests {
    /// Whether a test that was in both versions changed its result or
    /// output: a new or removed test is a change a reviewer reads, not a
    /// difference of behavior.
    fn differs(&self) -> bool {
        self.changed
            .iter()
            .any(|(_, what)| what != "new" && what != "removed")
    }
}

/// The recordings to replay: each `--replay`, then the `.ayurec` files in
/// the program's directory and in its `recordings/`, by name.
fn recordings(a: &Args) -> Vec<String> {
    let path = Path::new(&a.program);
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(Path::new("."))
    };
    let mut found: Vec<String> = a.replay.clone();
    for d in [dir.to_path_buf(), dir.join("recordings")] {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut here: Vec<String> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "ayurec") && p.is_file())
            .map(|p| p.to_string_lossy().trim_start_matches("./").to_string())
            .collect();
        here.sort();
        for r in here {
            if !found.contains(&r) {
                found.push(r);
            }
        }
    }
    found
}

/// A recording replayed on the new version: whether the outcome is the
/// same, and the summary; or why it could not be replayed.
type Replayed = (String, std::result::Result<(bool, String), String>);

/// What a replay found, from `ayu replay --against --json`, as
/// `counterfactual::Report::summary` says it: where it differs, never what.
fn summary(r: &Value) -> (bool, String) {
    let num = |v: Option<&Value>| match v {
        Some(Value::Num(n)) => *n as usize,
        _ => 0,
    };
    if matches!(r.get("same"), Some(Value::Bool(true))) {
        let mut how = Vec::new();
        match num(r.get("not_made")) {
            0 => {}
            n => how.push(format!("{n} of the recorded calls not made")),
        }
        match num(r.get("reordered")) {
            0 => {}
            n => how.push(format!("{n} made in another order")),
        }
        return (
            true,
            if how.is_empty() {
                "the same outcome as recorded".to_string()
            } else {
                format!("the same outcome as recorded, with {}", how.join(" and "))
            },
        );
    }
    let lines = |k: &str| match r.get(k).and_then(|e| e.get("output")) {
        Some(Value::Arr(xs)) => xs.iter().map(Value::render).collect(),
        _ => Vec::new(),
    };
    let (a, b): (Vec<String>, Vec<String>) = (lines("recorded"), lines("counterfactual"));
    let mut parts = Vec::new();
    if a != b {
        let line = a.iter().zip(&b).take_while(|(x, y)| x == y).count() + 1;
        parts.push(format!("the output differs from line {line}"));
    }
    let ending = |k: &str| {
        r.get(k).map(|e| {
            ["result", "failure", "cut_short"]
                .map(|f| e.get(f).map(Value::render).unwrap_or_default())
        })
    };
    if ending("recorded") != ending("counterfactual") {
        parts.push(if matches!(r.get("unmodeled"), Some(Value::Str(_))) {
            "the run left the recording (an unmodeled call)".to_string()
        } else {
            "it ends differently".to_string()
        });
    }
    if let Some(Value::Arr(w)) = r.get("writes")
        && !w.is_empty()
    {
        parts.push(format!("{} write(s) differ", w.len()));
    }
    match num(r.get("kept_not_made")) {
        0 => {}
        n => parts.push(format!(
            "{n} recorded write(s) or other call(s) that keep their order not made"
        )),
    }
    if parts.is_empty() {
        parts.push("it differs".to_string());
    }
    (false, parts.join("; "))
}

fn replays(a: &Args, new_tree: Option<&GitTree>) -> Vec<Replayed> {
    let program = match new_tree {
        Some(t) => t.path_of(&a.program),
        None => PathBuf::from(&a.program),
    };
    let program = program.to_string_lossy();
    recordings(a)
        .into_iter()
        .map(|rec| {
            let done = ayu(&["replay", &rec, "--against", &program, "--json"])
                .map_err(|e| e.to_string())
                .and_then(|(_, out)| {
                    out.lines()
                        .filter(|l| l.starts_with('{'))
                        .find_map(|l| json::parse(l).ok())
                        .map(|r| summary(&r))
                        // Only the last line: an error names the problem,
                        // not the recording's contents.
                        .ok_or_else(|| without_trees(out.lines().last().unwrap_or("")))
                });
            (rec, done)
        })
        .collect()
}

/// `ayu certificate`: false if `--strict` and a part found a difference.
pub fn run(args: &[String]) -> Result<bool> {
    let a = parse(args)?;
    // The versions' trees, as `ayu diff` reads them (it fails here, before
    // any part runs, on a revision that is not one).
    let old_tree = GitTree::extract(&a.old)?;
    let new_tree = a.new.as_deref().map(GitTree::extract).transpose()?;
    let std = std_package_dir(&a.program).is_some();
    let api = api(&a);
    let behavior = behavior(&a);
    // A standard package's tests are the repository's, not its own.
    let tests = (!std).then(|| tests(&a, &old_tree, new_tree.as_ref()));
    let replayed = replays(&a, new_tree.as_ref());

    let api_ok = match &api {
        Ok(v) => !matches!(v.get("ok"), Some(Value::Bool(false))),
        Err(_) => true,
    };
    let differs = !api_ok
        || behavior.as_ref().is_ok_and(Behavior::differs)
        || tests.as_ref().is_some_and(Tests::differs)
        || replayed.iter().any(|(_, r)| matches!(r, Ok((false, _))));
    let new_name = a.new.as_deref().unwrap_or("the working tree");
    if a.json {
        println!(
            "{}",
            to_json(&a, &api, &behavior, tests.as_ref(), &replayed, differs)
        );
    } else {
        let mut out = markdown(&a, new_name, &api, &behavior, tests.as_ref(), differs);
        if !replayed.is_empty() {
            out.push_str(
                "\n### Recorded runs (`ayu replay --against`)\n\n\
                 Each replayed on the new version with the recorded answers only; \
                 where it differs, never what.\n\n",
            );
            for (rec, r) in &replayed {
                match r {
                    Ok((_, s)) => out.push_str(&format!("- `{rec}`: {s}\n")),
                    Err(e) => out.push_str(&format!("- `{rec}`: not replayed: {e}\n")),
                }
            }
        }
        print!("{out}");
    }
    Ok(!(a.strict && differs))
}

fn fence(out: &mut String, lines: &[String]) {
    out.push_str("\n```\n");
    for l in lines {
        out.push_str(l);
        out.push('\n');
    }
    out.push_str("```\n");
}

fn percent(before: u64, after: u64) -> String {
    let p = (after as f64 / before.max(1) as f64 - 1.0) * 100.0;
    format!("{p:+.1}%")
}

fn markdown(
    a: &Args,
    new_name: &str,
    api: &std::result::Result<Value, String>,
    behavior: &std::result::Result<Behavior, String>,
    tests: Option<&Tests>,
    differs: bool,
) -> String {
    let mut out = String::new();
    out.push_str("## Change certificate\n\n");
    out.push_str(&format!(
        "`{}`: `{}` against {}. {}\n",
        a.program,
        a.old,
        if a.new.is_some() {
            format!("`{new_name}`")
        } else {
            new_name.to_string()
        },
        if differs {
            "It found differences, listed below."
        } else {
            "It found no difference of behavior."
        }
    ));

    out.push_str("\n### API (`ayu compat`)\n");
    match api {
        Ok(v) => {
            let mut lines = Vec::new();
            if let Some(Value::Arr(changes)) = v.get("changes") {
                for c in changes {
                    let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                    let mut line = format!("{}: {}: {}", s("verdict"), s("item"), s("reason"));
                    if let Some(Value::Arr(ex)) = c.get("example")
                        && !ex.is_empty()
                    {
                        let xs: Vec<String> = ex
                            .iter()
                            .map(|e| {
                                let f = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("");
                                format!("{} = {}", f("name"), f("value"))
                            })
                            .collect();
                        line += &format!("; e.g. when {}", xs.join(", "));
                    }
                    lines.push(line);
                }
            }
            let needs = v.get("needs").and_then(Value::as_str).unwrap_or("?");
            let unchanged = match v.get("unchanged") {
                Some(Value::Num(n)) => *n as u64,
                _ => 0,
            };
            out.push_str(&format!(
                "\n{} changed, {unchanged} unchanged; needs a {needs} bump{}.\n",
                lines.len(),
                if matches!(v.get("ok"), Some(Value::Bool(false))) {
                    ", which the versions do not make"
                } else {
                    ""
                }
            ));
            if !lines.is_empty() {
                fence(&mut out, &lines);
            }
        }
        Err(e) => {
            out.push_str("\nCould not run:\n");
            fence(&mut out, std::slice::from_ref(e));
        }
    }

    out.push_str("\n### Behavior (`ayu diff`)\n");
    match behavior {
        Ok(b) => {
            out.push_str(&format!(
                "\n{} the same (proved), {} different, {} not compared.\n",
                b.same,
                b.different.len(),
                b.not_compared.len()
            ));
            if !b.touched.is_empty() {
                out.push_str("\nThe functions in the changed lines:\n");
                fence(&mut out, &b.touched);
            }
            if !b.different.is_empty() {
                fence(&mut out, &b.different);
            }
            if !b.inputs.is_empty() {
                out.push_str(
                    "\n**On inputs**: those not compared whose text changed, old against new, \
                     on generated inputs and on the arguments the tests pass and the recorded runs \
                     make (only which call of which recording, never its values). \
                     Evidence, not a proof.\n",
                );
                fence(&mut out, &b.inputs);
            }
            if !b.other.is_empty() {
                fence(&mut out, &b.other);
            }
            if !b.not_compared.is_empty() {
                out.push_str("\n<details><summary>Not compared, and why</summary>\n");
                fence(&mut out, &b.not_compared);
                out.push_str("\n</details>\n");
            }
        }
        Err(e) => {
            out.push_str("\nCould not run:\n");
            fence(&mut out, std::slice::from_ref(e));
        }
    }

    if let Some(t) = tests {
        out.push_str("\n### Tests (`ayu test`)\n");
        if let Some(why) = &t.unrun {
            out.push_str(&format!("\nNot compared: {why}.\n"));
        } else {
            out.push_str(&format!(
                "\n{} with the same result and output, {} changed.\n",
                t.same,
                t.changed.len()
            ));
            if !t.changed.is_empty() {
                out.push('\n');
                for (name, what) in &t.changed {
                    out.push_str(&format!("- \"{name}\": {what}\n"));
                }
            }
            let changed: Vec<&(String, u64, u64)> =
                t.work.iter().filter(|(_, o, n)| o != n).collect();
            if !t.work.is_empty() {
                let before: u64 = t.work.iter().map(|w| w.1).sum();
                let after: u64 = t.work.iter().map(|w| w.2).sum();
                out.push_str(&format!(
                    "\n**Work** (the instructions the tests ran, the same at each run): \
                     {} before, {} after ({}); {} of {} tests changed.\n",
                    thousands(before),
                    thousands(after),
                    percent(before, after),
                    changed.len(),
                    t.work.len()
                ));
            }
            if !changed.is_empty() {
                let mut changed = changed;
                changed.sort_by(|x, y| {
                    let r = |w: &&(String, u64, u64)| (w.2 as f64 / w.1.max(1) as f64 - 1.0).abs();
                    r(y).total_cmp(&r(x))
                });
                out.push_str(
                    "\n| test | before | after | change |\n| --- | ---: | ---: | ---: |\n",
                );
                for (name, o, n) in changed.iter().take(WORK_SHOWN) {
                    out.push_str(&format!(
                        "| {name} | {} | {} | {} |\n",
                        thousands(*o),
                        thousands(*n),
                        percent(*o, *n)
                    ));
                }
                if changed.len() > WORK_SHOWN {
                    out.push_str(&format!("\nand {} more.\n", changed.len() - WORK_SHOWN));
                }
            }
        }
    }
    out
}

fn to_json(
    a: &Args,
    api: &std::result::Result<Value, String>,
    behavior: &std::result::Result<Behavior, String>,
    tests: Option<&Tests>,
    replayed: &[Replayed],
    differs: bool,
) -> String {
    let recordings: Vec<String> = replayed
        .iter()
        .map(|(rec, r)| match r {
            Ok((same, s)) => format!(
                r#"{{"recording":{},"same":{same},"summary":{}}}"#,
                quote(rec),
                quote(s)
            ),
            Err(e) => format!(r#"{{"recording":{},"error":{}}}"#, quote(rec), quote(e)),
        })
        .collect();
    let recordings = recordings.join(",");
    let strs = |xs: &[String]| {
        let q: Vec<String> = xs.iter().map(|x| quote(x)).collect();
        format!("[{}]", q.join(","))
    };
    let api = match api {
        Ok(v) => v.render(),
        Err(e) => format!(r#"{{"error":{}}}"#, quote(e)),
    };
    let behavior = match behavior {
        Ok(b) => format!(
            r#"{{"touched":{},"same":{},"different":{},"inputs":{},"other":{},"not_compared":{}}}"#,
            strs(&b.touched),
            b.same,
            strs(&b.different),
            strs(&b.inputs),
            strs(&b.other),
            strs(&b.not_compared)
        ),
        Err(e) => format!(r#"{{"error":{}}}"#, quote(e)),
    };
    let tests = match tests {
        None => "null".to_string(),
        Some(t) => match &t.unrun {
            Some(why) => format!(r#"{{"error":{}}}"#, quote(why)),
            None => {
                let changed: Vec<String> = t
                    .changed
                    .iter()
                    .map(|(n, w)| format!(r#"{{"test":{},"what":{}}}"#, quote(n), quote(w)))
                    .collect();
                let work: Vec<String> = t
                    .work
                    .iter()
                    .map(|(n, o, w)| format!(r#"{{"test":{},"before":{o},"after":{w}}}"#, quote(n)))
                    .collect();
                format!(
                    r#"{{"same":{},"changed":[{}],"work":[{}]}}"#,
                    t.same,
                    changed.join(","),
                    work.join(",")
                )
            }
        },
    };
    format!(
        r#"{{"program":{},"old":{},"new":{},"api":{api},"behavior":{behavior},"tests":{tests},"recordings":[{recordings}],"differs":{differs}}}"#,
        quote(&a.program),
        quote(&a.old),
        a.new.as_deref().map_or("null".to_string(), quote),
    )
}
