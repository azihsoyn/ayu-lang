// Tracing, profiles and logs.
mod common;
use common::*;

#[test]
fn trace_costs_of_lint_findings() {
    // `g` runs inside `map`'s calls of a closure: it counts for `f` at any
    // depth. Each call of `f` is measured for itself, recursion included.
    let src = "
fn g(x: Int) -> Int = x + 1
fn f(n: Int) -> Int {
  let ys = (0..n).to_list().map(fn(x: Int) -> Int { g(x) })
  if n > 0 { ys.len() + f(n - 1) } else { 0 }
}
pub fn main() -> Int = f(3)
";
    let spans = traced(src, "main", &[]);
    let c = ayu::trace::cost(&spans, "f", Some("g"));
    assert_eq!((c.calls, c.inner, c.most), (4, 3 + 2 + 1, 3));
    assert!(c.ns > 0);
    let own = ayu::trace::cost(&spans, "f", None);
    assert_eq!((own.calls, own.inner), (4, 0));
    assert!(own.ns > 0 && own.ns <= ayu::trace::run_time(&spans));
    let none = ayu::trace::cost(&spans, "main", Some("missing"));
    assert_eq!((none.calls, none.inner, none.ns), (1, 0, 0));
}

#[test]
fn every_call_is_a_span() {
    let spans = traced(&example("fib"), "fib", &[3]);
    assert_eq!(
        tree(&spans),
        [
            "fib <- -",
            "fib <- fib",
            "fib <- fib",
            "fib <- fib",
            "fib <- fib"
        ]
    );
    assert!(spans.iter().all(|s| s.start <= s.end && s.line == 3));
    // Generic instances are named after their type arguments.
    let spans = traced(&example("generics"), "main", &[]);
    assert!(
        spans.iter().any(|s| s.name == "length[Int]"),
        "{:?}",
        tree(&spans)
    );
}

#[test]
fn early_returns_and_ensures_close_their_spans() {
    let src = "
fn first_neg(a: Int, b: Int) -> Int {
  if a < 0 {
    return a
  }
  b
}
fn checked(x: Int) -> Int ensures result >= x = first_neg(x, x + 1)
pub fn main() -> Int = checked(1) + checked(2)";
    let spans = traced(src, "main", &[]);
    assert_eq!(
        tree(&spans),
        [
            "main <- -",
            "checked <- main",
            "first_neg <- checked",
            "checked <- main",
            "first_neg <- checked",
        ]
    );
    let src =
        "fn f(x: Int) -> Int { if x > 0 { return x }; 0 }\npub fn main() -> Int = f(1) + f(-1)";
    assert_eq!(
        tree(&traced(src, "main", &[])),
        ["main <- -", "f <- main", "f <- main"]
    );
}

#[test]
fn a_failure_marks_the_open_spans() {
    let src = "
fn pos(n: Int where n > 0) -> Int = n
fn go(x: Int) -> Int = pos(x - 5)
pub fn main() -> Int = go(3)";
    let spans = traced(src, "main", &[]);
    assert_eq!(tree(&spans), ["main <- - !", "go <- main !", "pos <- go !"]);
    assert!(
        spans[2]
            .error
            .as_ref()
            .unwrap()
            .contains("'pos' requires n > 0")
    );
    assert!(
        spans[0]
            .error
            .as_ref()
            .unwrap()
            .contains("in a call made from here")
    );
}

#[test]
fn tracing_is_off_unless_the_host_enables_it() {
    let (_, host) = run(&wasm(&example("fib")), "fib", &[10], false).unwrap();
    assert!(host.trace.is_none());
    // A module built without trace points still runs, and records nothing.
    let wasm = wasm_no_trace(&example("fib"));
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (result, host) = run_with(&wasm, "fib", &[10], options).unwrap();
    assert_eq!(result, Some(55));
    assert!(host.trace.unwrap().events.is_empty());
}

/// `ayu build`'s module expands small functions in place, as a module
/// without trace points does, and such a function has no span of its own
/// (SPEC §12.7). What is not expanded keeps its span, with the right
/// parent, and a failure still marks every span that is open: the known
/// failure of leaving spans out is a trace whose spans no longer nest, or a
/// parent that never closes.
#[test]
fn a_module_built_to_deploy_leaves_out_the_spans_of_what_it_expands() {
    let src = "
fn double(n: Int) -> Int = n * 2
fn sum_to(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < n {
    total = total + double(i)
    i = i + 1
  }
  total
}
fn pos(n: Int where n > 0) -> Int = n
fn go(x: Int) -> Int = sum_to(x) + pos(x - 5)
pub fn main() -> Int = go(8)
pub fn fails() -> Int = go(3)";
    let program = ayu::check_to_compile(src, ayu::Mode::Build).unwrap();
    let built = |expand: bool| {
        let options = ayu::codegen::Options {
            trace: true,
            expand,
            ..ayu::codegen::Options::default()
        };
        let wasm = ayu::codegen::generate(&program, options);
        wasmparser::validate(&wasm).expect("generated module must validate");
        wasm
    };
    // A run made to trace has a span for every function.
    let every = tree(&spans_of(&built(false), "main", &[]));
    assert_eq!(
        every.iter().filter(|s| s.starts_with("double <- ")).count(),
        8
    );
    assert!(every.contains(&"go <- main".to_string()), "{every:?}");
    // The module to deploy: `double` and `go` are written where they are
    // called. `sum_to`, with its loop, and `pos`, with its `requires`, are
    // calls, and the parent of their spans is the function that `go` was
    // written in.
    let module = built(true);
    let (result, _) = run(&module, "main", &[], false).unwrap();
    assert_eq!(result, Some(59));
    assert_eq!(
        tree(&spans_of(&module, "main", &[])),
        ["main <- -", "sum_to <- main", "pos <- main"]
    );
    // A failure under what was expanded marks the spans that are open.
    let spans = spans_of(&module, "fails", &[]);
    assert_eq!(
        tree(&spans),
        ["fails <- - !", "sum_to <- fails", "pos <- fails !"]
    );
    let error = spans[2].error.as_ref().unwrap();
    assert!(error.contains("'pos' requires n > 0"), "{error}");
}

