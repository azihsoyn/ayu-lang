//! `std/http`'s client keeps connections (SPEC §13.6, "The client"): what
//! is kept and what is not, against a server the tests start on port 0 of
//! this machine, which serves many requests on a connection and keeps what
//! came on each. Nothing here reaches another machine.

use ayu::runtime::{RunOptions, Value, run_with};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the server does with a request.
enum Act {
    /// Sends these bytes, and reads the next request on the connection.
    Reply(Vec<u8>),
    /// Sends these bytes and closes the connection.
    ReplyAndClose(Vec<u8>),
    /// Closes the connection without a word.
    Close,
}

/// A request's place: which connection it came on (from 0, in the order
/// they were accepted), and which request of that connection it is.
#[derive(Clone, Copy)]
struct At {
    conn: usize,
    nth: usize,
}

type Handler = dyn Fn(At, &str) -> Act + Send + Sync;

/// A server on port 0 of 127.0.0.1, which stops when dropped.
struct Server {
    port: u16,
    /// The requests that came on each connection.
    conns: Arc<Mutex<Vec<Vec<String>>>>,
    stop: Arc<AtomicBool>,
    accepting: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn new(handle: impl Fn(At, &str) -> Act + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let conns: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let handle: Arc<Handler> = Arc::new(handle);
        let accepting = {
            let (conns, stop) = (conns.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut threads = Vec::new();
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((conn, _)) => {
                            let index = {
                                let mut all = conns.lock().unwrap();
                                all.push(Vec::new());
                                all.len() - 1
                            };
                            let (conns, stop, handle) =
                                (conns.clone(), stop.clone(), handle.clone());
                            threads.push(std::thread::spawn(move || {
                                serve(conn, index, &conns, &stop, &*handle)
                            }));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
                for t in threads {
                    let _ = t.join();
                }
            })
        };
        Server {
            port,
            conns,
            stop,
            accepting: Some(accepting),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The first line of each request, by connection.
    fn lines(&self) -> Vec<Vec<String>> {
        self.conns
            .lock()
            .unwrap()
            .iter()
            .map(|c| {
                c.iter()
                    .map(|r| r.lines().next().unwrap_or("").to_string())
                    .collect()
            })
            .collect()
    }

    fn requests(&self) -> Vec<Vec<String>> {
        self.conns.lock().unwrap().clone()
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
    index: usize,
    conns: &Mutex<Vec<Vec<String>>>,
    stop: &AtomicBool,
    handle: &Handler,
) {
    conn.set_nonblocking(false).unwrap();
    conn.set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut nth = 0;
    loop {
        // A request: its head, then as much body as it says.
        let request = loop {
            let text = String::from_utf8_lossy(&buf).into_owned();
            if let Some(end) = text.find("\r\n\r\n") {
                let length = text[..end]
                    .lines()
                    .find_map(|l| l.strip_prefix("Content-Length: "))
                    .map_or(0, |n| n.trim().parse::<usize>().unwrap());
                if buf.len() >= end + 4 + length {
                    buf.drain(..end + 4 + length);
                    break text[..end + 4 + length].to_string();
                }
            }
            if stop.load(Ordering::SeqCst) {
                return;
            }
            match conn.read(&mut chunk) {
                Ok(0) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(_) => {}
            }
        };
        conns.lock().unwrap()[index].push(request.clone());
        match handle(At { conn: index, nth }, &request) {
            Act::Reply(bytes) => {
                if conn.write_all(&bytes).is_err() {
                    return;
                }
            }
            Act::ReplyAndClose(bytes) => {
                let _ = conn.write_all(&bytes);
                return;
            }
            Act::Close => return,
        }
        nth += 1;
    }
}

/// A 200 with `Content-Length`, and `headers` (each ending in CR LF).
fn ok(headers: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// The path a request asked for.
fn path_of(request: &str) -> &str {
    request.split(' ').nth(1).unwrap_or("")
}

/// Runs `main` of `src`, on greent if `greent`: what it printed, a line each.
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

/// A program whose `main` is `body`, with `shown` for a call's result: its
/// status and text, or the kind of its error.
fn program(body: &str) -> String {
    format!(
        "import \"std/http\"\n\
         fn shown(r: Result[http.Response, http.ClientError]) -> String = match r {{\n  \
           Ok(res) => \"${{res.status}} ${{res.text().unwrap_or(\"<bytes>\")}}\"\n  \
           Err(http.Io(_)) => \"io\"\n  Err(http.Protocol(_)) => \"protocol\"\n  \
           Err(e) => \"error: ${{e}}\"\n}}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {{\n{body}}}\n"
    )
}

/// `n` GETs of `url` with one client, each printed.
fn gets(client: &str, url: &str, n: usize) -> String {
    let mut body = format!("  let c = {client}\n");
    for _ in 0..n {
        body.push_str(&format!("  print(shown(c.get(\"{url}\")))\n"));
    }
    program(&body)
}

#[test]
fn calls_to_one_place_go_on_one_connection() {
    let server = Server::new(|at, _| Act::Reply(ok("", &format!("{}.{}", at.conn, at.nth))));
    let out = run_on(&gets("http.client()", &server.url("/a"), 3), false);
    // The connection each answer came on, and which request of it it was.
    assert_eq!(out, ["200 0.0", "200 0.1", "200 0.2"]);
    let got = server.requests();
    assert_eq!(got.len(), 1, "{got:?}");
    // HTTP/1.1 keeps a connection unless one side says `close`.
    assert!(!got[0][0].contains("Connection:"), "{}", got[0][0]);
}

#[test]
fn a_client_that_does_not_keep_connections_closes_each() {
    let server = Server::new(|at, _| Act::Reply(ok("", &format!("{}.{}", at.conn, at.nth))));
    let out = run_on(
        &gets("http.client().keep_alive(false)", &server.url("/a"), 3),
        false,
    );
    assert_eq!(out, ["200 0.0", "200 1.0", "200 2.0"]);
    let got = server.requests();
    assert!(got[0][0].contains("Connection: close\r\n"), "{}", got[0][0]);
}

/// Two clients with the same settings share connections, as two values of
/// one client do: a client is its settings. A client that trusts other
/// authorities, or shows a certificate, does not use theirs.
#[test]
fn connections_are_kept_by_place_and_settings() {
    let a = Server::new(|at, _| Act::Reply(ok("", &format!("a{}.{}", at.conn, at.nth))));
    let b = Server::new(|at, _| Act::Reply(ok("", &format!("b{}.{}", at.conn, at.nth))));
    let src = program(&format!(
        "  print(shown(http.client().get(\"{a}\")))\n  \
           print(shown(http.client().get(\"{b}\")))\n  \
           print(shown(http.client().timeout(Duration.s(5)).get(\"{a}\")))\n  \
           print(shown(http.client().max_redirects(3).get(\"{b}\")))\n  \
           print(shown(http.client().client_cert(\"x\", Secret.new(\"y\")).get(\"{a}\")))\n",
        a = a.url("/"),
        b = b.url("/"),
    ));
    assert_eq!(
        run_on(&src, false),
        ["200 a0.0", "200 b0.0", "200 a0.1", "200 b0.1", "200 a1.0"]
    );
}

/// What a server says of the connection is kept to: `Connection: close`,
/// a body that runs to the connection's end, HTTP/1.0, and a time it keeps
/// it for that is no time.
#[test]
fn a_connection_the_server_ends_is_not_kept() {
    let server = Server::new(|at, request| {
        let body = format!("{}.{}", at.conn, at.nth);
        match path_of(request) {
            "/close" => Act::ReplyAndClose(ok("Connection: close\r\n", &body)),
            "/to-end" => Act::ReplyAndClose(format!("HTTP/1.1 200 OK\r\n\r\n{body}").into_bytes()),
            "/old" => Act::ReplyAndClose(
                format!(
                    "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .into_bytes(),
            ),
            "/short" => Act::Reply(ok("Keep-Alive: timeout=1\r\n", &body)),
            _ => Act::Reply(ok("Keep-Alive: timeout=30, max=100\r\n", &body)),
        }
    });
    let mut body = String::from("  let c = http.client()\n");
    for path in ["/close", "/to-end", "/old", "/short", "/kept", "/kept"] {
        body.push_str(&format!(
            "  print(shown(c.get(\"{}\")))\n",
            server.url(path)
        ));
    }
    assert_eq!(
        run_on(&program(&body), false),
        // `/short` is answered on a connection the server would keep a
        // second: not kept. The last two share one.
        [
            "200 0.0", "200 1.0", "200 2.0", "200 3.0", "200 4.0", "200 4.1"
        ]
    );
}

/// Node's `ECONNRESET` and Go's "server closed idle connection": the server
/// closes a connection it kept, without saying it would. The next call finds
/// it closed before it sends, and connects again: no call fails, a `POST`
/// neither, and nothing is sent twice.
#[test]
fn a_connection_closed_while_idle_is_not_used() {
    let server =
        Server::new(|at, _| Act::ReplyAndClose(ok("", &format!("{}.{}", at.conn, at.nth))));
    let url = server.url("/a");
    let src = program(&format!(
        "  let c = http.client()\n  \
           print(shown(c.get(\"{url}\")))\n  \
           let _ = sleep(Duration.ms(50))\n  \
           print(shown(c.send(http.request(\"POST\", \"{url}\").with_body(\"x\"))))\n  \
           let _ = sleep(Duration.ms(50))\n  \
           print(shown(c.get(\"{url}\")))\n"
    ));
    assert_eq!(run_on(&src, false), ["200 0.0", "200 1.0", "200 2.0"]);
    assert_eq!(
        server.lines(),
        [
            ["GET /a HTTP/1.1"],
            ["POST /a HTTP/1.1"],
            ["GET /a HTTP/1.1"]
        ]
    );
}

/// The server closes a kept connection as the request arrives on it, with
/// no response: a `GET` is sent again, once, on a new connection; a `POST`
/// may have been acted on, so it is not, and the call is `Io`.
#[test]
fn a_request_a_kept_connection_dropped_is_sent_again_only_if_it_may_be() {
    let server = Server::new(|at, request| {
        // The second request of a connection is dropped unanswered.
        if at.nth == 1 {
            return Act::Close;
        }
        Act::Reply(ok(
            "",
            &format!("{} {}.{}", request[..4].trim(), at.conn, at.nth),
        ))
    });
    let url = server.url("/a");
    let src = program(&format!(
        "  let c = http.client()\n  \
           print(shown(c.get(\"{url}\")))\n  \
           print(shown(c.get(\"{url}\")))\n  \
           print(shown(c.send(http.request(\"POST\", \"{url}\").with_body(\"x\"))))\n  \
           print(shown(c.send(http.request(\"POST\", \"{url}\").with_body(\"x\"))))\n"
    ));
    assert_eq!(
        run_on(&src, false),
        // The second GET was dropped on connection 0 and answered on 1; the
        // POST after it was dropped on 1, and the next went on a new one.
        ["200 GET 0.0", "200 GET 1.0", "io", "200 POST 2.0"]
    );
    assert_eq!(
        server.lines(),
        [
            vec!["GET /a HTTP/1.1", "GET /a HTTP/1.1"],
            vec!["GET /a HTTP/1.1", "POST /a HTTP/1.1"],
            vec!["POST /a HTTP/1.1"],
        ]
    );
}

/// A server that drops every request unanswered: a `GET` is tried on a new
/// connection once, not for ever.
#[test]
fn a_request_is_sent_again_once() {
    let server = Server::new(|at, _| {
        if at.conn == 0 && at.nth == 0 {
            Act::Reply(ok("", "first"))
        } else {
            Act::Close
        }
    });
    let out = run_on(&gets("http.client()", &server.url("/a"), 2), false);
    assert_eq!(out, ["200 first", "io"]);
    assert_eq!(server.requests().len(), 2);
}

/// Bytes after a response's end are not the next response's: the
/// connection they came on is not used again (the other side of request
/// smuggling, where a response is taken for another request's).
#[test]
fn bytes_after_a_response_end_the_connection() {
    let server = Server::new(|at, _| {
        let mut bytes = ok("", &format!("{}.{}", at.conn, at.nth));
        if at.conn == 0 {
            bytes.extend_from_slice(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nforged");
        }
        Act::Reply(bytes)
    });
    let url = server.url("/a");
    let src = program(&format!(
        "  let c = http.client()\n  \
           print(shown(c.get(\"{url}\")))\n  \
           let _ = sleep(Duration.ms(50))\n  \
           print(shown(c.get(\"{url}\")))\n  \
           print(shown(c.get(\"{url}\")))\n"
    ));
    assert_eq!(run_on(&src, false), ["200 0.0", "200 1.0", "200 1.1"]);
}

/// A response that is not read to its end (it is larger than the client
/// reads) leaves its connection, which is not kept with the rest in it.
#[test]
fn a_response_not_read_to_its_end_is_not_kept() {
    let server = Server::new(|at, request| match path_of(request) {
        "/large" => Act::Reply(ok("", &"x".repeat(5000))),
        _ => Act::Reply(ok("", &format!("{}.{}", at.conn, at.nth))),
    });
    let src = program(&format!(
        "  let c = http.client().max_body(1000)\n  \
           print(shown(c.get(\"{}\")))\n  \
           print(shown(c.get(\"{}\")))\n",
        server.url("/large"),
        server.url("/a"),
    ));
    let out = run_on(&src, false);
    assert!(out[0].starts_with("error: "), "{out:?}");
    assert_eq!(out[1], "200 1.0");
}

/// Go keeps two idle connections a host, so tasks that call one service
/// open and close connections without end. Here each task's connection is
/// kept: eight tasks, five rounds of calls, and eight connections.
#[test]
fn tasks_keep_a_connection_each_on_both_runtimes() {
    for greent in [false, true] {
        let server = Server::new(|_, _| {
            std::thread::sleep(Duration::from_millis(20));
            Act::Reply(ok("", "ok"))
        });
        let url = server.url("/a");
        let src = format!(
            "import \"std/http\"\n\
             fn call(url: String) -> Int with Net = match http.client().get(url) {{\n  \
               Ok(res) => res.status\n  Err(_) => 0\n}}\n\
             pub fn main() with Net, Spawn, Stdio {{\n  \
               var good = 0\n  \
               for _ in 0..5 {{\n    \
                 let tasks = (0..8).to_list().to_array().map(fn(_i: Int) -> Task[Int] with Net, Spawn {{ spawn call(\"{url}\") }})\n    \
                 for t in tasks {{\n      \
                   if t.join() == Ok(200) {{\n        good = good + 1\n      }}\n    }}\n  }}\n  \
               print(\"${{good}}\")\n}}\n"
        );
        assert_eq!(run_on(&src, greent), ["40"], "greent: {greent}");
        let conns = server.requests().len();
        assert!(
            conns <= 8,
            "{conns} connections for 8 tasks (greent: {greent})"
        );
    }
}

/// A file read in ranges, a call each (`get_range`), goes on one
/// connection.
#[test]
fn ranges_of_a_file_go_on_one_connection() {
    let server = Server::new(|_, request| {
        let range = request
            .lines()
            .find_map(|l| l.strip_prefix("Range: bytes="))
            .unwrap_or("0-0");
        let (from, to) = range.split_once('-').unwrap();
        let (from, to): (usize, usize) = (from.parse().unwrap(), to.parse().unwrap());
        let file = "0123456789abcdefghij";
        let part = &file[from..=to.min(file.len() - 1)];
        Act::Reply(
            format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {}\r\n\r\n{part}",
                from + part.len() - 1,
                file.len(),
                part.len()
            )
            .into_bytes(),
        )
    });
    let url = server.url("/file");
    let src = format!(
        "import \"std/http\"\n\
         pub fn main() with Net, Stdio {{\n  \
           let c = http.client()\n  \
           var text = \"\"\n  \
           for i in 0..4 {{\n    \
             match c.get_range(\"{url}\", from: i * 5, len: 5) {{\n      \
               Ok(res) => text = text + res.text().unwrap_or(\"?\")\n      \
               Err(e) => text = text + \"error: ${{e}}\"\n    }}\n  }}\n  \
           print(text)\n}}\n"
    );
    assert_eq!(run_on(&src, false), ["0123456789abcdefghij"]);
    assert_eq!(server.requests().len(), 1);
}
