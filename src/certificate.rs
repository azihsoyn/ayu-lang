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
}

fn parse(args: &[String]) -> Result<Args> {
    let mut json = false;
    let mut strict = false;
    let mut from = Vec::new();
    let mut rest: Vec<&str> = Vec::new();
    for a in args {
        match a.as_str() {
            "--json" => json = true,
            "--strict" => strict = true,
            f if f.starts_with("--from=") => from.push(f["--from=".len()..].to_string()),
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
    let from: Vec<String> = a.from.iter().map(|p| format!("--from={p}")).collect();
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
    for line in out.lines().filter(|l| own(l)) {
        let line = without_trees(line);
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

/// `line` with the directory `ayu diff` extracted a version into
/// (`/tmp/ayu-diff-12-0/x/map/main.ayu`) written as `<old>/x/map/main.ayu`:
/// the reader's paths, not this machine's.
fn without_trees(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find("ayu-diff-") {
        let start = rest[..i].rfind([' ', '(', '`', '\'']).map_or(0, |s| s + 1);
        let end = rest[i..].find('/').map_or(rest.len(), |e| i + e);
        out.push_str(&rest[..start]);
        out.push_str("<old>");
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

    let api_ok = match &api {
        Ok(v) => !matches!(v.get("ok"), Some(Value::Bool(false))),
        Err(_) => true,
    };
    let differs = !api_ok
        || behavior.as_ref().is_ok_and(Behavior::differs)
        || tests.as_ref().is_some_and(Tests::differs);
    let new_name = a.new.as_deref().unwrap_or("the working tree");
    if a.json {
        println!("{}", to_json(&a, &api, &behavior, tests.as_ref(), differs));
    } else {
        print!(
            "{}",
            markdown(&a, new_name, &api, &behavior, tests.as_ref(), differs)
        );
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
            if !b.different.is_empty() {
                fence(&mut out, &b.different);
            }
            if !b.inputs.is_empty() {
                out.push_str(
                    "\n**On inputs**: those not compared whose text changed, old against new, \
                     on generated inputs and on the arguments the tests pass. Evidence, not a proof.\n",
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
    differs: bool,
) -> String {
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
            r#"{{"same":{},"different":{},"inputs":{},"other":{},"not_compared":{}}}"#,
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
        r#"{{"program":{},"old":{},"new":{},"api":{api},"behavior":{behavior},"tests":{tests},"differs":{differs}}}"#,
        quote(&a.program),
        quote(&a.old),
        a.new.as_deref().map_or("null".to_string(), quote),
    )
}