/// In `ayu build`'s module a function's span is made by a function of its
/// own, so that tracing turned off costs one read where a function begins
/// (SPEC §12.7). What is not expanded has the spans a run made to trace
/// has: the known failures of moving trace points out of a function are a
/// span left open by an early return or a failure, a span made twice by a
/// function that calls itself, and a task or a program that turned tracing
/// off still being traced.
#[test]
fn a_module_built_to_deploy_has_the_spans_of_what_it_does_not_expand() {
    // (A function with a `requires` stays a call.)
    let programs = [
        // A function that calls itself, with a result in two values.
        "
fn depth(n: Int where n >= 0) -> Result[Int, String] {
  if n == 0 {
    return Err(\"bottom\")
  }
  if n == 1 {
    return Ok(1)
  }
  Ok(depth(n - 1)? + 1)
}
pub fn main() -> Int = match depth(4) { Ok(n) => n, Err(_) => -1 } + match depth(0) { Ok(n) => n, Err(_) => -1 }",
        // Early returns, an `ensures`, and a loop.
        "
fn first_neg(a: Int where a > -100, b: Int) -> Int {
  if a < 0 {
    return a
  }
  var i = 0
  while i < b {
    if i == 3 {
      return i
    }
    i = i + 1
  }
  b
}
fn checked(x: Int where x > -100) -> Int ensures result >= -1 = first_neg(x, x + 1)
pub fn main() -> Int = checked(1) + checked(-1) + checked(7)",
        // A failure, two calls down.
        "
fn pos(n: Int where n > 0) -> Int = n
fn go(x: Int where x < 100) -> Int = pos(x - 5) + pos(x)
pub fn main() -> Int = go(9) + go(3)",
        // Tracing turned off and on.
        "
fn leaf(n: Int where n > 0) -> Int = n + 1
fn before(n: Int where n > 0) -> Int = leaf(n)
fn during(n: Int where n > 0) -> Int = leaf(n + 1)
fn after(n: Int where n > 0) -> Int = leaf(n + 2)
pub fn main() -> Int with Log {
  let a = before(1)
  set_tracing(false)
  let b = during(1)
  set_tracing(true)
  a + b + after(1)
}",
    ];
    let built = |src: &str, expand: bool| {
        let program = ayu::check_to_compile(src, ayu::Mode::Build).unwrap();
        let options = ayu::codegen::Options {
            trace: true,
            expand,
            ..ayu::codegen::Options::default()
        };
        let wasm = ayu::codegen::generate(&program, options);
        wasmparser::validate(&wasm).expect("generated module must validate");
        wasm
    };
    for src in programs {
        let every = tree(&spans_of(&built(src, false), "main", &[]));
        assert!(every.len() > 3, "{every:?}");
        let module = built(src, true);
        assert_eq!(tree(&spans_of(&module, "main", &[])), every, "{src}");
        // With tracing off it runs the same, and records nothing.
        let traced = run_with(&built(src, false), "main", &[], RunOptions::default())
            .map(|r| r.0)
            .map_err(|e| e.to_string());
        let plain = run_with(&module, "main", &[], RunOptions::default())
            .map(|(result, host)| {
                assert!(host.trace.is_none());
                result
            })
            .map_err(|e| e.to_string());
        assert_eq!(plain, traced, "{src}");
    }
    // Each task has its own thread, and its spans.
    let src = "
fn leaf(n: Int where n > 0) -> Int = n + 1
fn work(n: Int where n > 0) -> Int = leaf(n) * 2
fn fan() -> Result[Int, String] with Spawn {
  let a = spawn work(1)
  let b = spawn work(2)
  Ok(a.join()? + b.join()?)
}
pub fn main() -> Int with Spawn = match fan() { Ok(n) => n, Err(_) => 0 }";
    let spans = spans_of(&built(src, true), "main", &[]);
    let mut lines = tree(&spans);
    lines[2..].sort();
    assert_eq!(
        lines,
        [
            "main <- -",
            "fan <- main",
            "leaf <- work",
            "leaf <- work",
            "work <- fan",
            "work <- fan",
        ]
    );
    let work: Vec<&Span> = spans.iter().filter(|s| s.name == "work").collect();
    assert_ne!(work[0].tid, work[1].tid);
}

/// What an export sends, for each version of OpenTelemetry's conventions
/// Ayu writes (SPEC §12.7): kept in tests/data/otlp, so that a changed name
/// or shape shows in a pull request's diff. `AYU_UPDATE_SNAPSHOTS=1` writes
/// them again.
#[test]
fn otlp_exports_are_snapshots() {
    use ayu::semconv::Name;
    use ayu::semconv::{Otel, Version};
    use ayu::trace::{Attr, ClientNote};
    let mut spans = vec![
        span("main", 0, 3_000, None),
        span("fetch", 500, 2_500, Some(0)),
        span("GET", 1_000, 2_000, Some(1)),
    ];
    spans[1].error = Some("boom".into());
    spans[2].tid = 1;
    spans[2].client = Some(ClientNote {
        name: "GET".into(),
        attrs: vec![
            (Name::HttpRequestMethod, Attr::Str("GET".into())),
            (Name::ServerAddress, Attr::Str("api.example.com".into())),
            (Name::ServerPort, Attr::Int(443)),
            (Name::UrlScheme, Attr::Str("https".into())),
            (Name::HttpResponseStatusCode, Attr::Int(503)),
            (Name::ErrorType, Attr::Str("503".into())),
        ],
        error: Some("503".into()),
    });
    let cases = [
        (
            "1.26",
            Otel {
                version: Version::V1_26,
                also: None,
                development: false,
            },
        ),
        (
            "1.45",
            Otel {
                version: Version::V1_45,
                also: None,
                development: false,
            },
        ),
        (
            "1.45+1.26",
            Otel {
                version: Version::V1_45,
                also: Some(Version::V1_26),
                development: false,
            },
        ),
        (
            "1.45+development",
            Otel {
                version: Version::V1_45,
                also: None,
                development: true,
            },
        ),
    ];
    for (name, otel) in cases {
        let got = ayu::trace::otlp_json(&spans, "svc", "main.ayu", 1_000_000_000, 7, otel)
            .replace(env!("AYU_VERSION"), "<ayu version>")
            + "\n";
        let path = format!("tests/data/otlp/{name}.json");
        if std::env::var_os("AYU_UPDATE_SNAPSHOTS").is_some() {
            std::fs::create_dir_all("tests/data/otlp").unwrap();
            std::fs::write(&path, &got).unwrap();
        }
        let want = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("{path} is missing; run with AYU_UPDATE_SNAPSHOTS=1"));
        assert_eq!(
            got, want,
            "{path} differs; if the change is meant, run with AYU_UPDATE_SNAPSHOTS=1 and review it"
        );
    }
}

