//! `std/http`'s client (SPEC §13.6, "The client"), against servers the
//! tests start on port 0 of this machine: a small one in Rust, which answers
//! what each test says and keeps what it was sent. Nothing here reaches
//! another machine.

use ayu::runtime::{RunOptions, Value, run_with};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What a test server answers a request with: bytes to send before closing,
/// or nothing, to keep the connection open and silent until the server
/// stops.
type Answer = Option<Vec<u8>>;

/// A server on port 0 of 127.0.0.1, on threads of its own, which stops
/// when dropped.
struct Server {
    port: u16,
    /// Each request as it came: its head and body.
    got: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    accepting: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn new(answer: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let answer = Arc::new(answer);
        let accepting = {
            let (got, stop) = (got.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut conns = Vec::new();
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((conn, _)) => {
                            let (got, stop, answer) = (got.clone(), stop.clone(), answer.clone());
                            conns.push(std::thread::spawn(move || {
                                serve(conn, &got, &stop, &*answer)
                            }));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
                for c in conns {
                    let _ = c.join();
                }
            })
        };
        Server {
            port,
            got,
            stop,
            accepting: Some(accepting),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn requests(&self) -> Vec<String> {
        self.got.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(a) = self.accepting.take() {
            let _ = a.join();
        }
    }
}

fn serve(
    mut conn: TcpStream,
    got: &Mutex<Vec<String>>,
    stop: &AtomicBool,
    answer: &(dyn Fn(&str) -> Answer + Send + Sync),
) {
    conn.set_nonblocking(false).unwrap();
    conn.set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    // The head, then as much body as it says.
    let request = loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match conn.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => {}
        }
        let text = String::from_utf8_lossy(&buf).into_owned();
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text[..end]
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .map_or(0, |n| n.trim().parse::<usize>().unwrap());
            if buf.len() >= end + 4 + length {
                break text;
            }
        }
    };
    got.lock().unwrap().push(request.clone());
    match answer(&request) {
        Some(bytes) => {
            let _ = conn.write_all(&bytes);
        }
        None => {
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// The path a request asked for.
fn path_of(request: &str) -> &str {
    request.split(' ').nth(1).unwrap_or("")
}

/// A response with `Content-Length`. It says that the connection closes, as
/// this server's does after one response: a client that kept it would send
/// its next request into the close.
fn reply(status: &str, headers: &[&str], body: &str) -> Answer {
    let mut head = format!("HTTP/1.1 {status}\r\n");
    for h in headers {
        head.push_str(h);
        head.push_str("\r\n");
    }
    Some(
        format!(
            "{head}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

/// Runs `main` of `src`, on greent if `greent` and its module has threads:
/// what it printed, one line each.
fn run_on(src: &str, greent: bool) -> Vec<String> {
    let wasm = ayu::compile(src).unwrap_or_else(|e| panic!("compile error: {e}\n{src}"));
    let options = RunOptions {
        greent,
        ..RunOptions::default()
    };
    let (_, host) = run_with(&wasm, "main", &[], options).unwrap();
    host.output
        .iter()
        .map(|v| match v {
            Value::Str(s) | Value::Stderr(s) => s.clone(),
            Value::Int(n) => n.to_string(),
        })
        .collect()
}

fn run(src: &str) -> Vec<String> {
    run_on(src, false)
}

/// A program that prints what each of `calls` (expressions giving a
/// `Result[http.Response, http.ClientError]`) gave.
fn program(calls: &[String]) -> String {
    let mut main = String::new();
    for c in calls {
        main.push_str(&format!("  print(shown({c}))\n"));
    }
    format!(
        "import \"std/http\"\n\
         fn shown(r: Result[http.Response, http.ClientError]) -> String = match r {{\n  \
           Ok(res) => \"${{res.status}} ${{res.text().unwrap_or(\"<bytes>\")}}\"\n  \
           Err(e) => \"error: ${{e}}\"\n}}\n\
         fn kind(r: Result[http.Response, http.ClientError]) -> String = match r {{\n  \
           Ok(res) => \"ok ${{res.status}}\"\n  Err(http.Timeout) => \"timeout\"\n  Err(http.Cancelled) => \"cancelled\"\n  \
           Err(http.Connect(_)) => \"connect\"\n  Err(http.TooLarge(_)) => \"too large\"\n  Err(http.Protocol(_)) => \"protocol\"\n  \
           Err(http.Redirect(_)) => \"redirect\"\n  Err(http.Invalid(_)) => \"invalid\"\n  Err(http.Unsupported(_)) => \"unsupported\"\n  Err(http.Tls(_)) => \"tls\"\n  \
           Err(http.Dns(_)) => \"dns\"\n  Err(http.Io(_)) => \"io\"\n}}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {{\n{main}}}\n"
    )
}

#[test]
fn get_and_post_send_the_request_and_read_the_response() {
    let server = Server::new(|req| {
        match path_of(req) {
        "/hello" => reply("200 OK", &["X-Reply: yes", "content-type: text/plain"], "hi\n"),
        "/echo?x=1" => {
            let body = req.split_once("\r\n\r\n").unwrap().1;
            reply("201 Created", &[], &format!("got {body}"))
        }
        "/chunks" => Some(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4;x=y\r\nfish\r\n6\r\n in a \r\n5\r\nriver\r\n0\r\nT: t\r\n\r\n"
                .to_vec(),
        ),
        "/to-close" => Some(b"HTTP/1.1 200 OK\r\n\r\nall of it".to_vec()),
        "/interim" => Some(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()),
        "/json" => reply("200 OK", &["Content-Type: application/json"], "{\"id\":7,\"text\":\"ayu\"}"),
        _ => reply("404 Not Found", &[], "none here\n"),
    }
    });
    let src = format!(
        "import \"std/http\"\nimport \"std/json\"\n\
         struct Todo derives Json {{ id: Int, text: String }}\n\
         fn shown(r: Result[http.Response, http.ClientError]) -> String = match r {{\n  \
           Ok(res) => \"${{res.status}} ${{res.text().unwrap_or(\"<bytes>\")}}\"\n  Err(e) => \"error: ${{e}}\"\n}}\n\
         pub fn main() with Net, Stdio {{\n  \
           let c = http.client()\n  \
           match c.send(http.request(\"GET\", \"{hello}\").with_header(\"X-Name\", \"ayu\")) {{\n    \
             Ok(res) => print(\"${{res.status}} ${{res.header(\"x-reply\").unwrap_or(\"-\")}} ${{res.header(\"Content-Type\").unwrap_or(\"-\")}} ${{res.text().unwrap_or(\"\")}}\")\n    \
             Err(e) => print(\"error: ${{e}}\")\n  }}\n  \
           print(shown(c.send(http.request(\"POST\", \"{echo}\").with_body(\"a body\"))))\n  \
           print(shown(http.fetch(\"{missing}\")))\n  \
           print(shown(c.get(\"{chunks}\")))\n  \
           print(shown(c.get(\"{to_close}\")))\n  \
           print(shown(c.get(\"{interim}\")))\n  \
           match c.get(\"{json}\") {{\n    \
             Ok(res) => {{\n      \
               let t: Result[Todo, json.Error] = res.json()\n      \
               match t {{\n        Ok(todo) => print(\"todo ${{todo.id}} ${{todo.text}}\")\n        Err(e) => print(\"json: ${{e}}\")\n      }}\n    }}\n    \
             Err(e) => print(\"error: ${{e}}\")\n  }}\n}}\n",
        hello = server.url("/hello"),
        echo = server.url("/echo?x=1"),
        missing = server.url("/missing"),
        chunks = server.url("/chunks"),
        to_close = server.url("/to-close"),
        interim = server.url("/interim"),
        json = server.url("/json"),
    );
    assert_eq!(
        run(&src),
        [
            "200 yes text/plain hi\n",
            "201 got a body",
            // A status is not an error.
            "404 none here\n",
            "200 fish in a river",
            "200 all of it",
            "200 ok",
            "todo 7 ayu",
        ]
    );
    let got = server.requests();
    let port = server.port;
    assert_eq!(
        got[0],
        format!(
            "GET /hello HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: ayu\r\nX-Name: ayu\r\nAccept-Encoding: gzip\r\n\r\n"
        )
    );
    assert_eq!(
        got[1],
        format!(
            "POST /echo?x=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: ayu\r\nAccept-Encoding: gzip\r\nContent-Length: 6\r\n\r\na body"
        )
    );
}

/// Bytes written in hex.
fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// A response whose body is `body` in gzip, as it says.
fn gzipped(body: &[u8]) -> Answer {
    let mut out = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    Some(out)
}

/// A body in gzip is asked for and read for the program, within `max_body`
/// as it is read; one the program asked for itself comes as it is, and one
/// that is not the gzip it says is an error, never other bytes.
#[test]
fn a_body_in_gzip_is_read_for_the_program() {
    // "fish in a river\n", and 100000 zeros, in gzip.
    let fish = hex("1f8b08000000000002ff4bcb2cce50c8cc53485428ca2c4b2de202009c830ef210000000");
    let zeros = hex(&format!(
        "1f8b08000000000002ffedc13101000000c2a0f54f6d0d0fa0{}8057037d9511d4a0860100",
        "0".repeat(192)
    ));
    let mut changed = fish.clone();
    let at = changed.len() - 8;
    changed[at] ^= 1;
    let cut = fish[..fish.len() - 10].to_vec();
    let server = Server::new(move |req| match path_of(req) {
        "/fish" => gzipped(&fish),
        "/zeros" => gzipped(&zeros),
        "/changed" => gzipped(&changed),
        "/cut" => gzipped(&cut),
        _ => reply("200 OK", &[], "as it is"),
    });
    let src = format!(
        "import \"std/http\"\n\
         fn shown(r: Result[http.Response, http.ClientError]) -> String = match r {{\n  \
           Ok(res) => \"${{res.status}} ${{res.header(\"Content-Encoding\")}} ${{res.header(\"Content-Length\")}} ${{res.body.len()}} ${{res.text().unwrap_or(\"<bytes>\")}}\"\n  \
           Err(e) => \"error: ${{e}}\"\n}}\n\
         pub fn main() with Net, Stdio {{\n  \
           let c = http.client()\n  \
           print(shown(c.get(\"{fish}\")))\n  \
           print(shown(c.send(http.request(\"GET\", \"{fish}\").with_header(\"Accept-Encoding\", \"gzip\"))))\n  \
           print(shown(c.max_body(1000).get(\"{zeros}\")))\n  \
           print(shown(c.get(\"{zeros}\")))\n  \
           print(shown(c.get(\"{changed}\")))\n  \
           print(shown(c.get(\"{cut}\")))\n  \
           print(shown(c.get(\"{plain}\")))\n  \
           print(shown(c.send(http.request(\"HEAD\", \"{fish}\"))))\n  \
           print(shown(c.get_range(\"{plain}\", from: 0, len: 2)))\n}}\n",
        fish = server.url("/fish"),
        zeros = server.url("/zeros"),
        changed = server.url("/changed"),
        cut = server.url("/cut"),
        plain = server.url("/plain"),
    );
    let out = run(&src);
    assert_eq!(out[0], "200 None None 16 fish in a river\n");
    // Asked for by the program: as it came.
    assert_eq!(out[1], r#"200 Some("gzip") Some("36") 36 <bytes>"#);
    // 132 bytes that stand for 100000: `max_body` is of the body as read.
    assert_eq!(
        out[2],
        "error: the response's body, in gzip, stands for more than 1000 bytes"
    );
    assert!(out[3].starts_with("200 None None 100000 "), "{out:?}");
    for line in &out[4..6] {
        assert!(
            line.starts_with(
                "error: the response is not HTTP/1.1: the body is not the gzip its Content-Encoding says: "
            ),
            "{out:?}"
        );
    }
    assert_eq!(out[6], r#"200 None Some("8") 8 as it is"#);
    assert_eq!(out[7], r#"200 Some("gzip") Some("36") 0 "#);
    assert_eq!(out[8], r#"200 None Some("8") 2 as"#);
    let got = server.requests();
    let asks = |r: &String| r.matches("Accept-Encoding").count();
    assert_eq!(
        got.iter().map(asks).collect::<Vec<_>>(),
        [1, 1, 1, 1, 1, 1, 1, 0, 0],
        "{got:?}"
    );
    assert!(got[0].contains("\r\nAccept-Encoding: gzip\r\n"));
}

#[test]
fn responses_are_bounded() {
    let big = "x".repeat(2000);
    let server = Server::new(move |req| match path_of(req) {
        "/said" => reply("200 OK", &[], &big),
        "/chunked" => {
            let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
            for _ in 0..10 {
                out.extend_from_slice(b"100\r\n");
                out.extend_from_slice(&[b'y'; 256]);
                out.extend_from_slice(b"\r\n");
            }
            out.extend_from_slice(b"0\r\n\r\n");
            Some(out)
        }
        "/to-close" => Some(format!("HTTP/1.1 200 OK\r\n\r\n{}", "z".repeat(5000)).into_bytes()),
        "/head" => Some(
            format!(
                "HTTP/1.1 200 OK\r\nX-Big: {}\r\nContent-Length: 0\r\n\r\n",
                "h".repeat(70 * 1024)
            )
            .into_bytes(),
        ),
        _ => reply("200 OK", &[], "small"),
    });
    let c = "http.client().max_body(1000)";
    let src = program(&[
        format!("{c}.get(\"{}\")", server.url("/said")),
        format!("{c}.get(\"{}\")", server.url("/chunked")),
        format!("{c}.get(\"{}\")", server.url("/to-close")),
        format!("{c}.get(\"{}\")", server.url("/head")),
        format!("{c}.get(\"{}\")", server.url("/small")),
    ]);
    let out = run(&src);
    for line in &out[..3] {
        assert!(
            line.starts_with("error: the body of the response from 127.0.0.1 is larger than 1000 bytes (max_body)"),
            "{out:?}"
        );
    }
    assert!(
        out[3].contains("head of the response from 127.0.0.1 is larger than 65536 bytes"),
        "{out:?}"
    );
    assert_eq!(out[4], "200 small");
}

#[test]
fn a_call_ends_at_its_timeout() {
    let server = Server::new(|_| None);
    let src = program(&[format!(
        "http.client().timeout(Duration.ms(300)).get(\"{}\")",
        server.url("/silent")
    )]);
    let started = Instant::now();
    assert_eq!(
        run(&src),
        ["error: the call took longer than the client's timeout"]
    );
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(300), "{took:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
    // No call without a limit: the contract says so.
    let wasm = ayu::compile(&program(&[
        "http.client().timeout(Duration.ms(0)).get(\"http://127.0.0.1:1/\")".to_string(),
    ]))
    .unwrap();
    let failed = run_with(&wasm, "main", &[], RunOptions::default())
        .err()
        .map(|e| format!("{e:#}"))
        .unwrap_or_default();
    assert!(failed.contains("requires d.as_ms() > 0"), "{failed}");
}

/// A call in a task ends when the task is cancelled or its school's
/// deadline passes, on greent and on threads of the system alike.
#[test]
fn a_call_stops_when_its_task_is_cancelled() {
    let server = Server::new(|_| None);
    let url = server.url("/silent");
    let src = format!(
        "import \"std/http\"\n\
         fn call(url: String) -> String with Net = match http.fetch(url) {{\n  \
           Ok(res) => \"status ${{res.status}}\"\n  Err(e) => \"${{e}}\"\n}}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {{\n  \
           let started = Instant.now()\n  \
           let by_deadline = school(deadline: Duration.ms(200)) {{\n    \
             let t = spawn call(\"{url}\")\n    \
             t.join().unwrap_or(\"failed\")\n  }}\n  \
           print(by_deadline)\n  \
           let t = spawn call(\"{url}\")\n  \
           let _ = sleep(Duration.ms(100))\n  \
           t.cancel()\n  \
           print(t.join().unwrap_or(\"failed\"))\n  \
           print(if started.elapsed() < Duration.s(5) {{ \"soon\" }} else {{ \"late\" }})\n}}\n"
    );
    for greent in [true, false] {
        assert_eq!(
            run_on(&src, greent),
            ["cancelled", "cancelled", "soon"],
            "greent: {greent}"
        );
    }
}

/// Tasks call at once, on both runtimes.
#[test]
fn tasks_call_at_the_same_time_on_both_runtimes() {
    let server = Server::new(|req| {
        std::thread::sleep(Duration::from_millis(300));
        reply("200 OK", &[], path_of(req))
    });
    let src = format!(
        "import \"std/http\"\n\
         fn call(n: Int) -> String with Net = match http.fetch(\"{base}/${{n}}\") {{\n  \
           Ok(res) => res.text().unwrap_or(\"\")\n  Err(e) => \"${{e}}\"\n}}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {{\n  \
           let started = Instant.now()\n  \
           let tasks = [1, 2, 3, 4].map(fn(n: Int) -> Task[String] with Spawn, Net {{ spawn call(n) }})\n  \
           for t in tasks {{\n    print(t.join().unwrap_or(\"failed\"))\n  }}\n  \
           print(if started.elapsed() < Duration.ms(1100) {{ \"together\" }} else {{ \"one by one\" }})\n}}\n",
        base = server.url("")
    );
    for greent in [true, false] {
        assert_eq!(
            run_on(&src, greent),
            ["/1", "/2", "/3", "/4", "together"],
            "greent: {greent}"
        );
    }
}

#[test]
fn a_refused_connection_is_connect() {
    // Not a port that was bound and closed again: the system may give that one
    // to the server of a test that runs at the same time, which then answers.
    // It gives out none this low, and nothing listens on it.
    let port = 1;
    let src = program(&[
        format!("http.fetch(\"http://127.0.0.1:{port}/x?token=abc\")"),
        format!("http.client().public_only().get(\"http://127.0.0.1:{port}/\")"),
    ]);
    let out = run(&src);
    assert!(
        out[0].starts_with(&format!("error: cannot connect to 127.0.0.1:{port}: ")),
        "{out:?}"
    );
    // The error names the host, never the URL's path or query.
    assert!(
        !out[0].contains("token") && !out[0].contains("/x"),
        "{out:?}"
    );
    assert_eq!(
        out[1],
        "error: 127.0.0.1 is not a public address, and the client calls only those (public_only)"
    );
}

/// What is not HTTP/1.1 as RFC 9112 writes it is refused, not repaired.
#[test]
fn a_malformed_response_is_refused() {
    let cases: &[(&str, &[u8], &str)] = &[
        (
            "lf",
            b"HTTP/1.1 200 OK\nContent-Length: 0\n\n",
            "ends without CR LF",
        ),
        ("status", b"HTTP/2 200 OK\r\n\r\n", "status line"),
        ("code", b"HTTP/1.1 2000 OK\r\n\r\n", "status line"),
        ("colon", b"HTTP/1.1 200 OK\r\nX-A b\r\n\r\n", "no colon"),
        ("space", b"HTTP/1.1 200 OK\r\nX-A : b\r\n\r\n", "not a word"),
        (
            "fold",
            b"HTTP/1.1 200 OK\r\nX-A: b\r\n c\r\n\r\n",
            "obs-fold",
        ),
        (
            "nul",
            b"HTTP/1.1 200 OK\r\nX-A: b\0c\r\n\r\n",
            "control character",
        ),
        (
            "both",
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            "both a Content-Length and a Transfer-Encoding",
        ),
        (
            "two",
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\nok",
            "more than one Content-Length",
        ),
        (
            "length",
            b"HTTP/1.1 200 OK\r\nContent-Length: +2\r\n\r\nok",
            "not a number",
        ),
        (
            "gzip",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n",
            "other than chunked",
        ),
        (
            "chunk",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
            "hexadecimal",
        ),
        (
            "short",
            b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc",
            "before the response's body ended",
        ),
        (
            "cut",
            b"HTTP/1.1 200 OK\r\nX-A: b\r\n",
            "before the response's head ended",
        ),
        (
            "upgrade",
            b"HTTP/1.1 101 Switching Protocols\r\n\r\n",
            "101",
        ),
    ];
    let answers: std::collections::HashMap<String, Vec<u8>> = cases
        .iter()
        .map(|(name, bytes, _)| (format!("/{name}"), bytes.to_vec()))
        .collect();
    let server = Server::new(move |req| answers.get(path_of(req)).cloned());
    let calls: Vec<String> = cases
        .iter()
        .map(|(name, ..)| format!("http.fetch(\"{}\")", server.url(&format!("/{name}"))))
        .collect();
    let out = run(&program(&calls));
    for ((name, _, why), line) in cases.iter().zip(&out) {
        assert!(
            line.starts_with("error: the response is not HTTP/1.1: ") && line.contains(why),
            "{name}: {line}"
        );
    }
}

#[test]
fn redirects_are_followed_only_when_asked_and_keep_secrets_home() {
    let other = Server::new(|req| reply("200 OK", &[], &format!("other {}", path_of(req))));
    let elsewhere = other.url("/landed");
    let server = Server::new(move |req| match path_of(req) {
        "/a/start" => reply("302 Found", &["Location: next?x=1"], ""),
        "/a/next?x=1" => reply("200 OK", &[], "arrived"),
        "/away" => reply(
            "307 Temporary Redirect",
            &[&format!("Location: {elsewhere}")],
            "",
        ),
        "/form" => reply("303 See Other", &["Location: /seen"], ""),
        "/seen" => reply("200 OK", &[], req.split(' ').next().unwrap()),
        "/loop" => reply("302 Found", &["Location: /loop"], ""),
        "/nowhere" => reply("302 Found", &["Location: ftp://h/"], ""),
        // From http to https is followed (here, to nothing listening).
        "/tls" => reply("302 Found", &["Location: https://127.0.0.1:1/"], ""),
        _ => reply("404 Not Found", &[], ""),
    });
    let follows = "http.client().max_redirects(3).bearer(Secret.new(\"tok\")).secret_header(\"X-Key\", Secret.new(\"k\"))";
    let src = program(&[
        format!("http.fetch(\"{}\")", server.url("/a/start")),
        format!("{follows}.get(\"{}\")", server.url("/a/start")),
        format!(
            "{follows}.send(http.request(\"PUT\", \"{}\").with_header(\"X-Plain\", \"p\").with_body(\"b\"))",
            server.url("/away")
        ),
        format!(
            "{follows}.send(http.request(\"POST\", \"{}\").with_body(\"form\"))",
            server.url("/form")
        ),
        format!("{follows}.get(\"{}\")", server.url("/loop")),
        format!("{follows}.get(\"{}\")", server.url("/nowhere")),
        format!("{follows}.get(\"{}\")", server.url("/tls")),
    ]);
    let out = run(&src);
    assert_eq!(out[0], "302 ");
    assert_eq!(out[1], "200 arrived");
    assert_eq!(out[2], "200 other /landed");
    assert_eq!(out[3], "200 GET");
    assert_eq!(
        out[4],
        "error: more than 3 redirect(s), the last from 127.0.0.1"
    );
    assert_eq!(
        out[5],
        "error: a 302 from 127.0.0.1 has a Location that is not an http:// or https:// URL"
    );
    assert!(
        out[6].starts_with("error: cannot connect to 127.0.0.1:1"),
        "{out:?}"
    );
    // On the same host the secrets go along; to another port they do not,
    // and the rest of the request goes as it was (307).
    let here = server.requests();
    let next = here.iter().find(|r| r.starts_with("GET /a/next")).unwrap();
    assert!(
        next.contains("Authorization: Bearer tok\r\n") && next.contains("X-Key: k\r\n"),
        "{next}"
    );
    let landed = &other.requests()[0];
    assert!(landed.starts_with("PUT /landed HTTP/1.1\r\n"), "{landed}");
    assert!(
        landed.contains("X-Plain: p\r\n") && landed.ends_with("\r\n\r\nb"),
        "{landed}"
    );
    assert!(
        !landed.contains("Authorization") && !landed.contains("X-Key"),
        "{landed}"
    );
    // A 303 is fetched with GET, without the body.
    let seen = here.iter().find(|r| r.starts_with("GET /seen")).unwrap();
    assert!(!seen.contains("Content-Length"), "{seen}");
}

/// A request that could be read two ways is refused before anything is
/// sent; so is a URL of another scheme, without showing it.
#[test]
fn what_is_not_sent() {
    let server = Server::new(|_| reply("200 OK", &[], "sent"));
    let url = server.url("/");
    let src = program(&[
        format!(
            "http.client().send(http.request(\"GET\", \"{url}\").with_header(\"X-A\", \"a\\r\\nX-B: b\"))"
        ),
        format!("http.client().send(http.request(\"GET\", \"{url}\").with_header(\"X A\", \"a\"))"),
        format!(
            "http.client().send(http.request(\"GET\", \"{url}\").with_header(\"Content-Length\", \"9\"))"
        ),
        format!("http.client().send(http.request(\"GE T\", \"{url}\"))"),
        format!("http.fetch(\"{url}a b\")"),
        format!("http.fetch(\"{url}a\\r\\nb\")"),
        format!("http.fetch(\"http://user:pw@127.0.0.1:{}/\")", server.port),
        "http.fetch(\"ftp://example.com/?token=abc\")".to_string(),
        "http.fetch(\"/relative\")".to_string(),
    ]);
    let out = run(&src);
    let expect = [
        "the value of the header X-A has a line break or another control character",
        "a header's name is not a word",
        "the client writes the header Content-Length itself",
        "the method is not a word",
        "the URL has a space",
        "the URL has a control character",
        "the URL has credentials",
    ];
    for (line, why) in out.iter().zip(expect) {
        assert!(
            line.starts_with("error: the request is not one the client sends: ")
                && line.contains(why),
            "{line} / {why}"
        );
    }
    assert!(
        out[7].ends_with("the URL's scheme is not http or https"),
        "{}",
        out[7]
    );
    assert!(!out[7].contains("token"), "{}", out[7]);
    assert!(out[8].contains("not absolute"), "{}", out[8]);
    assert!(server.requests().is_empty(), "{:?}", server.requests());
}

/// The client needs `Net`, as any call to the network does.
#[test]
fn the_client_needs_net() {
    let err = ayu::compile(
        "import \"std/http\"\nfn status(url: String) -> Int = match http.fetch(url) {\n  Ok(res) => res.status\n  Err(_) => 0\n}\npub fn main() {}\n",
    )
    .err()
    .map(|e| e.to_string())
    .unwrap_or_default();
    assert!(err.contains("Net"), "{err}");
}

/// In a traced run the call is a CLIENT span, and its request names it in
/// `traceparent`.
#[test]
fn a_traced_call_sends_traceparent_and_makes_a_client_span() {
    let server = Server::new(|_| reply("503 Service Unavailable", &[], "later"));
    let src = program(&[format!("http.fetch(\"{}\")", server.url("/path?q=secret"))]);
    let wasm = ayu::compile(&src).unwrap();
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (_, host) = run_with(&wasm, "main", &[], options).unwrap();
    let got = &server.requests()[0];
    let tp = got
        .lines()
        .find_map(|l| l.strip_prefix("traceparent: "))
        .unwrap_or_else(|| panic!("no traceparent in {got}"));
    let parts: Vec<&str> = tp.split('-').collect();
    assert_eq!(parts.len(), 4, "{tp}");
    assert_eq!((parts[0], parts[3]), ("00", "01"), "{tp}");
    assert!(parts[1].len() == 32 && parts[2].len() == 16, "{tp}");
    let rec = host.trace.unwrap();
    let sites = ayu::runtime::sites(&wasm);
    let spans = ayu::trace::all_spans(&rec, &sites, rec.now(), None);
    let client: Vec<_> = spans.iter().filter(|s| s.client.is_some()).collect();
    assert_eq!(client.len(), 1, "{spans:?}");
    let note = client[0].client.as_ref().unwrap();
    assert_eq!(note.name, "GET");
    let attr = |k: &str| {
        note.attrs
            .iter()
            .find(|(n, _)| n.key(ayu::semconv::Version::newest()) == Some(k))
            .map(|(_, v)| v.clone())
    };
    use ayu::trace::Attr;
    assert_eq!(attr("server.address"), Some(Attr::Str("127.0.0.1".into())));
    assert_eq!(attr("server.port"), Some(Attr::Int(i64::from(server.port))));
    assert_eq!(attr("http.response.status_code"), Some(Attr::Int(503)));
    assert_eq!(attr("error.type"), Some(Attr::Str("503".into())));
    // The span's id is the one the request named.
    let otlp = ayu::trace::otlp_json(&spans, "svc", "main.ayu", 0, rec.seed, Default::default());
    assert!(
        otlp.contains(&format!("\"spanId\":\"{}\"", parts[2])),
        "{otlp}"
    );
    assert!(otlp.contains("\"name\":\"GET\",\"kind\":3"), "{otlp}");
    assert!(!otlp.contains("secret"), "{otlp}");
}

/// A directory of its own, removed after the test.
struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("ayu-http-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().to_string()
    }

    /// Runs `ayu` here: (success, stdout, stderr).
    fn ayu(&self, args: &[&str]) -> (bool, String, String) {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .current_dir(&self.0)
            .env("AYU_NO_CACHE", "1")
            .env_remove("AYU_ADMIN_PORT")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

/// A recorded run replays without the server, and its recording keeps
/// no secret header's value.
#[test]
fn a_recorded_call_replays_without_the_server_and_without_its_secrets() {
    let dir = Dir::new("record");
    let server =
        Server::new(|req| reply("200 OK", &["X-Seen: 1"], &format!("hello {}", path_of(req))));
    let src = format!(
        "import \"std/http\"\n\
         pub fn main() with Net, Stdio {{\n  \
           let api = http.client().bearer(Secret.new(\"tok-1234567\")).secret_header(\"X-Api-Key\", Secret.new(\"key-7654321\"))\n  \
           match api.send(http.request(\"POST\", \"{url}\").with_header(\"Cookie\", \"c-9999\").with_body(\"payload\")) {{\n    \
             Ok(res) => print(\"${{res.status}} ${{res.text().unwrap_or(\"\")}}\")\n    \
             Err(e) => print(\"error: ${{e}}\")\n  }}\n  \
           match http.fetch(\"{refused}\") {{\n    Ok(_) => print(\"no\")\n    Err(e) => print(\"refused\")\n  }}\n}}\n",
        url = server.url("/hi"),
        refused = "http://127.0.0.1:1/",
    );
    let file = dir.path("main.ayu");
    std::fs::write(&file, src).unwrap();
    let rec = dir.path("main.ayurec");
    let (ok, out, err) = dir.ayu(&["run", &format!("--record={rec}"), &file]);
    assert!(ok, "{out}\n{err}");
    assert_eq!(out, "200 hello /hi\nrefused\n");
    let sent = &server.requests()[0];
    assert!(
        sent.contains("Authorization: Bearer tok-1234567\r\n"),
        "{sent}"
    );
    drop(server);
    // The calls of the recording (the module, which is in it too, has the
    // literals of this program).
    let recording: String = std::fs::read_to_string(&rec)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("N "))
        .map(|l| format!("{l}\n"))
        .collect();
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    for secret in ["tok-1234567", "key-7654321", "c-9999"] {
        assert!(
            !recording.contains(&hex(secret)),
            "{secret} is in the recording"
        );
    }
    assert!(
        recording.contains(&hex("Authorization: ***")),
        "{recording}"
    );
    assert!(recording.contains(" http.send "), "{recording}");
    // The server is gone: the replay answers from the recording.
    let (ok, replayed, err) = dir.ayu(&["replay", &rec]);
    assert!(ok, "{replayed}\n{err}");
    assert_eq!(replayed, out);
}

/// `ayu test` makes no HTTP calls: they would make a test depend on what
/// answered (SPEC §8.5).
#[test]
fn ayu_test_makes_no_calls() {
    let dir = Dir::new("test");
    let server = Server::new(|_| reply("200 OK", &[], "answered"));
    let file = dir.path("main_test.ayu");
    std::fs::write(
        &file,
        format!(
            "import \"std/http\"\n\
             test \"calls out\" with Net {{\n  \
               match http.fetch(\"{}\") {{\n    \
                 Ok(_) => assert(false)\n    \
                 Err(e) => assert(\"${{e}}\".starts_with(\"ayu test makes no HTTP calls\"))\n  }}\n}}\n",
            server.url("/")
        ),
    )
    .unwrap();
    let (ok, out, err) = dir.ayu(&["test", &file]);
    assert!(ok, "{out}\n{err}");
    assert!(server.requests().is_empty());
}

/// A server that closes without answering may have acted on the request:
/// that is `Io`, not a malformed response. A timeout too large for the
/// clock is still a timeout the host can keep.
#[test]
fn a_close_without_a_response_is_io() {
    let server = Server::new(|_| Some(Vec::new()));
    let out = run(&program(&[
        format!("http.fetch(\"{}\")", server.url("/")),
        format!(
            "http.client().timeout(Duration.ns(9223372036854775807)).get(\"{}\")",
            server.url("/")
        ),
    ]));
    for line in &out {
        assert_eq!(
            line, "error: the connection to 127.0.0.1 closed before a response came",
            "{out:?}"
        );
    }
}

/// A header that HTTP gives one value is sent once: given twice, over the
/// client's secret headers and the request's own, the request is refused,
/// so no server or proxy can read the other one. A list header (`Accept`)
/// may be given twice.
#[test]
fn a_single_header_given_twice_is_not_sent() {
    let server = Server::new(|_| reply("200 OK", &[], "sent"));
    let url = server.url("/");
    let out = run(&program(&[
        // bearer, then basic_auth: two Authorization lines.
        format!(
            "http.client().bearer(Secret.new(\"t\")).basic_auth(\"u\", Secret.new(\"p\")).get(\"{url}\")"
        ),
        // The same secret header twice.
        format!(
            "http.client().secret_header(\"Authorization\", Secret.new(\"a\")).secret_header(\"Authorization\", Secret.new(\"b\")).get(\"{url}\")"
        ),
        // bearer, and a request with its own Authorization, in other letters.
        format!(
            "http.client().bearer(Secret.new(\"t\")).send(http.request(\"GET\", \"{url}\").with_header(\"authorization\", \"Basic x\"))"
        ),
        // Content-Type twice: with_json, then with_header.
        format!(
            "http.client().send(http.request(\"POST\", \"{url}\").with_json(1).with_header(\"Content-Type\", \"text/plain\"))"
        ),
        format!(
            "http.client().send(http.request(\"GET\", \"{url}\").with_header(\"traceparent\", \"00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01\").with_header(\"Traceparent\", \"00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203332-01\"))"
        ),
        format!(
            "http.client().send(http.request(\"GET\", \"{url}\").with_header(\"User-Agent\", \"a\").with_header(\"User-Agent\", \"b\"))"
        ),
        format!(
            "http.client().secret_header(\"Cookie\", Secret.new(\"a=1\")).send(http.request(\"GET\", \"{url}\").with_header(\"Cookie\", \"b=2\"))"
        ),
        format!(
            "http.client().secret_header(\"Proxy-Authorization\", Secret.new(\"a\")).secret_header(\"proxy-authorization\", Secret.new(\"b\")).get(\"{url}\")"
        ),
        // A list may be given twice.
        format!(
            "http.client().send(http.request(\"GET\", \"{url}\").with_header(\"Accept\", \"text/plain\").with_header(\"Accept\", \"text/html\"))"
        ),
    ]));
    let names = [
        "Authorization",
        "Authorization",
        "Authorization",
        "Content-Type",
        "Traceparent",
        "User-Agent",
        "Cookie",
        "proxy-authorization",
    ];
    for (line, name) in out.iter().zip(names) {
        assert!(
            line.starts_with("error: the request is not one the client sends: ")
                && line.ends_with(&format!(
                    "the header {name} is given twice, and HTTP gives it one value"
                )),
            "{line}"
        );
        // Neither value is in the error.
        for v in ["Bearer", "Basic", "b=2", "a=1", "text/plain"] {
            assert!(!line.contains(v), "{line}");
        }
    }
    assert_eq!(out[8], "200 sent", "{out:?}");
    let sent = server.requests();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("Accept: text/plain\r\nAccept: text/html\r\n"));
}

/// `bearer` with an empty token sends `Authorization: Bearer `, which ends
/// in a space: refused, not sent as a credential that is none.
#[test]
fn an_empty_bearer_token_is_not_sent() {
    let server = Server::new(|_| reply("200 OK", &[], "sent"));
    let out = run(&program(&[format!(
        "http.client().bearer(Secret.new(\"\")).get(\"{}\")",
        server.url("/")
    )]));
    assert_eq!(
        out,
        [
            "error: the request is not one the client sends: the value of the header \
             Authorization begins or ends with a space"
        ],
    );
    assert!(server.requests().is_empty());
}

// ------------------------------------------------- where the network goes

/// With `[net]` in `ayu.toml` (SPEC §16, "Where the network goes"), `ayu
/// run` sends a request only to a host and port `connect` lists, as the URL
/// writes it: `localhost` is not `127.0.0.1`. A refused call reaches
/// nothing, and is recorded as the error it gave: the replay gives it back
/// without the server, and without checking again.
#[test]
fn net_peers_allow_or_refuse_a_call_before_it_is_sent() {
    let dir = Dir::new("peers");
    let server = Server::new(|req| reply("200 OK", &[], &format!("fine {}", path_of(req))));
    let port = server.port;
    std::fs::write(
        dir.path("ayu.toml"),
        format!(
            "[package]\nname = \"peers\"\nayu = \"0.1\"\n\n[net]\nconnect = [\n  \"127.0.0.1:{port}\", # the server\n]\n"
        ),
    )
    .unwrap();
    let src = program(&[
        format!("http.fetch(\"{}\")", server.url("/ok")),
        format!("http.fetch(\"http://localhost:{port}/no?token=t\")"),
    ]);
    let file = dir.path("main.ayu");
    std::fs::write(&file, &src).unwrap();
    let rec = dir.path("main.ayurec");
    let (ok, out, err) = dir.ayu(&["run", &format!("--record={rec}"), &file]);
    assert!(ok, "{out}\n{err}");
    assert_eq!(
        out,
        format!(
            "200 fine /ok\n\
             error: [net] in ayu.toml does not list localhost:{port} to connect to: add \"localhost:{port}\" to its connect list to allow it\n"
        )
    );
    // Only the listed call reached the server.
    assert_eq!(server.requests().len(), 1);
    drop(server);
    let (ok, replayed, err) = dir.ayu(&["replay", &rec]);
    assert!(ok, "{replayed}\n{err}");
    assert_eq!(replayed, out);
    assert!(err.contains("the run matched the recording"), "{err}");
}

/// A redirect is held to `connect` too: one to a peer it does not list is
/// `Redirect`, and is not followed.
#[test]
fn net_peers_hold_redirects() {
    let dir = Dir::new("peers-redirect");
    let server = Server::new(move |req| match path_of(req) {
        "/here" => reply("302 Found", &["Location: /there"], ""),
        "/there" => reply("200 OK", &[], "arrived"),
        _ => reply("404 Not Found", &[], ""),
    });
    let port = server.port;
    let away = Server::new(move |_| {
        reply(
            "302 Found",
            &[&format!("Location: http://localhost:{port}/there")],
            "",
        )
    });
    std::fs::write(
        dir.path("ayu.toml"),
        format!(
            "[net]\nconnect = [\"127.0.0.1:{port}\", \"127.0.0.1:{}\"]\n",
            away.port
        ),
    )
    .unwrap();
    let src = program(&[
        format!(
            "http.client().max_redirects(3).get(\"{}\")",
            server.url("/here")
        ),
        format!(
            "http.client().max_redirects(3).get(\"{}\")",
            away.url("/away")
        ),
    ]);
    let file = dir.path("main.ayu");
    std::fs::write(&file, &src).unwrap();
    let (ok, out, err) = dir.ayu(&["run", &file]);
    assert!(ok, "{out}\n{err}");
    assert_eq!(
        out,
        format!(
            "200 arrived\n\
             error: a 302 from 127.0.0.1 is to localhost:{port}, which [net] in ayu.toml does not list: add \"localhost:{port}\" to its connect list to follow it\n"
        )
    );
    // The redirect that is not followed asks `server` nothing.
    assert_eq!(server.requests().len(), 2, "{:?}", server.requests());
}

/// The limits travel in the module, so a task on greent or on an OS thread
/// is held to them as `main` is.
#[test]
fn net_peers_hold_every_task_on_both_runtimes() {
    let server = Server::new(|_| reply("200 OK", &[], "fine"));
    let peers = ayu::peers::read(&format!(
        "[net]\nconnect = [\"127.0.0.1:{}\"]\n",
        server.port
    ))
    .unwrap()
    .unwrap();
    let src = format!(
        "import \"std/http\"\n\
         fn call(url: String) -> String with Net = match http.fetch(url) {{\n  \
           Ok(res) => \"${{res.status}}\"\n  Err(e) => \"error: ${{e}}\"\n}}\n\
         pub fn main() with Net, Spawn, Stdio {{\n  \
           let a = spawn call(\"{}\")\n  \
           let b = spawn call(\"http://127.0.0.1:1/\")\n  \
           print(a.join().unwrap_or(\"?\"))\n  print(b.join().unwrap_or(\"?\"))\n}}\n",
        server.url("/")
    );
    let wasm = ayu::peers::embed(ayu::compile(&src).unwrap(), &peers);
    for greent in [true, false] {
        let options = RunOptions {
            greent,
            ..RunOptions::default()
        };
        let (_, host) = run_with(&wasm, "main", &[], options).unwrap();
        let out: Vec<String> = host.output.iter().map(|v| v.to_string()).collect();
        assert_eq!(
            out,
            [
                "200",
                "error: [net] in ayu.toml does not list 127.0.0.1:1 to connect to: add \"127.0.0.1:1\" to its connect list to allow it"
            ],
            "greent: {greent}"
        );
    }
}
