//! `ayu mcp`: the toolchain as a Model Context Protocol server.
//!
//! An AI agent starts `ayu mcp` and talks JSON-RPC 2.0 to it over stdin and
//! stdout, one message per line (the MCP stdio transport). The tools answer
//! what an agent writing Ayu needs to ask:
//!
//! - `check`, `verify`, `test`, `lint`, `caps`, `why`: the commands, with
//!   their `--json` output. Each runs as its own `ayu` process, so a program that
//!   runs away is stopped after a time limit and the server goes on.
//! - `symbols`: the functions of a program, with their signatures,
//!   capabilities and contracts.
//! - `methods`: what a built-in type has, from the same source as the
//!   compiler's errors.
//! - `docs`: the sections of SPEC.md that match a query. The specification
//!   is compiled into `ayu`, so the answer always describes this version.
//! - `fmt`: source text, formatted.

use crate::json::{Value, quote};
use std::io::{BufRead, Write};
use std::path::Path;
use std::time::{Duration, Instant};

/// The protocol version this server speaks when the client asks for one it
/// does not know.
const PROTOCOL: &str = "2025-06-18";

const SPEC: &str = include_str!("../SPEC.md");

/// How long a command may run (`test` runs the program).
const TIME_LIMIT: Duration = Duration::from_secs(120);

/// Serves requests from `input` until it ends, writing replies to `output`.
pub fn serve(input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle(&line) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// The reply to one message, or `None` for a notification.
pub fn handle(line: &str) -> Option<String> {
    let msg = match crate::json::parse(line) {
        Ok(m) => m,
        Err(e) => return Some(error_reply("null", -32700, &format!("parse error: {e}"))),
    };
    let id = msg.get("id").map(Value::render)?;
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|v| ["2024-11-05", "2025-03-26", "2025-06-18"].contains(v))
                .unwrap_or(PROTOCOL);
            format!(
                r#"{{"protocolVersion":{},"capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"ayu","version":{}}},"instructions":{}}}"#,
                quote(version),
                quote(env!("CARGO_PKG_VERSION")),
                quote(INSTRUCTIONS)
            )
        }
        "ping" => "{}".into(),
        "tools/list" => format!(r#"{{"tools":[{}]}}"#, tool_list()),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or(Value::Obj(vec![]));
            match call(name, &args) {
                Ok(text) => tool_result(&text, false),
                Err(text) => tool_result(&text, true),
            }
        }
        _ => {
            return Some(error_reply(
                &id,
                -32601,
                &format!("unknown method '{method}'"),
            ));
        }
    };
    Some(format!(
        r#"{{"jsonrpc":"2.0","id":{id},"result":{result}}}"#
    ))
}

const INSTRUCTIONS: &str = "Tools for writing Ayu, a language compiled to WebAssembly with \
capabilities in function types, contracts proved with Z3, typed holes and structured \
concurrency. Ask `docs` before guessing syntax, `methods` for what a built-in type has, \
then `check` (type errors and typed holes), `verify` (contracts) and `test` after each change.";

fn error_reply(id: &str, code: i32, message: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":{code},"message":{}}}}}"#,
        quote(message)
    )
}

fn tool_result(text: &str, is_error: bool) -> String {
    format!(
        r#"{{"content":[{{"type":"text","text":{}}}],"isError":{is_error}}}"#,
        quote(text)
    )
}

/// A tool's argument: name, description, and whether it is required.
type Arg = (&'static str, &'static str, bool);

