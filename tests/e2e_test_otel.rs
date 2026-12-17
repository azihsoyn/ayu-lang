//! `ayu test` with an OTLP endpoint (SPEC §12.7): each package's tests are
//! sent as one trace, a failure by its status and place only.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-test-otel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// A collector on a free port: the bodies of the requests it is sent.
fn collector() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let got = bodies.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut data = Vec::new();
            let mut buf = [0; 65536];
            // Read the head, then as much body as it says.
            let body = loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break None;
                }
                data.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&data).into_owned();
                if let Some(end) = text.find("\r\n\r\n") {
                    let length: usize = text[..end]
                        .lines()
                        .find_map(|l| l.strip_prefix("Content-Length: "))
                        .and_then(|n| n.trim().parse().ok())
                        .unwrap_or(0);
                    if data.len() >= end + 4 + length {
                        break Some(
                            String::from_utf8_lossy(&data[end + 4..end + 4 + length]).into_owned(),
                        );
                    }
                }
            };
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            if let Some(body) = body {
                got.lock().unwrap().push(body);
            }
        }
    });
    (url, bodies)
}

fn ayu_test(dir: &Path, endpoint: &str) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(dir)
        .arg("test")
        .env("AYU_NO_CACHE", "1")
        .env("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint)
        .env_remove("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT")
        .env_remove("OTEL_SERVICE_NAME")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

const TESTS: &str = "\
fn double(x: Int) -> Int = x * 2

test \"doubles\" {
  assert_eq(double(2), 4)
}

test \"secret sum\" {
  assert_eq(double(21), 4242)
}

test \"any number doubles\" for n: Int {
  let m = n % 1000
  assert(double(m) == m + m)
}

test \"small numbers only\" for n: Int {
  assert(n < 10)
}
";

/// Every attribute's value and every span's name in an OTLP body.
fn values(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["\"stringValue\":\"", "\"intValue\":\"", "\"name\":\""] {
        for (i, m) in body.match_indices(key) {
            let rest = &body[i + m.len()..];
            out.push(rest[..rest.find('"').unwrap()].to_string());
        }
    }
    out
}

/// How many times `needle` is in `hay`.
fn count(hay: &str, needle: &str) -> usize {
    hay.matches(needle).count()
}

#[test]
fn the_tests_are_one_trace_and_a_failure_shows_no_values() {
    let dir = project(
        "trace",
        &[
            (
                "ayu.toml",
                "[package]\nname = \"shop\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
            ),
            ("main.ayu", TESTS),
        ],
    );
    let (url, bodies) = collector();
    let (ok, out) = ayu_test(&dir, &url);
    assert!(!ok, "{out}");
    assert!(!out.contains("OTLP"), "{out}");
    let bodies = bodies.lock().unwrap().clone();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    let body = &bodies[0];
    // One trace: every span has the same trace id.
    let traces: std::collections::BTreeSet<&str> = body
        .match_indices("\"traceId\":\"")
        .map(|(i, m)| &body[i + m.len()..i + m.len() + 32])
        .collect();
    assert_eq!(traces.len(), 1, "{body}");
    // The suite, then a span for each run: one for each test that passed,
    // and for a `for` test that failed, its first run and the smallest
    // failing one.
    let suite = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert!(body.contains(&format!("\"name\":\"{suite}\"")), "{body}");
    assert_eq!(count(body, "\"name\":\"doubles\""), 1);
    assert_eq!(count(body, "\"name\":\"secret sum\""), 1);
    assert_eq!(count(body, "\"name\":\"any number doubles\""), 1);
    assert_eq!(count(body, "\"name\":\"small numbers only\""), 2);
    assert!(body.contains("\"name\":\"double\""), "{body}");
    // A failure is a status, and the call it stopped in; not the values an
    // assertion compared, nor the inputs that made it fail.
    // (Ids and times are random digits, so the values are looked at, not
    // the whole body.)
    assert!(body.contains("\"status\":{\"code\":2}"), "{body}");
    assert!(!body.contains("\"message\""), "{body}");
    let values = values(body);
    // (The package's name is the directory's, which holds the process id.)
    for v in values.iter().filter(|v| **v != suite) {
        assert!(
            !v.contains("4242") && !v.contains("n = ") && !v.contains("assert"),
            "{v} in {body}"
        );
    }
    assert!(values.iter().any(|v| v == "double"), "{values:?}");
    // `test.*` is still in development in OpenTelemetry: written only
    // with `otel-development`.
    assert!(!body.contains("test.case.name"), "{body}");
    assert!(body.contains("code.function.name"), "{body}");
}

#[test]
fn otel_development_writes_the_test_attributes() {
    let dir = project(
        "development",
        &[
            (
                "ayu.toml",
                "[package]\nname = \"shop\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n\n[experimental]\nfeatures = [\"otel-development\"]\n",
            ),
            ("main.ayu", TESTS),
        ],
    );
    let (url, bodies) = collector();
    let (ok, out) = ayu_test(&dir, &url);
    assert!(!ok, "{out}");
    let bodies = bodies.lock().unwrap().clone();
    let body = &bodies[0];
    assert!(
        body.contains(
            "{\"key\":\"test.suite.name\",\"value\":{\"stringValue\":\"ayu-test-otel-development-"
        ),
        "{body}"
    );
    assert!(
        body.contains(
            "{\"key\":\"test.suite.run.status\",\"value\":{\"stringValue\":\"failure\"}}"
        ),
        "{body}"
    );
    assert!(
        body.contains("{\"key\":\"test.case.name\",\"value\":{\"stringValue\":\"doubles\"}}"),
        "{body}"
    );
    // Each run says how it went: the first run of a `for` test that
    // fails later passed.
    assert_eq!(
        count(
            body,
            "\"test.case.result.status\",\"value\":{\"stringValue\":\"pass\"}"
        ),
        3
    );
    assert_eq!(
        count(
            body,
            "\"test.case.result.status\",\"value\":{\"stringValue\":\"fail\"}"
        ),
        2
    );
}

