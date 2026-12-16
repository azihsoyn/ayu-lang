//! `ayu bench` with an OTLP endpoint (SPEC §12.11): what each bench measured
//! goes out as metrics.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-bench-otel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// The request line and the body of each request a collector was sent.
type Requests = Arc<Mutex<Vec<(String, String)>>>;

/// A collector on a free port, and what it is sent.
fn collector() -> (String, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let got = Arc::new(Mutex::new(Vec::new()));
    let seen = got.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut data = Vec::new();
            let mut buf = [0; 65536];
            let request = loop {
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
                        let line = text.lines().next().unwrap_or("").to_string();
                        let body =
                            String::from_utf8_lossy(&data[end + 4..end + 4 + length]).into_owned();
                        break Some((line, body));
                    }
                }
            };
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            if let Some(r) = request {
                seen.lock().unwrap().push(r);
            }
        }
    });
    (url, got)
}

const BENCHES: &str = "\
fn total(xs: List[Int]) -> Int {
  xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })
}

bench \"sum a list\" {
  let xs = (0..100).to_list()
  measure {
    total(xs)
  }
}

bench \"nothing\" {
  measure {
    ()
  }
}
";

#[test]
fn each_bench_is_a_point_of_each_metric() {
    let dir = project(
        "metrics",
        &[
            (
                "ayu.toml",
                "[package]\nname = \"shop\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
            ),
            ("sums.ayu", BENCHES),
        ],
    );
    let (url, got) = collector();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(&dir)
        .args(["bench", "sums.ayu", "--time", "1", "--samples", "1"])
        .env("OTEL_EXPORTER_OTLP_ENDPOINT", &url)
        .env_remove("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT")
        .env_remove("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT")
        .env_remove("OTEL_SERVICE_NAME")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("OTLP"), "{text}");
    let got = got.lock().unwrap().clone();
    // The metrics, and a trace of one more round of each bench.
    assert_eq!(got.len(), 2, "{got:?}");
    let sent = |path: &str| {
        got.iter()
            .find(|(line, _)| *line == format!("POST {path} HTTP/1.1"))
            .map(|(_, body)| body.clone())
            .unwrap_or_else(|| panic!("nothing sent to {path}: {got:?}"))
    };
    let spans = sent("/v1/traces");
    for bench in ["sum a list", "nothing"] {
        let named = format!("\"name\":\"{bench}\",\"kind\":1,");
        assert_eq!(spans.matches(&named).count(), 1, "{spans}");
    }
    assert!(spans.contains("\"name\":\"ayu bench sums.ayu\""), "{spans}");
    assert!(
        spans.contains("{\"key\":\"ayu.bench.name\",\"value\":{\"stringValue\":\"sum a list\"}}"),
        "{spans}"
    );
    // What the bench's code called, under its span.
    assert!(spans.contains("\"name\":\"total\""), "{spans}");
    let body = &sent("/v1/metrics");
    assert!(
        body.contains("{\"key\":\"service.name\",\"value\":{\"stringValue\":\"sums\"}}"),
        "{body}"
    );
    for metric in [
        "ayu.bench.duration",
        "ayu.bench.objects",
        "ayu.bench.bytes",
        "ayu.bench.spread",
        "ayu.bench.instructions",
    ] {
        assert_eq!(
            body.matches(&format!("\"name\":\"{metric}\"")).count(),
            1,
            "{body}"
        );
    }
    // Five metrics, a point for each bench in each.
    let point = |bench: &str| {
        format!(
            "{{\"attributes\":[{{\"key\":\"ayu.bench.name\",\"value\":{{\"stringValue\":\"{bench}\"}}}}]"
        )
    };
    assert_eq!(body.matches(&point("sum a list")).count(), 5, "{body}");
    assert_eq!(body.matches(&point("nothing")).count(), 5, "{body}");
}

/// What an export of benches sends (SPEC §12.7, "Exports are snapshots").
/// `AYU_UPDATE_SNAPSHOTS=1` writes it again.
#[test]
fn the_benches_export_is_a_snapshot() {
    use ayu::runtime::{BenchResult, Sample};
    use ayu::semconv::{Otel, Version};
    let results = [
        BenchResult {
            name: "sum a list".into(),
            now: Ok(Sample {
                rounds: 1000,
                ns: 153.5,
                objects: 1.0,
                bytes: 8.0,
                spread: 0.026,
                instructions: Some(1204.0),
            }),
            before: None,
        },
        BenchResult {
            name: "broken".into(),
            now: Err("assertion failed".into()),
            before: None,
        },
    ];
    let otel = Otel {
        version: Version::V1_45,
        also: None,
        development: false,
    };
    let got = ayu::runtime::bench_metrics_json(&results, "svc", 1_000_000_000, otel)
        .replace(env!("CARGO_PKG_VERSION"), "<ayu version>")
        + "\n";
    let path = "tests/data/otlp/bench-1.45.json";
    if std::env::var_os("AYU_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(path, &got).unwrap();
    }
    let want = std::fs::read_to_string(path)
        .unwrap_or_else(|_| panic!("{path} is missing; run with AYU_UPDATE_SNAPSHOTS=1"));
    assert_eq!(
        got, want,
        "{path} differs; if the change is meant, run with AYU_UPDATE_SNAPSHOTS=1 and review it"
    );
    // A bench that failed sends nothing, not its failure either.
    assert!(!got.contains("broken") && !got.contains("assertion"));
}

/// What the trace of the benches' traced round sends (SPEC §12.7,
/// "Exports are snapshots"). `AYU_UPDATE_SNAPSHOTS=1` writes it again.
#[test]
fn the_benches_trace_is_a_snapshot() {
    use ayu::semconv::{Otel, Version};
    use ayu::trace::TestRun;
    let runs = [TestRun {
        name: "sum a list".into(),
        spans: Vec::new(),
        start_unix_nanos: 1_000_000_000,
        end_unix_nanos: 1_000_002_000,
        failed: false,
    }];
    let otel = Otel {
        version: Version::V1_45,
        also: None,
        development: false,
    };
    let got = ayu::trace::otlp_bench_json("svc", "sums.ayu", &runs, 7, otel)
        .replace(env!("CARGO_PKG_VERSION"), "<ayu version>")
        + "\n";
    let path = "tests/data/otlp/bench-trace-1.45.json";
    if std::env::var_os("AYU_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(path, &got).unwrap();
    }
    let want = std::fs::read_to_string(path)
        .unwrap_or_else(|_| panic!("{path} is missing; run with AYU_UPDATE_SNAPSHOTS=1"));
    assert_eq!(
        got, want,
        "{path} differs; if the change is meant, run with AYU_UPDATE_SNAPSHOTS=1 and review it"
    );
}