/// A tool: name, description, and its arguments.
type Tool = (&'static str, &'static str, &'static [Arg]);

const TOOLS: &[Tool] = &[
    (
        "check",
        "Type-check an Ayu program (a .ayu file or a package directory). Returns JSON: errors with spans, and every typed hole with its expected type and what is in scope.",
        &[PATH],
    ),
    (
        "verify",
        "Prove the program's contracts (requires, ensures, assert, loop invariants, no overflow) with Z3. Returns JSON goals, each proved, refuted with a counterexample, or unchecked with a reason.",
        &[PATH],
    ),
    (
        "coverage",
        "Find contracts that leave a function's result open: Z3 looks for two different results both `ensures` allow for the same arguments. Returns JSON like `check`, with a `coverage` list: each function determined, open (with the arguments and two results), or unchecked.",
        &[PATH],
    ),
    (
        "diff",
        "Compare each function's behavior with a git revision of the program, proved with Z3: same, different (with arguments on which the versions differ and what each does), added, removed, signature or contract changed, or not compared with a reason. Returns JSON.",
        &[
            (
                "old",
                "The git revision to compare with, such as `HEAD` or `main`",
                true,
            ),
            (
                "new",
                "Another revision to compare instead of the working tree",
                false,
            ),
            (
                "path",
                "A .ayu file or a package directory, relative to the server's working directory (default: the directory itself)",
                false,
            ),
        ],
    ),
    (
        "compat",
        "Check whether the public API (`pub` items) still serves callers of an older git revision: each change compatible, breaking or unknown, with a reason. Removed items, changed types, added capabilities, stronger `requires` and weaker `ensures` (proved with Z3, with a counterexample), struct fields and enum variants. Returns JSON with the semver bump needed (`needs`) and whether the bump between the versions is enough (`ok`).",
        &[
            (
                "old",
                "The git revision of the old version (default: the latest vX.Y.Z tag, else HEAD)",
                false,
            ),
            (
                "new",
                "Another revision to compare instead of the working tree",
                false,
            ),
            (
                "path",
                "A .ayu file or a package directory, relative to the server's working directory (default: the directory itself)",
                false,
            ),
        ],
    ),
    (
        "test",
        "Run the program's `test` blocks under the deterministic scheduler. Returns JSON results; a failing concurrent test gives the seed that replays it.",
        &[
            PATH,
            (
                "filter",
                "Run only tests whose name contains this text",
                false,
            ),
            (
                "preemptions",
                "Run every thread schedule with at most this many preemptions (such as 2), instead of one; the answer says whether all ran, and a failure gives the schedule that replays it",
                false,
            ),
        ],
    ),
    (
        "lint",
        "Run the built-in lint rules. Returns JSON findings with fixes.",
        &[PATH],
    ),
    (
        "caps",
        "List each function's capabilities (pure, or `with Net, Fs, ...`) and the host imports the compiled module needs.",
        &[PATH],
    ),
    (
        "why",
        "Explain why a variable had its value in a run recorded with `ayu run --record`: the binding that made it, the values, calls and conditions that went into that, back to capability calls (env_var, read_file, ...) and constants, as a JSON tree. The recording is replayed on the program built with instrumentation; secrets are shown as ***.",
        &[
            (
                "recording",
                "The .ayurec file the run was recorded to",
                true,
            ),
            (
                "at",
                "Where the variable is bound, as <file>:<line> (such as main.ayu:12); not needed with `output`",
                false,
            ),
            ("variable", "The variable bound there", false),
            (
                "nth",
                "Which time it was bound, from 1 (default: the last), for a line in a loop or a function called more than once",
                false,
            ),
            (
                "output",
                "Instead of a variable: the n-th line the program printed, from 1",
                false,
            ),
            (
                "program",
                "The program that was recorded (a .ayu file or a package directory), if not the file of `at`",
                false,
            ),
            (
                "depth",
                "How many levels of the tree to show (default 6)",
                false,
            ),
        ],
    ),
    (
        "endpoints",
        "List the program's typed HTTP endpoints (std/http): method, path, and the JSON request and response types each one takes, as JSON.",
        &[PATH],
    ),
    (
        "symbols",
        "List the program's functions: signature, capabilities, contracts (requires and ensures), and where each is declared.",
        &[PATH],
    ),
    (
        "methods",
        "List the methods of a built-in type, as `name(params)`.",
        &[(
            "type",
            "A built-in type: Int, Float, Char, Bool, String, Bytes, Array[Int], List[Int], Option[Int], Result[Int, String], Conn, Listener, Chan[Int], Task[Int]",
            true,
        )],
    ),
    (
        "docs",
        "Search the Ayu specification (the version of this `ayu`) and return the matching sections. Without a query, list the sections.",
        &[(
            "query",
            "Words to look for, such as `try_join` or `school failure`",
            false,
        )],
    ),
    (
        "fmt",
        "Format Ayu source text in the canonical style.",
        &[("source", "The source text", true)],
    ),
];

const PATH: Arg = (
    "path",
    "A .ayu file or a package directory, relative to the server's working directory",
    true,
);

fn tool_list() -> String {
    TOOLS
        .iter()
        .map(|(name, description, args)| {
            let props: Vec<String> = args
                .iter()
                .map(|(a, d, _)| {
                    format!(r#"{}:{{"type":"string","description":{}}}"#, quote(a), quote(d))
                })
                .collect();
            let required: Vec<String> = args
                .iter()
                .filter(|(_, _, r)| *r)
                .map(|(a, _, _)| quote(a))
                .collect();
            format!(
                r#"{{"name":{},"description":{},"inputSchema":{{"type":"object","properties":{{{}}},"required":[{}]}}}}"#,
                quote(name),
                quote(description),
                props.join(","),
                required.join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Runs a tool: its text, or the text of the error.
fn call(name: &str, args: &Value) -> Result<String, String> {
    let arg = |key: &str| args.get(key).and_then(Value::as_str);
    let path = || arg("path").ok_or_else(|| format!("'{name}' needs a `path`"));
    match name {
        "check" => command(&["check", "--json", path()?]),
        "verify" => command(&["check", "--verify", "--json", path()?]),
        "coverage" => command(&["check", "--coverage", "--json", path()?]),
        "diff" => {
            let mut a = vec![
                "diff",
                "--json",
                arg("old").ok_or("'diff' needs an `old` revision")?,
            ];
            a.extend(arg("new"));
            a.push(arg("path").unwrap_or("."));
            command(&a)
        }
        "compat" => {
            let mut a = vec!["compat", "--json"];
            match (arg("old"), arg("new")) {
                (Some(old), new) => {
                    a.push(old);
                    a.extend(new);
                }
                (None, Some(_)) => return Err("'compat' with `new` needs `old`".into()),
                (None, None) => {}
            }
            a.push(arg("path").unwrap_or("."));
            command(&a)
        }
        "test" => {
            let mut a = vec!["test", "--json", path()?];
            if let Some(k) = arg("preemptions") {
                a.extend(["--systematic", "--preemptions", k]);
            }
            a.extend(arg("filter"));
            command(&a)
        }
        "lint" => command(&["lint", "--json", path()?]),
        "caps" => command(&["caps", path()?]),
        "why" => {
            let mut a = vec![
                "why",
                "--json",
                arg("recording").ok_or("'why' needs a `recording`")?,
            ];
            match (arg("output"), arg("at"), arg("variable")) {
                (Some(n), _, _) => {
                    let program = arg("program").ok_or("'why' with `output` needs a `program`")?;
                    a.extend([program, "--output", n]);
                }
                (None, Some(at), Some(variable)) => {
                    a.extend([at, variable]);
                    if let Some(p) = arg("program") {
                        a.extend(["--program", p]);
                    }
                }
                _ => {
                    return Err("'why' needs `at` and `variable`, or `output` and `program`".into());
                }
            }
            for (key, flag) in [("nth", "--nth"), ("depth", "--depth")] {
                if let Some(v) = arg(key) {
                    a.extend([flag, v]);
                }
            }
            command(&a)
        }
        "endpoints" => command(&["endpoints", path()?]),
        "symbols" => symbols(path()?),
        "methods" => methods(arg("type").ok_or("'methods' needs a `type`")?),
        "docs" => Ok(docs(arg("query").unwrap_or(""))),
        "fmt" => {
            let source = arg("source").ok_or("'fmt' needs a `source`")?;
            crate::fmt::format(source).map_err(|e| e.to_string())
        }
        _ => Err(format!("unknown tool '{name}'")),
    }
}

/// Runs this `ayu` with `args`: what it printed. A command that finds
/// problems (a type error, a failed test) still answers; only one that
/// printed nothing is an error.
fn command(args: &[&str]) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("finding ayu: {e}"))?;
    let mut child = std::process::Command::new(exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("running ayu: {e}"))?;
    // Read both pipes while waiting, so a full pipe cannot stall the child.
    let mut out = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let out = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        s
    });
    let err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut err, &mut s);
        s
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if start.elapsed() > TIME_LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(format!("waiting for ayu: {e}")),
        }
    };
    let (out, err) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    let Some(status) = status else {
        return Err(format!(
            "`ayu {}` ran longer than {} s and was stopped (a test that never ends?)\n{out}{err}",
            args.join(" "),
            TIME_LIMIT.as_secs()
        ));
    };
    let printed = !out.trim().is_empty();
    let text = match (out.trim().is_empty(), err.trim().is_empty()) {
        (false, true) => out,
        (true, false) => err,
        (true, true) => "ok".into(),
        (false, false) => format!("{out}\n{err}"),
    };
    if status.success() || printed {
        Ok(text)
    } else {
        Err(text)
    }
}