/// Every attribute name an export writes comes from the table in
/// src/semconv.rs (SPEC §12.7): none is written anywhere else.
#[test]
fn otel_names_come_from_one_table() {
    let names: Vec<&str> = ayu::semconv::NAMES
        .iter()
        .flat_map(|n| ayu::semconv::VERSIONS.iter().filter_map(|v| n.key(*v)))
        .collect();
    for file in [
        "src/trace.rs",
        "src/runtime/http.rs",
        "src/log.rs",
        "src/exe.rs",
        "src/main.rs",
    ] {
        let src = std::fs::read_to_string(file).unwrap();
        for name in &names {
            assert!(
                !src.contains(&format!("\"{name}\"")),
                "{file} writes \"{name}\" itself; take it from ayu::semconv"
            );
        }
    }
}

#[test]
fn profile_counts_self_and_total_time() {
    // main [0, 100) calls f [10, 60), which calls f [20, 40) recursively, then g [70, 90).
    let spans = [
        span("main", 0, 100_000, None),
        span("f", 10_000, 60_000, Some(0)),
        span("f", 20_000, 40_000, Some(1)),
        span("g", 70_000, 90_000, Some(0)),
    ];
    let p = ayu::trace::profile(&spans);
    // f: self 30 + 20 = 50us; total counts only the outermost call: 50us.
    assert!(
        p.table.contains("     0.050ms      0.050ms          2  f"),
        "{}",
        p.table
    );
    assert!(
        p.table
            .contains("     0.030ms      0.100ms          1  main"),
        "{}",
        p.table
    );
    assert_eq!(p.folded, "main 30\nmain;f 30\nmain;f;f 20\nmain;g 20\n");
}