/// Without an endpoint, nothing is recorded; one that cannot be reached is
/// said, without its address, and the tests' result stands.
#[test]
fn an_endpoint_that_does_not_answer_does_not_fail_the_tests() {
    let dir = project(
        "unreached",
        &[
            ("ayu.toml", "[package]\nname = \"shop\"\nayu = \"0.1\"\n"),
            ("main.ayu", "test \"one\" {\n  assert_eq(1, 1)\n}\n"),
        ],
    );
    // A port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (ok, out) = ayu_test(&dir, &format!("http://127.0.0.1:{port}"));
    assert!(ok, "{out}");
    assert!(
        out.contains("could not be sent to the OTLP endpoint"),
        "{out}"
    );
    assert!(!out.contains(&port.to_string()), "{out}");
}

/// What the tests' export sends (SPEC §12.7, "Exports are snapshots"): kept
/// in tests/data/otlp, so that a changed name or shape shows in a pull
/// request's diff. `AYU_UPDATE_SNAPSHOTS=1` writes them again.
#[test]
fn the_tests_export_is_a_snapshot() {
    use ayu::semconv::{Otel, Version};
    use ayu::trace::{Span, TEST_FAILED, TestRun};
    let span = |name: &str, start: u64, end: u64, parent: Option<usize>| Span {
        name: name.into(),
        line: 1,
        col: 1,
        start,
        end,
        parent,
        tid: 0,
        error: None,
        client: None,
    };
    let mut failing = vec![
        span("test:sums", 0, 900, None),
        span("sum", 100, 800, Some(0)),
    ];
    for s in &mut failing {
        s.error = Some(TEST_FAILED.into());
    }
    let runs = [
        TestRun {
            name: "doubles".into(),
            spans: vec![
                span("test:doubles", 0, 500, None),
                span("double", 100, 200, Some(0)),
            ],
            start_unix_nanos: 1_000_000_000,
            end_unix_nanos: 1_000_000_600,
            failed: false,
        },
        TestRun {
            name: "sums".into(),
            spans: failing,
            start_unix_nanos: 1_000_001_000,
            end_unix_nanos: 1_000_002_000,
            failed: true,
        },
    ];
    for (name, development) in [("test-1.45", false), ("test-1.45+development", true)] {
        let otel = Otel {
            version: Version::V1_45,
            also: None,
            development,
        };
        let got = ayu::trace::otlp_test_json("svc", "shop", &runs, 7, otel)
            .replace(env!("CARGO_PKG_VERSION"), "<ayu version>")
            + "\n";
        let path = format!("tests/data/otlp/{name}.json");
        if std::env::var_os("AYU_UPDATE_SNAPSHOTS").is_some() {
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

/// `ayu test --trace=<file>` writes the same runs for Perfetto: a process
/// for each, named by its test.
#[test]
fn trace_writes_each_run_as_a_process_for_perfetto() {
    let dir = project("file", &[("main.ayu", TESTS)]);
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(&dir)
        .args(["test", "--trace=runs.json"])
        .env("AYU_NO_CACHE", "1")
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("written to runs.json"), "{text}");
    let file = std::fs::read_to_string(dir.join("runs.json")).unwrap();
    let named = |name: &str| count(&file, &format!("\"args\":{{\"name\":\"{name}\"}}"));
    // Four tests, and the failing run of the `for` test that failed.
    assert_eq!(count(&file, "\"name\":\"process_name\""), 5, "{file}");
    assert_eq!(named("doubles"), 1, "{file}");
    assert_eq!(named("secret sum (failed)"), 1, "{file}");
    assert_eq!(named("any number doubles"), 1, "{file}");
    // A `for` test's first run, and its failing one.
    assert_eq!(named("small numbers only"), 1, "{file}");
    assert_eq!(named("small numbers only (failed)"), 1, "{file}");
    // What the code did: `double`, called by the tests.
    assert!(file.contains("\"name\":\"double\",\"ph\":\"X\""), "{file}");
    // A failure says where, never with what values.
    assert!(count(&file, "\"error\":") > 0, "{file}");
    assert_eq!(
        count(&file, "\"error\":"),
        count(&file, "\"error\":\"the test failed in this call\""),
        "{file}"
    );
}

/// A test kept as passed runs again when there is somewhere to send it, so a
/// viewer of the export sees every test, not only the ones that changed.
#[test]
fn tests_kept_as_passed_run_again_with_an_endpoint() {
    let dir = project(
        "kept",
        &[
            ("ayu.toml", "[package]\nname = \"kept\"\nayu = \"0.1\"\n"),
            ("main.ayu", "test \"adds\" {\n  assert_eq(1 + 1, 2)\n}\n"),
        ],
    );
    let home = dir.join("home");
    let run = |endpoint: Option<&str>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ayu"));
        cmd.current_dir(&dir)
            .args(["test", "main.ayu"])
            .env("AYU_HOME", &home)
            .env_remove("AYU_NO_CACHE")
            .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
            .env_remove("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT");
        if let Some(url) = endpoint {
            cmd.env("OTEL_EXPORTER_OTLP_ENDPOINT", url);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    run(None);
    // Without an endpoint, the second run keeps the pass.
    assert!(run(None).contains("passed before"));
    let (url, bodies) = collector();
    let out = run(Some(&url));
    assert!(!out.contains("passed before"), "{out}");
    let bodies = bodies.lock().unwrap().clone();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert_eq!(count(&bodies[0], "\"name\":\"adds\""), 1, "{}", bodies[0]);
}