/// The program's functions as JSON.
fn symbols(path: &str) -> Result<String, String> {
    let mut files = Vec::new();
    let program = crate::check_path(Path::new(path), crate::Mode::Build, &mut files)
        .map_err(|e| crate::package::describe(&files, &e))?;
    let clauses = |func: &str, kind: crate::typeck::SiteKind| -> Value {
        Value::Arr(
            program
                .sites
                .iter()
                .filter(|s| s.kind == kind && s.func == func)
                .map(|s| Value::Str(s.text.clone()))
                .collect(),
        )
    };
    // What the prelude's traits declare shows up in every program's
    // signatures: leave out what an empty program has too.
    static PRELUDE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let prelude = PRELUDE.get_or_init(|| {
        crate::check("")
            .map(|p| p.signatures.into_iter().map(|s| s.name).collect())
            .unwrap_or_default()
    });
    let out: Vec<Value> = program
        .signatures
        .iter()
        .filter(|sig| !prelude.contains(&sig.name))
        .map(|sig| {
            let f = program.funcs.iter().find(|f| f.name == sig.name);
            let mut members = vec![
                ("name".to_string(), Value::Str(sig.name.clone())),
                ("signature".to_string(), Value::Str(sig.signature.clone())),
                (
                    "capabilities".to_string(),
                    Value::Arr(
                        sig.effects
                            .to_string()
                            .split(", ")
                            .filter(|c| !c.is_empty())
                            .map(|c| Value::Str(c.to_string()))
                            .collect(),
                    ),
                ),
                (
                    "requires".to_string(),
                    clauses(&sig.name, crate::typeck::SiteKind::Requires),
                ),
                (
                    "ensures".to_string(),
                    clauses(&sig.name, crate::typeck::SiteKind::Ensures),
                ),
            ];
            if let Some(f) = f {
                members.push(("exported".into(), Value::Bool(f.export)));
                if let Some(file) = files.get(f.span.file as usize) {
                    members.push(("file".into(), Value::Str(file.display().to_string())));
                }
                members.push(("line".into(), Value::Num(f.span.line as f64)));
                members.push(("col".into(), Value::Num(f.span.col as f64)));
            }
            Value::Obj(members)
        })
        .collect();
    Ok(Value::Arr(out).render())
}