#[test]
fn trace_outputs() {
    let mut spans = vec![
        span("main", 0, 2_000, None),
        span("f \"x\"", 500, 1_500, Some(0)),
    ];
    spans[1].error = Some("boom".into());
    let chrome = ayu::trace::chrome_json(&spans, "a.ayu");
    assert!(chrome.starts_with(r#"{"displayTimeUnit":"ms","traceEvents":[{"name":"thread_name","ph":"M","pid":1,"tid":0,"args":{"name":"main"}},{"name":"main","ph":"X","pid":1,"tid":0,"ts":0.000,"dur":2.000,"#), "{chrome}");
    assert!(
        chrome.contains(r#""name":"f \"x\"""#) && chrome.contains(r#""error":"boom""#),
        "{chrome}"
    );

    let otlp = ayu::trace::otlp_json(&spans, "svc", "a.ayu", 1_000_000_000, 7, Default::default());
    assert!(
        otlp.contains(r#"{"key":"service.name","value":{"stringValue":"svc"}}"#),
        "{otlp}"
    );
    assert!(
        otlp.contains(r#""startTimeUnixNano":"1000000500","endTimeUnixNano":"1000001500""#),
        "{otlp}"
    );
    assert!(
        otlp.contains(r#"{"key":"code.lineno","value":{"intValue":"1"}}"#),
        "{otlp}"
    );
    assert!(
        otlp.contains(r#""status":{"code":2,"message":"boom"}"#),
        "{otlp}"
    );
    // Both spans share the trace id; the child points at the parent.
    let field = |name: &str| -> Vec<String> {
        otlp.split(&format!("\"{name}\":\""))
            .skip(1)
            .map(|s| s[..s.find('"').unwrap()].to_string())
            .collect()
    };
    let (traces, ids, parents) = (field("traceId"), field("spanId"), field("parentSpanId"));
    assert_eq!(traces.len(), 2);
    assert_eq!(traces[0], traces[1]);
    assert_eq!(traces[0].len(), 32);
    assert_eq!(parents, [ids[0].clone()]);
}

#[test]
fn caps_lists_trace_imports_apart_from_capabilities() {
    let report = ayu::caps::report(&ayu::check("pub fn f() -> Int = 1").unwrap());
    assert!(
        report.contains("imports: none (the module cannot touch the outside world)"),
        "{report}"
    );
    assert!(
        report.contains("observability (not a capability; only observes)"),
        "{report}"
    );
}

// ---------------------------------------------------------------- names

#[test]
fn functions_are_named_in_the_module() {
    let wasm = wasm(&example("contracts"));
    let mut names = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        if let Ok(wasmparser::Payload::CustomSection(c)) = payload
            && let wasmparser::KnownCustom::Name(reader) = c.as_known()
        {
            for sub in reader {
                if let Ok(wasmparser::Name::Function(map)) = sub {
                    for n in map {
                        names.push(n.unwrap().name.to_string());
                    }
                }
            }
        }
    }
    assert_eq!(
        names,
        [
            "ayu:stdio.print",
            "ayu:trace.enter",
            "ayu:trace.exit",
            "max",
            "clamp",
            "fact",
            "main",
            // (`ayu.alloc` is not: nothing here allocates.)
            "max.body",
            "clamp.body",
            "fact.body",
        ]
    );
}

#[test]
fn spans_follow_spawn() {
    let src = "
fn leaf(n: Int) -> Int = n + 1
fn work(n: Int) -> Int = leaf(n) * 2
fn fan() -> Result[Int, String] with Spawn {
  let a = spawn work(1)
  let b = spawn work(2)
  Ok(a.join()? + b.join()?)
}
pub fn main() -> Int with Spawn = match fan() { Ok(n) => n, Err(_) => 0 }";
    let spans = traced(src, "main", &[]);
    let mut lines = tree(&spans);
    lines[2..].sort();
    assert_eq!(
        lines,
        [
            "main <- -",
            "fan <- main",
            "leaf <- work",
            "leaf <- work",
            "work <- fan",
            "work <- fan",
        ]
    );
    // Each task has its own thread; its first span's parent is on the spawning thread.
    let work: Vec<&Span> = spans.iter().filter(|s| s.name == "work").collect();
    assert_ne!(work[0].tid, work[1].tid);
    for w in &work {
        assert_eq!(spans[w.parent.unwrap()].tid, 0);
    }
    let chrome = ayu::trace::chrome_json(&spans, "x.ayu");
    assert!(
        chrome.contains(r#""ph":"s""#) && chrome.contains(r#""ph":"f""#),
        "{chrome}"
    );
    assert!(chrome.contains(r#""args":{"name":"task 1"}"#), "{chrome}");
    let p = ayu::trace::profile(&spans);
    assert!(p.table.contains("on 3 threads"), "{}", p.table);
    assert!(p.folded.contains("main;fan;work;leaf "), "{}", p.folded);
}

#[test]
fn a_failed_task_marks_its_spans() {
    let src = "
fn pos(n: Int where n > 0) -> Int = n
fn bad(x: Int) -> Int = pos(x)
fn slow(n: Int) -> Int { var i = 0; while i < n { i = i + 1 }; i }
pub fn main() -> Int with Spawn {
  let t = spawn bad(0)
  slow(3000000) + t.join().unwrap_or(0)
}";
    let spans = traced(src, "main", &[]);
    let pos = spans.iter().find(|s| s.name == "pos").unwrap();
    assert!(
        pos.error
            .as_deref()
            .unwrap()
            .starts_with("precondition failed at 2:15"),
        "{pos:?}"
    );
    // The task's spans end when the task failed, not when the run ended.
    let main = &spans[0];
    assert!(pos.end < main.end, "{spans:?}");
    assert!(
        main.error
            .as_deref()
            .unwrap()
            .starts_with("precondition failed")
    );
}

#[test]
fn provenance_is_visible_only_in_logs() {
    // No expression reads it, so pure code cannot tell equal errors apart.
    let only = |what: &str| {
        format!(
            "'{what}' does not exist: an error's provenance is visible only in logs, so equal errors stay equal in pure code; log the error, `log_error(t\"failed: ${{e}}\")` (with `Log`), to see where it went"
        )
    };
    let m = "fn f(r: Result[Int, String]) -> List[String] = match r {\n  Ok(_) => Nil\n  Err(e) => error_trace(e)\n}";
    assert_eq!(compile_err(m), format!("3:13: {}", only("error_trace")));
    assert_eq!(
        compile_err("fn f(e: String) -> Int = error_notes(e).len()"),
        format!("1:26: {}", only("error_notes"))
    );
    assert_eq!(
        compile_err("fn f(r: Result[Int, String]) -> List[String] = r.trace()"),
        format!("1:49: {}", only("r.trace()"))
    );
    assert_eq!(
        compile_err("fn f(r: Result[Int, String]) -> Int = r.notes().len()"),
        format!("1:40: {}", only("r.notes()"))
    );
    // A program's own function of that name is its own.
    assert_eq!(
        call(
            "fn error_trace(n: Int) -> Int = n + 1\npub fn main() -> Int = error_trace(1)",
            "main",
            &[]
        ),
        Some(2)
    );
    // `.context` is `.note` now.
    assert_eq!(
        compile_err("fn f(r: Result[Int, String]) -> Result[Int, String] = r.context(t\"x\")"),
        "1:56: type Result has no method 'context'; a note on an error is `r.note(t\"...\")`"
    );
    // Only the prelude's impls of `Template` are given a provenance.
    let own = "struct Seen { n: Int }
impl Template[String] for Seen {
  fn from_template(pieces: Array[String], parts: Array[String]) -> Seen = Seen { n: 0 }
  fn from_template_errors(pieces: Array[String], parts: Array[String], names: Array[String], errors: Array[List[ErrorStep]]) -> Seen =
    Seen { n: errors.len() }
}
pub fn main() -> Int = 0";
    assert!(
        compile_err(own).contains("'from_template_errors' is the prelude's"),
        "{}",
        compile_err(own)
    );
    // The prelude's own helpers are its own.
    assert!(
        compile_err("fn f(e: String) -> Result[Int, String] = error_with(e, Nil)")
            .contains("unknown function 'error_with'")
    );
    // A note is a log message: a Secret in it is an error, with the way out.
    let err = compile_err(
        "fn f(r: Result[Int, String], key: Secret[String]) -> Result[Int, String] = r.note(t\"with ${key}\")",
    );
    assert!(err.contains("take the value out with `.expose()`"), "{err}");
    assert!(
        compile_err("fn f(r: Result[Int, String]) -> Result[Int, String] = r.note(\"plain\")")
            .contains("expected LogMessage, found String")
    );
    // The hidden field is not part of a pattern's value.
    assert_eq!(
        compile_err(
            "fn f(r: Result[Int, String]) -> Int = match r {\n  Ok(_) => 1\n  Err(\"x\") => 2\n}"
        ),
        "1:39: non-exhaustive match: not covered: Err(..)"
    );
}

#[test]
fn logs_write_an_errors_provenance() {
    let src = r#"fn read(path: String) -> Result[String, String] =
  if path == "" { Err("no path") } else { Ok("port=80") }

fn load(path: String) -> Result[Int, String] {
  let text = read(path).note(t"reading config ${path}")?
  Ok(text.len())
}

pub fn main() with Log {
  match load("") {
    Ok(_) => {}
    Err(e) => log_error(t"start failed: ${e}")
  }
  let r = load("")
  log_warn(t"again: ${r}")
  log_info(t"fine: ${load("x")}")
}
"#;
    let src = src
        .replacen("fn read(", "fn fetch(", 1)
        .replacen("read(path)", "fetch(path)", 1);
    let (out, _) = run_logs("provenance", &src, &[], &[]);
    let lines: Vec<String> = out.lines().map(timeless).collect();
    let trace = r#""err.trace":["main.ayu:2 fetch","main.ayu:5 load"]"#;
    let notes = r#""err.notes":[{"msg":"reading config ","template":"reading config {path}","attrs":{"path":""}}]"#;
    assert_eq!(
        lines,
        [
            format!(
                r#"{{"level":"error","msg":"start failed: no path","template":"start failed: {{e}}","e":"no path",{trace},{notes}}}"#
            ),
            format!(
                r#"{{"level":"warn","msg":"again: Err(no path)","template":"again: {{r}}","r":{{"err":"no path"}},{trace},{notes}}}"#
            ),
            // An `Ok` has none.
            r#"{"level":"info","msg":"fine: Ok(7)","template":"fine: {arg0}","arg0":{"ok":7}}"#
                .to_string(),
        ]
    );
}

#[test]
fn logs_are_json_lines() {
    let (out, _) = run_logs("json", LOGS, &[], &[]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "{out}");
    assert_eq!(lines[0], "before");
    assert_eq!(
        timeless(lines[1]),
        r#"{"level":"info","msg":"user 42 <***> signed in from 10.0.0.1 {not a hole} 43 [1, 2]","template":"user {user.id} <{user.email}> signed in from {ip} {{not a hole}} {arg3} {arg4}","user.id":42,"user.email":"***","ip":"10.0.0.1","arg3":43,"arg4":[1,2]}"#
    );
    assert_eq!(
        timeless(lines[2]),
        r#"{"level":"warn","msg":"slow: 1.5 true x \"q\"","template":"slow: {arg0} {arg1} {arg2} \"q\"","arg0":1.5,"arg1":true,"arg2":"x"}"#
    );
    // The same hole twice is one attribute.
    assert_eq!(
        timeless(lines[3]),
        r#"{"level":"error","msg":"failed for 10.0.0.110.0.0.1","template":"failed for {ip}{ip}","ip":"10.0.0.1"}"#
    );
    assert_eq!(lines[4], "after");
    // The address never reaches the log.
    assert!(!out.contains("ann@"), "{out}");
}

#[test]
fn logs_filter_by_level_and_name_the_service() {
    let (out, _) = run_logs(
        "level",
        LOGS,
        &[],
        &[("AYU_LOG_LEVEL", "debug"), ("OTEL_SERVICE_NAME", "shop")],
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 6, "{out}");
    assert_eq!(
        timeless(lines[1]),
        r#"{"level":"debug","msg":"checking 42","template":"checking {user.id}","service":"shop","user.id":42}"#
    );
    let (out, _) = run_logs("error", LOGS, &[], &[("AYU_LOG_LEVEL", "ERROR")]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[1].contains(r#""level":"error""#), "{out}");
}

#[test]
fn logs_as_text() {
    let (out, _) = run_logs("text", LOGS, &[], &[("AYU_LOG_FORMAT", "text")]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "{out}");
    let (time, rest) = lines[1].split_once(' ').unwrap();
    assert!(time.len() == 24 && time.ends_with('Z'), "{time}");
    assert_eq!(
        rest,
        "INFO  user 42 <***> signed in from 10.0.0.1 {not a hole} 43 [1, 2]"
    );
    assert!(lines[3].contains(" ERROR failed for "), "{out}");
}

#[test]
fn logs_carry_the_ids_of_the_exported_spans() {
    // Under `--trace`, each line names the trace and the span of the
    // function that logged.
    let (out, _) = run_logs("trace", LOGS, &["--trace=t.json"], &[]);
    let line = out.lines().nth(1).unwrap();
    let field = |name: &str| -> String {
        let at = line.find(&format!("\"{name}\":\"")).unwrap() + name.len() + 4;
        line[at..at + line[at..].find('"').unwrap()].to_string()
    };
    assert_eq!(field("trace_id").len(), 32, "{line}");
    assert_eq!(field("span_id").len(), 16, "{line}");
    // Without tracing, no ids.
    let (out, _) = run_logs("untraced", LOGS, &[], &[]);
    assert!(!out.contains("trace_id"), "{out}");

    // They are the ids of the spans exported over OTLP.
    let src = LOGS.replace("pub fn main", "pub fn unused");
    let src = format!(
        "{src}\npub fn go() with Log {{ sign_in(User {{ id: 1, email: PII.new(\"a\") }}, \"ip\") }}"
    );
    let wasm = wasm(&src);
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (_, host) = run_with(&wasm, "go", &[], options).unwrap();
    let rec = host.trace.unwrap();
    let spans = ayu::trace::all_spans(&rec, &ayu::runtime::sites(&wasm), rec.now(), None);
    let otlp = ayu::trace::otlp_json(
        &spans,
        "svc",
        "main.ayu",
        rec.start_unix_nanos,
        rec.seed,
        Default::default(),
    );
    let line = host.output[0].to_string();
    let id = |name: &str| -> String {
        let at = line.find(&format!("\"{name}\":\"")).unwrap() + name.len() + 4;
        line[at..at + line[at..].find('"').unwrap()].to_string()
    };
    assert!(
        otlp.contains(&format!("\"traceId\":\"{}\"", id("trace_id"))),
        "{line}\n{otlp}"
    );
    let span = format!("\"spanId\":\"{}\",", id("span_id"));
    let at = otlp.find(&span).unwrap_or_else(|| panic!("{line}\n{otlp}"));
    assert!(
        otlp[at..].contains(r#""name":"sign_in""#)
            && !otlp[at..at + 200].contains(r#""name":"log_info""#),
        "{}",
        &otlp[at..]
    );
}

#[test]
fn logs_replay_and_count_as_output() {
    let dir = std::env::temp_dir().join(format!("ayu-logs-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("main.ayu");
    std::fs::write(&program, LOGS).unwrap();
    let (program, rec) = (program.to_str().unwrap(), dir.join("run.ayurec"));
    let rec = rec.to_str().unwrap();
    let (ok, recorded, err) = ayu_cli(&["run", program, &format!("--record={rec}")]);
    assert!(ok && err.contains("events written"), "{err}");
    // The same lines, times included, at any level.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["replay", rec])
        .env("AYU_LOG_LEVEL", "debug")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), recorded);
    // `ayu why --output` counts what `print` printed, not log lines.
    let (ok, why, err) = ayu_cli(&["why", rec, program, "--output", "2"]);
    assert!(ok, "{err}");
    assert!(why.contains("output #2: \"after\""), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logs_in_tests_are_captured_like_prints() {
    let dir = std::env::temp_dir().join(format!("ayu-logs-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.ayu");
    std::fs::write(
        &file,
        r#"
fn work(n: Int) -> Int with Log, Stdio {
  log_info(t"working on ${n}")
  print("p ${n}")
  n * 2
}
test "passes" with Log, Stdio { assert_eq(work(2), 4) }
test "fails" with Log, Stdio { assert_eq(work(3), 5) }
"#,
    )
    .unwrap();
    let (ok, out, _) = ayu_cli(&["test", file.to_str().unwrap()]);
    assert!(!ok);
    assert!(out.contains("ok    passes"), "{out}");
    assert!(
        out.contains(r#""msg":"working on 3","template":"working on {n}","n":3} p 3"#),
        "{out}"
    );
    assert!(!out.contains("working on 2"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn logs_are_checked() {
    let err = |body: &str| compile_err(&format!("pub fn main() with Log {{\n{body}\n}}"));
    // A secret is never logged.
    assert!(
        err("let password = Secret.new(\"hunter2\")\nlog_info(t\"signing in with ${password}\")").contains(
            "type Secret[String] does not implement trait 'Hole[LogValue]', which a hole of a t\"...\" literal of type LogMessage needs: a Secret is never shown, printed or written as JSON; take the value out with `.expose()` where it is needed"
        )
    );
    // Nor is a String: the message is a template.
    assert!(err("log_info(\"plain\")").contains("expected LogMessage, found String"));
    assert!(err("let s = \"x\"\nlog_info(s)").contains("expected LogMessage, found String"));
    // Any function may log; `Log` is where the line is written (§6.1).
    assert!(ayu::compile("fn f() { log_warn(t\"x\") }\npub fn main() with Log { f() }").is_ok());
    assert!(err("log_level()").contains("'log_level' is the prelude's"));
    // The builtin beneath is the prelude's.
    assert!(err("log_write(1, \"a\", \"b\", \"}\")").contains("'log_write' is the prelude's"));
    // A type of the program's own is logged through one that can be.
    assert!(
        err("let x = Some(Secret.new(1))\nlog_info(t\"${x}\")")
            .contains("type Secret[Int] does not implement trait 'Hole[LogValue]', which a hole of a t\"...\" literal of type LogMessage needs: a Secret is never shown")
    );
    let src = r#"
struct UserId { id: Int }
impl Hole[LogValue] for UserId { fn hole(self) -> LogValue = self.id.hole() }
pub fn main() with Log { log_info(t"${UserId { id: 7 }}") }
"#;
    let line = printed(src)[0].to_string();
    assert!(line.ends_with(r#""template":"{arg0}","arg0":7}"#), "{line}");
}

#[test]
fn profile_reports_what_lint_findings_cost() {
    let dir = std::env::temp_dir().join(format!("ayu-perf-hints-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.ayu");
    std::fs::write(
        &main,
        "\
fn sum(xs: List[Int]) -> Int {
  var total = 0
  var i = 0
  while i < xs.len() {
    total = total + i
    i = i + 1
  }
  total
}

pub fn main() with Stdio { print(sum((0..2000).to_list())) }
",
    )
    .unwrap();
    let folded = dir.join("profile.folded");
    let (ok, _, err) = ayu_cli(&[
        "run",
        main.to_str().unwrap(),
        &format!("--profile={}", folded.display()),
    ]);
    assert!(ok, "{err}");
    assert!(err.contains("performance hints"), "{err}");
    assert!(
        err.contains("main.ayu:4:15: [L0007 quadratic_loop] 'list_len' ran 2001 times inside 1 call of 'sum' (at most 2001 in one)"),
        "{err}"
    );
    assert!(err.contains("compute it once before the loop"), "{err}");
}

#[test]
fn tracing_turned_off_keeps_no_spans_and_on_starts_a_new_trace() {
    let src = "
fn leaf(n: Int) -> Int = n + 1
fn before() -> Int = leaf(1)
fn during() -> Int = leaf(2)
fn after() -> Int = leaf(3)
pub fn main() -> Int with Log {
  let a = before()
  set_tracing(false)
  let b = during()
  set_tracing(true)
  a + b + after()
}";
    let spans = traced(src, "main", &[]);
    let names: Vec<&str> = spans.iter().map(|s| s.name.as_str()).collect();
    // Nothing of `during`; `main` and the call that turned tracing off end
    // when it is turned off, and `after` starts a trace of its own.
    assert_eq!(
        names,
        ["main", "before", "leaf", "set_tracing", "after", "leaf"],
        "{spans:#?}"
    );
    let off = spans[3].end;
    assert_eq!(spans[0].end, off, "{spans:#?}");
    assert!(spans.iter().all(|s| s.error.is_none()), "{spans:#?}");
    assert_eq!(spans[4].parent, None);
    assert!(spans[4].start >= off);
    // Its own trace id, and the one before keeps the run's.
    let otlp = ayu::trace::otlp_json(&spans, "svc", "main.ayu", 0, 7, Default::default());
    let ids: Vec<&str> = otlp
        .split("\"traceId\":\"")
        .skip(1)
        .map(|s| &s[..32])
        .collect();
    assert_eq!(ids.len(), 6);
    assert!(ids[..4].iter().all(|i| *i == ids[0]), "{ids:?}");
    assert!(ids[4] == ids[5] && ids[4] != ids[0], "{ids:?}");
    assert_eq!(ids[0], ayu::trace::trace_id(7));
    // The program computes the same either way.
    assert_eq!(call(src, "main", &[]), Some(9));
}

#[test]
fn tracing_reports_what_the_program_set() {
    let src = r#"
pub fn main() with Log, Stdio {
  let t = tracing()
  print("${t.on} ${t.ratio} ${t.exporting}")
  set_tracing(false)
  print("${tracing().on}")
  set_tracing(true)
  print("${set_trace_sampling(ratio: 0.25).is_ok()} ${tracing().ratio}")
  match set_trace_sampling(ratio: 1.5) {
    Ok(_) => print("ok")
    Err(e) => print(e)
  }
}"#;
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (_, host) = run_with(&wasm(src), "main", &[], options).unwrap();
    let out: Vec<String> = host.output.iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "true 1.0 true",
            "false",
            "true 0.25",
            "a sampling ratio is from 0 to 1, not 1.5"
        ]
    );
    // A run that exports nothing says so, and setting changes nothing.
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out[0], "false 1.0 false");
    assert_eq!(out[1], "false");
}

#[test]
fn turning_tracing_off_in_a_task_turns_it_off_in_every_thread() {
    let src = "
fn leaf(n: Int) -> Int = n + 1
fn off() with Log = set_tracing(false)
fn on() with Log = set_tracing(true)
pub fn main() -> Int with Log, Spawn {
  let a = leaf(1)
  let _ = (spawn off()).join()
  let b = leaf(2)
  let c = (spawn leaf(3)).join().unwrap_or(0)
  let _ = (spawn on()).join()
  a + b + c + leaf(4)
}";
    let spans = traced(src, "main", &[]);
    let main: Vec<&str> = spans
        .iter()
        .filter(|s| s.tid == 0)
        .map(|s| s.name.as_str())
        .collect();
    // `leaf(2)` and the task of `leaf(3)` ran while it was off; `leaf(4)`
    // after a task turned it on again, as a trace of its own.
    assert_eq!(main, ["main", "leaf", "leaf"], "{spans:#?}");
    let tasks: Vec<&str> = spans
        .iter()
        .filter(|s| s.tid != 0)
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(tasks, ["off", "set_tracing"], "{spans:#?}");
    let last = spans.iter().rposition(|s| s.tid == 0).unwrap();
    assert_eq!(spans[last].parent, None);
    // `main` ended when the task turned tracing off.
    let set = spans.iter().find(|s| s.name == "set_tracing").unwrap();
    assert_eq!(spans[0].end, set.end);
    assert!(spans.iter().all(|s| s.error.is_none()), "{spans:#?}");
}

#[test]
fn a_replay_turns_tracing_off_where_the_recorded_run_did() {
    let dir = std::env::temp_dir().join(format!("ayu-trace-toggle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("main.ayu");
    std::fs::write(
        &program,
        r#"
fn before() -> Int = 1
fn during() -> Int = 2
pub fn main() with Log, Stdio {
  print("${before()}")
  set_tracing(false)
  print("${during()} ${tracing().exporting}")
}
"#,
    )
    .unwrap();
    let (program, rec) = (program.to_str().unwrap(), dir.join("run.ayurec"));
    let rec = rec.to_str().unwrap();
    let (ok, recorded, err) = ayu_cli(&["run", program, &format!("--record={rec}")]);
    assert!(ok, "{err}");
    // Recorded without exporting: `tracing()` answers what it answered then.
    assert_eq!(recorded, "1\n2 false\n");
    let trace = dir.join("t.json");
    let (ok, replayed, err) = ayu_cli(&["replay", rec, &format!("--trace={}", trace.display())]);
    assert!(ok, "{err}");
    assert_eq!(replayed, recorded);
    let json = std::fs::read_to_string(&trace).unwrap();
    assert!(
        json.contains("\"name\":\"before\"") && json.contains("\"name\":\"set_tracing\""),
        "{json}"
    );
    assert!(!json.contains("\"name\":\"during\""), "{json}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_a_function_with_log_can_turn_tracing_off() {
    let err = compile_err("pub fn main() { set_tracing(false) }");
    assert!(err.contains("needs the capability Log"), "{err}");
    let err = compile_err("pub fn main() -> Bool = tracing().on");
    assert!(err.contains("needs the capability Log"), "{err}");
    let err = compile_err("pub fn main() with Log { trace_enable(false) }");
    assert!(
        err.contains("'trace_enable' is the prelude's; call set_tracing"),
        "{err}"
    );
}