/// The methods of a built-in type, as the compiler's error for a missing
/// method lists them.
fn methods(ty: &str) -> Result<String, String> {
    if !ty
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '[' | ']' | ',' | ' ' | '(' | ')'))
    {
        return Err(format!("'{ty}' is not a type"));
    }
    let probe = format!("fn probe(x: {ty}) {{ let _ = x.ayu_no_such_method() }}");
    let message = match crate::check(&probe) {
        Ok(_) => return Err(format!("{ty} has a method named ayu_no_such_method")),
        Err(e) => e.to_string(),
    };
    match message.split_once("; it has ") {
        Some((_, list)) => {
            let list = list.trim_end();
            let (rest, last) = list.rsplit_once(" and ").unwrap_or(("", list));
            let mut names: Vec<&str> = rest.split(", ").filter(|s| !s.is_empty()).collect();
            names.push(last);
            Ok(names.join("\n"))
        }
        None => Err(message),
    }
}

/// The sections of the specification that mention the most of the query's
/// words, best first; without a query, every section's heading.
fn docs(query: &str) -> String {
    let sections = sections(SPEC);
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| w.trim_matches('`').to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return sections
            .iter()
            .map(|(h, _)| h.as_str())
            .collect::<Vec<_>>()
            .join("\n");
    }
    let mut scored: Vec<(usize, usize, &(String, String))> = sections
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let text = s.1.to_lowercase();
            let hits: usize = words.iter().map(|w| text.matches(w.as_str()).count()).sum();
            let all = words.iter().all(|w| text.contains(w.as_str()));
            (hits > 0).then_some((hits + if all { 1000 } else { 0 }, i, s))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    if scored.is_empty() {
        return format!("nothing in the specification mentions '{query}'");
    }
    scored
        .iter()
        .take(3)
        .map(|(_, _, (_, body))| {
            const MAX: usize = 12_000;
            if body.len() > MAX {
                let mut end = MAX;
                while !body.is_char_boundary(end) {
                    end -= 1;
                }
                format!("{}\n[... the section goes on]", &body[..end])
            } else {
                body.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n---\n\n")
}

/// The specification split at `##` and `###` headings: (heading, text).
fn sections(spec: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut fence = false;
    for line in spec.lines() {
        if line.starts_with("```") {
            fence = !fence;
        }
        if !fence && (line.starts_with("## ") || line.starts_with("### ")) {
            out.push((
                line.trim_start_matches('#').trim().to_string(),
                String::new(),
            ));
        }
        if let Some((_, body)) = out.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(reply: &str) -> Value {
        crate::json::parse(reply)
            .unwrap()
            .get("result")
            .cloned()
            .unwrap()
    }

    fn text(reply: &str) -> String {
        let r = result(reply);
        let Some(Value::Arr(content)) = r.get("content") else {
            panic!("{reply}")
        };
        content[0]
            .get("text")
            .and_then(Value::as_str)
            .unwrap()
            .to_string()
    }

    fn call(tool: &str, args: &str) -> String {
        handle(&format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{tool}","arguments":{args}}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn speaks_the_protocol() {
        let init = handle(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#).unwrap();
        assert_eq!(
            result(&init).get("protocolVersion"),
            Some(&Value::Str("2025-03-26".into()))
        );
        assert_eq!(
            handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            None
        );
        let list = handle(r#"{"jsonrpc":"2.0","id":"a","method":"tools/list"}"#).unwrap();
        let Some(Value::Arr(tools)) = result(&list).get("tools").cloned() else {
            panic!("{list}")
        };
        assert_eq!(tools.len(), TOOLS.len());
        assert!(list.starts_with(r#"{"jsonrpc":"2.0","id":"a","#));
        let unknown = handle(r#"{"jsonrpc":"2.0","id":2,"method":"nope"}"#).unwrap();
        assert!(unknown.contains("-32601"), "{unknown}");
        assert!(handle("{").unwrap().contains("-32700"));
    }

    #[test]
    fn answers_docs_methods_and_fmt() {
        let methods = text(&call("methods", r#"{"type":"Conn"}"#));
        assert_eq!(
            methods,
            "read()\nwrite(text)\nread_bytes()\nwrite_bytes(bytes)\nset_deadline(ms)\nclose()"
        );
        let string = text(&call("methods", r#"{"type":"String"}"#));
        assert!(string.lines().any(|l| l == "split(sep)"), "{string}");
        let docs = text(&call("docs", r#"{"query":"try_join"}"#));
        assert!(docs.contains("try_join"), "{docs}");
        let headings = text(&call("docs", "{}"));
        assert!(
            headings.lines().any(|l| l == "12.9 Executables"),
            "{headings}"
        );
        let formatted = text(&call("fmt", r#"{"source":"fn f(x:Int)->Int=x+1"}"#));
        assert_eq!(formatted, "fn f(x: Int) -> Int = x + 1\n");
        let missing = call("methods", "{}");
        assert!(missing.contains(r#""isError":true"#), "{missing}");
    }
}
