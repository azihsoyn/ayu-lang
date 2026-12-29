//! HTTP bodies in pieces, the client's half (SPEC §13.6, "Bodies in
//! pieces"): `send_fold` and `get_fold`, `send_unfold` and `get_range`, on
//! both runtimes, and how a recording keeps what they read and sent (SPEC
//! §12.8).
//!
//! Against a small server in Rust on port 0 of this machine, which answers
//! what each test says and keeps what it was sent; nothing here reaches
//! another machine. The bodies are small and the pieces tiny:
//! `AYU_TEST_HTTP_CHUNK` sets the host's piece size for a run.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A request as the server read it: its head, and its body, decoded from
/// chunks if it came in them.
#[derive(Clone, Debug)]
struct Got {
    head: String,
    body: Vec<u8>,
}

impl Got {
    fn path(&self) -> &str {
        self.head.split(' ').nth(1).unwrap_or("")
    }

    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

/// What the server does with a request: writes to the connection, and may
/// wait (until `stop`) before it returns and the connection is closed.
type Answer = dyn Fn(&Got, &mut TcpStream, &AtomicBool) + Send + Sync;

/// A server on port 0 of 127.0.0.1, on threads of its own, which stops
/// when dropped.
struct Server {
    port: u16,
    got: Arc<Mutex<Vec<Got>>>,
    stop: Arc<AtomicBool>,
    accepting: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn new(answer: impl Fn(&Got, &mut TcpStream, &AtomicBool) + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let answer: Arc<Answer> = Arc::new(answer);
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

    fn requests(&self) -> Vec<Got> {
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

/// Reads until `buf` holds `n` bytes from `at`; false if the connection
/// ended or the server is stopping.
fn fill(conn: &mut TcpStream, buf: &mut Vec<u8>, until: usize, stop: &AtomicBool) -> bool {
    let mut chunk = [0u8; 4096];
    while buf.len() < until {
        if stop.load(Ordering::SeqCst) {
            return false;
        }
        match conn.read(&mut chunk) {
            Ok(0) => return false,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => {}
        }
    }
    true
}

/// Reads a line ending in CR LF from `buf` at `*at`, reading more as needed.
fn line(
    conn: &mut TcpStream,
    buf: &mut Vec<u8>,
    at: &mut usize,
    stop: &AtomicBool,
) -> Option<String> {
    loop {
        if let Some(i) = buf[*at..].windows(2).position(|w| w == b"\r\n") {
            let l = String::from_utf8_lossy(&buf[*at..*at + i]).into_owned();
            *at += i + 2;
            return Some(l);
        }
        let want = buf.len() + 1;
        if !fill(conn, buf, want, stop) {
            return None;
        }
    }
}

fn serve(mut conn: TcpStream, got: &Mutex<Vec<Got>>, stop: &AtomicBool, answer: &Answer) {
    conn.set_nonblocking(false).unwrap();
    conn.set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let mut buf = Vec::new();
    let mut at = 0;
    let mut head = String::new();
    loop {
        let Some(l) = line(&mut conn, &mut buf, &mut at, stop) else {
            return;
        };
        if l.is_empty() {
            break;
        }
        head.push_str(&l);
        head.push_str("\r\n");
    }
    let mut request = Got {
        head,
        body: Vec::new(),
    };
    if request
        .header("transfer-encoding")
        .is_some_and(|v| v.eq_ignore_ascii_case("chunked"))
    {
        loop {
            let Some(size) = line(&mut conn, &mut buf, &mut at, stop) else {
                return;
            };
            let size = usize::from_str_radix(&size, 16).unwrap();
            if !fill(&mut conn, &mut buf, at + size + 2, stop) {
                return;
            }
            request.body.extend_from_slice(&buf[at..at + size]);
            assert_eq!(&buf[at + size..at + size + 2], b"\r\n");
            at += size + 2;
            if size == 0 {
                break;
            }
        }
    } else if let Some(n) = request.header("content-length") {
        let n: usize = n.parse().unwrap();
        if !fill(&mut conn, &mut buf, at + n, stop) {
            return;
        }
        request.body = buf[at..at + n].to_vec();
    }
    got.lock().unwrap().push(request.clone());
    answer(&request, &mut conn, stop);
}

/// A response with `Content-Length`.
fn reply(status: &str, headers: &[&str], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\n");
    for h in headers {
        out.push_str(h);
        out.push_str("\r\n");
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    let mut out = out.into_bytes();
    out.extend_from_slice(body);
    out
}

/// A response in chunks of the sizes given, which may differ from the
/// client's pieces.
fn chunked(body: &[u8], sizes: &[usize]) -> Vec<u8> {
    let mut out = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    let mut rest = body;
    let mut i = 0;
    while !rest.is_empty() {
        let n = sizes[i % sizes.len()].min(rest.len());
        out.extend_from_slice(format!("{n:x};ext=1\r\n").as_bytes());
        out.extend_from_slice(&rest[..n]);
        out.extend_from_slice(b"\r\n");
        rest = &rest[n..];
        i += 1;
    }
    out.extend_from_slice(b"0\r\nTrailer-Kind: t\r\n\r\n");
    out
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new(name: &str) -> Dir {
        let dir =
            std::env::temp_dir().join(format!("ayu-http-pieces-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.join(file), text).unwrap();
    }

    /// Runs `ayu` here with `env`: (success, stdout, stderr).
    fn ayu(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .current_dir(&self.0)
            .env("AYU_NO_CACHE", "1")
            .env_remove("AYU_RUNTIME")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// `ayu run main.ayu -- <base>` with pieces of `chunk` bytes, which must
    /// succeed: its output.
    fn run(&self, base: &str, chunk: usize, env: &[(&str, &str)]) -> String {
        let chunk = chunk.to_string();
        let mut env = env.to_vec();
        env.push(("AYU_TEST_HTTP_CHUNK", &chunk));
        let (ok, out, err) = self.ayu(&["run", "main.ayu", "--", base], &env);
        assert!(ok, "the run failed:\n{out}\n{err}");
        out
    }
}

/// The two runtimes a module with tasks runs on (SPEC §8.4).
const RUNTIMES: [&str; 2] = ["greent", "threads"];

/// Text with characters of two, three and four bytes, so that a piece ends
/// inside one at every size.
const TEXT: &str = "añb€c😀d\nline two\né\n";

/// A program whose `fold(url, limit)` gets `url` and folds over its body:
/// the status, the pieces, and the body put together.
const FOLD: &str = r#"
import "std/http"

fn fold(url: String, limit: Int) -> String with Net {
  let r = http.client().get_fold(url, (Bytes.new(), 0), fn(s: (Bytes, Int), piece: Bytes) -> Step[(Bytes, Int)] {
    let (all, n) = s
    Continue((all.concat(piece), n + 1))
  }, limit: limit)
  match r {
    Ok((res, (all, n))) => "${res.status} ${res.header("X-Kind").unwrap_or("-")} ${n} ${res.body.len()} ${all.decode_utf8().unwrap_or("not UTF-8")}"
    Err(http.TooLarge(why)) => "too large: ${why}"
    Err(e) => "error: ${e}"
  }
}

pub fn main() with Net, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  print(fold("${base}/length", 1000))
  print(fold("${base}/chunked", 1000))
  print(fold("${base}/to-end", 1000))
}
"#;

#[test]
fn a_fold_sees_every_byte_once_wherever_its_pieces_end() {
    let server = Server::new(|req, conn, _| {
        let out = match req.path() {
            "/length" => reply("200 OK", &["X-Kind: length"], TEXT.as_bytes()),
            "/chunked" => chunked(TEXT.as_bytes(), &[3, 1, 7]),
            _ => format!("HTTP/1.1 200 OK\r\nX-Kind: end\r\n\r\n{TEXT}").into_bytes(),
        };
        let _ = conn.write_all(&out);
    });
    let dir = Dir::new("bounds");
    dir.write("main.ayu", FOLD);
    let len = TEXT.len();
    let text = TEXT;
    for chunk in [1, 2, 3, 5, 64 * 1024] {
        let out = dir.run(&server.url(""), chunk, &[]);
        let n = len.div_ceil(chunk);
        assert_eq!(
            out,
            format!("200 length {n} 0 {text}\n200 - {n} 0 {text}\n200 end {n} 0 {text}\n"),
            "pieces of {chunk}"
        );
    }
}

/// An answer sent little by little (server-sent events, a model's words) is
/// folded as it comes: the server sends each part only once the program has
/// said, from inside the fold, that it has the one before. A client that
/// waited for more than has come would wait for ever.
#[test]
fn a_fold_is_given_what_has_come_and_waits_for_no_more() {
    for runtime in RUNTIMES {
        // The parts of the answer as they are sent, and the pieces to be seen.
        let ways: [(&str, &[&str]); 3] = [
            (
                "/length",
                &["HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nab", "cd", "ef"],
            ),
            // Cut before the CR LF that ends a chunk, inside the next one's
            // size, and before the end of the trailers.
            (
                "/chunked",
                &[
                    "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab",
                    "\r\n1\r\nc\r\n1\r\nd\r\n0",
                    "2\r\nef\r\n0\r\nTrailer-Kind: t\r\n",
                    "\r\n",
                ],
            ),
            ("/to-end", &["HTTP/1.1 200 OK\r\n\r\nab", "cd", "ef"]),
        ];
        let had = Arc::new(Mutex::new(0));
        let server = Server::new({
            let had = had.clone();
            move |req, conn, stop| {
                if req.path().starts_with("/had") {
                    *had.lock().unwrap() += 1;
                    let _ = conn.write_all(&reply("200 OK", &[], b""));
                    return;
                }
                *had.lock().unwrap() = 0;
                let parts = ways.iter().find(|(p, _)| *p == req.path()).unwrap().1;
                for (i, part) in parts.iter().enumerate() {
                    while *had.lock().unwrap() < i {
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    if conn.write_all(part.as_bytes()).is_err() {
                        return;
                    }
                }
            }
        });
        let dir = Dir::new(&format!("comes-{runtime}"));
        dir.write(
            "main.ayu",
            r#"
import "std/http"

fn fold(base: String, path: String) -> String with Net {
  let r = http.client().timeout(Duration.s(20)).get_fold(base + path, "", fn(seen, piece) {
    let _ = http.fetch("${base}/had")
    Continue("${seen}[${piece.decode_utf8().unwrap_or("?")}]")
  }, limit: 1000)
  match r {
    Ok((_, seen)) => seen
    Err(e) => "error: ${e}"
  }
}

pub fn main() with Net, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  for path in ["/length", "/chunked", "/to-end"] { print(fold(base, path)) }
}
"#,
        );
        let out = dir.run(&server.url(""), 64 * 1024, &[("AYU_RUNTIME", runtime)]);
        assert_eq!(out, "[ab][cd][ef]\n".repeat(3), "on {runtime}");
    }
}

#[test]
fn a_body_over_the_limit_is_too_large() {
    let server = Server::new(|req, conn, _| {
        let out = match req.path() {
            "/length" => reply("200 OK", &[], TEXT.as_bytes()),
            "/chunked" => chunked(TEXT.as_bytes(), &[4]),
            _ => format!("HTTP/1.1 200 OK\r\n\r\n{TEXT}").into_bytes(),
        };
        let _ = conn.write_all(&out);
    });
    let dir = Dir::new("limit");
    dir.write("main.ayu", &FOLD.replace("1000", "10"));
    let out = dir.run(&server.url(""), 4, &[]);
    let line = "too large: the body of the response from 127.0.0.1 is larger than 10 bytes (the fold's limit)";
    assert_eq!(out, format!("{line}\n{line}\n{line}\n"));
    // A body of exactly the limit is taken.
    dir.write("main.ayu", &FOLD.replace("1000", &TEXT.len().to_string()));
    let out = dir.run(&server.url(""), 4, &[]);
    let n = TEXT.len().div_ceil(4);
    assert_eq!(out, format!("200 - {n} 0 {TEXT}\n").repeat(3));
}

#[test]
fn a_stop_ends_the_fold_and_the_connection() {
    // A body far larger than is read: a `Stop` closes the connection, and
    // the server's write fails instead of waiting.
    let closed = Arc::new(AtomicBool::new(false));
    let seen = closed.clone();
    let server = Server::new(move |_, conn, stop| {
        let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000000\r\n\r\n");
        let piece = [b'x'; 4096];
        while !stop.load(Ordering::SeqCst) {
            if conn.write_all(&piece).is_err() {
                seen.store(true, Ordering::SeqCst);
                return;
            }
        }
    });
    let dir = Dir::new("stop");
    dir.write(
        "main.ayu",
        r#"
import "std/http"

pub fn main() with Net, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  let r = http.client().get_fold("${base}/big", 0, fn(n: Int, piece: Bytes) -> Step[Int] {
    if n + piece.len() >= 10 { Stop(n + piece.len()) } else { Continue(n + piece.len()) }
  }, limit: 1000000000)
  match r {
    Ok((res, n)) => print("${res.status} ${n}")
    Err(e) => print("error: ${e}")
  }
}
"#,
    );
    let out = dir.run(&server.url(""), 4, &[]);
    assert_eq!(out, "200 12\n");
    for _ in 0..200 {
        if closed.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(closed.load(Ordering::SeqCst), "the connection stayed open");
}

/// A task that fails in the middle of a fold, or of an unfold, leaves no
/// connection open: the host closes it when the task ends, on both
/// runtimes.
#[test]
fn a_task_that_fails_mid_body_leaves_no_connection_open() {
    let closed = Arc::new(Mutex::new(Vec::new()));
    let seen = closed.clone();
    let server = Server::new(move |req, conn, stop| {
        let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000000\r\n\r\n");
        let piece = [b'x'; 4096];
        while !stop.load(Ordering::SeqCst) {
            if conn.write_all(&piece).is_err() {
                seen.lock().unwrap().push(req.path().to_string());
                return;
            }
        }
    });
    let dir = Dir::new("trap");
    dir.write(
        "main.ayu",
        r#"
import "std/http"

fn fold(url: String) -> Int with Net {
  match http.client().get_fold(url, 0, fn(n: Int, piece: Bytes) -> Step[Int] {
    assert(n < 8)
    Continue(n + piece.len())
  }, limit: 1000000000) {
    Ok((_, n)) => n
    Err(_) => -1
  }
}

pub fn main() with Net, Spawn, Clock, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  let t = spawn fold("${base}/fold")
  print("${t.try_join().is_err()}")
  // The task is gone, and its connection with it, while the run goes on.
  let _ = sleep(Duration.ms(500))
  print("done")
}
"#,
    );
    for runtime in RUNTIMES {
        closed.lock().unwrap().clear();
        let out = dir.run(&server.url(""), 4, &[("AYU_RUNTIME", runtime)]);
        assert_eq!(out, "true\ndone\n", "{runtime}");
        assert_eq!(*closed.lock().unwrap(), ["/fold"], "{runtime}");
    }
}

#[test]
fn an_unfold_is_sent_in_chunks() {
    let server = Server::new(|req, conn, _| {
        let body = format!(
            "{} {} {}",
            req.header("transfer-encoding").unwrap_or_default(),
            req.header("content-length").unwrap_or("-".to_string()),
            String::from_utf8_lossy(&req.body)
        );
        let _ = conn.write_all(&reply("201 Created", &[], body.as_bytes()));
    });
    let dir = Dir::new("unfold");
    dir.write(
        "main.ayu",
        r#"
import "std/http"

pub fn main() with Net, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  let req = http.request("PUT", "${base}/upload").with_header("Content-Type", "text/csv").with_body("dropped")
  let r = http.client().send_unfold(req, 0, fn(i: Int) -> Option[(Bytes, Int)] {
    if i < 3 { Some(("row ${i}\n".to_bytes(), i + 1)) } else if i == 3 { Some((Bytes.new(), 4)) } else { None }
  })
  match r {
    Ok(res) => print("${res.status} ${res.text().unwrap_or("?")}")
    Err(e) => print("error: ${e}")
  }
}
"#,
    );
    let out = dir.run(&server.url(""), 4, &[]);
    assert_eq!(out, "201 chunked - row 0\nrow 1\nrow 2\n\n");
    let got = server.requests();
    assert_eq!(got.len(), 1);
    assert!(
        got[0].head.starts_with("PUT /upload HTTP/1.1\r\n"),
        "{:?}",
        got[0]
    );
    assert_eq!(got[0].header("content-type").as_deref(), Some("text/csv"));
}

#[test]
fn a_range_is_read_from_a_206_or_cut_from_a_200() {
    const WHOLE: &str = "0123456789abcdef";
    let server = Server::new(|req, conn, _| {
        let range = req.header("range").unwrap_or_default();
        let (a, b) = range
            .strip_prefix("bytes=")
            .and_then(|r| r.split_once('-'))
            .map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()))
            .unwrap_or((0, 0));
        let out = match req.path() {
            "/ranges" => {
                let b = b.min(WHOLE.len() - 1);
                reply(
                    "206 Partial Content",
                    &[&format!("Content-Range: bytes {a}-{b}/{}", WHOLE.len())],
                    &WHOLE.as_bytes()[a..=b],
                )
            }
            "/whole" => reply("200 OK", &[], WHOLE.as_bytes()),
            "/whole-chunked" => chunked(WHOLE.as_bytes(), &[3]),
            "/wrong" => reply(
                "206 Partial Content",
                &["Content-Range: bytes 0-3/16"],
                b"0123",
            ),
            _ => reply("404 Not Found", &[], b"none\n"),
        };
        let _ = conn.write_all(&out);
    });
    let dir = Dir::new("range");
    dir.write(
        "main.ayu",
        r#"
import "std/http"

fn range(url: String, from: Int, len: Int) -> String with Net = match http.client().get_range(url, from: from, len: len) {
  Ok(res) => "${res.status} ${res.text().unwrap_or("?")}"
  Err(e) => "error: ${e}"
}

pub fn main() with Net, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  print(range("${base}/ranges", 3, 4))
  print(range("${base}/ranges", 12, 10))
  print(range("${base}/whole", 3, 4))
  print(range("${base}/whole-chunked", 10, 100))
  print(range("${base}/whole", 20, 4))
  print(range("${base}/wrong", 3, 4))
  print(range("${base}/missing", 0, 4))
  let asked = http.client().send(http.request("GET", "${base}/x").with_header("Range", "bytes=0-1"))
  print("${asked.is_ok()}")
  match http.client().max_body(3).get_range("${base}/ranges", from: 0, len: 4) {
    Ok(res) => print("${res.status}")
    Err(e) => print("error: ${e}")
  }
  // A 200 is read up to the range's end, which max_body bounds: not the
  // whole body.
  let small = http.client().max_body(10)
  print(match small.get_range("${base}/whole", from: 0, len: 4) {
    Ok(res) => "${res.status} ${res.text().unwrap_or("?")}"
    Err(e) => "error: ${e}"
  })
  print(match small.get_range("${base}/whole", from: 8, len: 4) {
    Ok(res) => "${res.status} ${res.text().unwrap_or("?")}"
    Err(e) => "error: ${e}"
  })
}
"#,
    );
    let out = dir.run(&server.url(""), 4, &[]);
    assert_eq!(
        out,
        "206 3456\n\
         206 cdef\n\
         200 3456\n\
         200 abcdef\n\
         200 \n\
         error: the response is not HTTP/1.1: 127.0.0.1 answered 206 with bytes 0 to 3, not the range asked, 3 to 6\n\
         404 none\n\n\
         true\n\
         error: the range of 4 bytes is larger than the client's max_body, 3\n\
         200 0123\n\
         error: 127.0.0.1 answered 200 without the range, and the range ends past the client's max_body, 10\n"
    );
    let ranges: Vec<String> = server
        .requests()
        .iter()
        .filter_map(|g| g.header("range"))
        .collect();
    assert_eq!(&ranges[..3], ["bytes=3-6", "bytes=12-21", "bytes=3-6"]);
}

/// A fold in a task stops between pieces, and within one, when the task is
/// cancelled, on both runtimes.
#[test]
fn a_fold_stops_when_its_task_is_cancelled() {
    let server = Server::new(|_, conn, stop| {
        let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nfish");
        let _ = conn.flush();
        std::thread::sleep(Duration::from_millis(100));
        let _ = conn.write_all(b"ayu!");
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let dir = Dir::new("cancel");
    dir.write(
        "main.ayu",
        r#"
import "std/http"

fn fold(url: String) -> String with Net, Stdio {
  let r = http.client().get_fold(url, 0, fn(n: Int, piece: Bytes) -> Step[Int] with Stdio {
    print("piece ${piece.decode_utf8().unwrap_or("?")}")
    Continue(n + piece.len())
  }, limit: 100000)
  match r {
    Ok((_, n)) => "read ${n}"
    Err(e) => "${e}"
  }
}

pub fn main() with Net, Spawn, Clock, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  let started = Instant.now()
  let t = spawn fold("${base}/slow")
  let _ = sleep(Duration.ms(600))
  t.cancel()
  print(t.join().unwrap_or("failed"))
  print(if started.elapsed() < Duration.s(5) { "soon" } else { "late" })
}
"#,
    );
    for runtime in RUNTIMES {
        let out = dir.run(&server.url(""), 4, &[("AYU_RUNTIME", runtime)]);
        assert_eq!(
            out, "piece fish\npiece ayu!\ncancelled\nsoon\n",
            "{runtime}"
        );
    }
}

/// A program that folds over the bodies of `/ok`, `/missing` and `/down`,
/// printing each piece `f` is given.
const STATUSES: &str = r#"
import "std/http"

fn fold(url: String) -> String with Net, Stdio {
  let r = http.client().get_fold(url, -1, fn(n: Int, piece: Bytes) -> Step[Int] with Stdio {
    print("folded ${piece.decode_utf8().unwrap_or("?")}")
    Continue(n + piece.len())
  }, limit: 100)
  match r {
    Ok((res, n)) => "${res.status} ${n} ${res.text().unwrap_or("?")}"
    Err(e) => "error: ${e}"
  }
}

pub fn main() with Net, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  print(fold("${base}/ok"))
  print(fold("${base}/missing"))
  print(fold("${base}/down"))
}
"#;

fn statuses_server() -> Server {
    Server::new(|req, conn, _| {
        let out = match req.path() {
            "/ok" => reply("200 OK", &[], b"data"),
            "/missing" => reply("404 Not Found", &[], b"no such export"),
            _ => chunked(b"try again later", &[4]),
        };
        let out = if req.path() == "/down" {
            String::from_utf8(out)
                .unwrap()
                .replacen("200 OK", "503 Service Unavailable", 1)
                .into_bytes()
        } else {
            out
        };
        let _ = conn.write_all(&out);
    })
}

/// Only a success is folded: another status's body is read whole into the
/// response, `f` is never called, and the state is `init`; and so it is
/// recorded and replayed.
#[test]
fn only_a_success_is_folded() {
    let dir = Dir::new("statuses");
    dir.write("main.ayu", STATUSES);
    let server = statuses_server();
    let base = server.url("");
    let want = "folded da\nfolded ta\n200 3 \n404 -1 no such export\n503 -1 try again later\n";
    assert_eq!(dir.run(&base, 2, &[]), want);
    let (ok, out, err) = dir.ayu(
        &["run", "main.ayu", "--record=run.ayurec", "--", &base],
        &[("AYU_TEST_HTTP_CHUNK", "2")],
    );
    assert!(ok, "{err}");
    assert_eq!(out, want);
    drop(server);
    let text = std::fs::read_to_string(dir.path("run.ayurec")).unwrap();
    // Three opened, and pieces read of the success alone: two and its end.
    assert_eq!(calls(&text, "http.open").len(), 3, "{text}");
    assert_eq!(calls(&text, "http.chunk").len(), 3, "{text}");
    assert!(text.contains(&hex(b"no such export")), "{text}");
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, want);
    // An error's body is held to max_body, as `send` holds it.
    let server = statuses_server();
    dir.write(
        "main.ayu",
        &STATUSES.replace("http.client()", "http.client().max_body(5)"),
    );
    let too_large =
        "error: the body of the response from 127.0.0.1 is larger than 5 bytes (max_body)";
    assert_eq!(
        dir.run(&server.url(""), 2, &[]),
        format!("folded da\nfolded ta\n200 3 \n{too_large}\n{too_large}\n")
    );
}

/// A limit of 0 means nothing, and is refused by the contract.
#[test]
fn a_limit_of_0_is_refused() {
    let server = Server::new(|_, conn, _| {
        let _ = conn.write_all(&reply("200 OK", &[], b"data"));
    });
    let dir = Dir::new("limit-0");
    dir.write("main.ayu", &FOLD.replace("1000", "0"));
    let (ok, _, err) = dir.ayu(&["run", "main.ayu", "--", &server.url("")], &[]);
    assert!(!ok);
    assert!(err.contains("requires limit > 0"), "{err}");
    assert!(server.requests().is_empty());
}

#[test]
fn the_builtins_beneath_are_the_preludes() {
    let dir = Dir::new("prelude-only");
    dir.write(
        "main.ayu",
        "pub fn main() with Net {\n  let _ = http_open(Bytes.new(), 10)\n}\n",
    );
    let (ok, _, err) = dir.ayu(&["check", "main.ayu"], &[]);
    assert!(!ok);
    assert!(
        err.contains("'http_open' is the prelude's: the host holds the connection between calls"),
        "{err}"
    );
}

#[test]
fn net_in_ayu_toml_is_checked_before_connecting() {
    let server = Server::new(|_, conn, _| {
        let _ = conn.write_all(&reply("200 OK", &[], b"hi"));
    });
    let dir = Dir::new("peers");
    dir.write(
        "ayu.toml",
        "[package]\nname = \"p\"\n\n[net]\nconnect = [\"127.0.0.1:1\"]\n",
    );
    dir.write(
        "main.ayu",
        r#"
import "std/http"

pub fn main() with Net, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  let c = http.client()
  match c.get_fold("${base}/a", 0, fn(n: Int, p: Bytes) -> Step[Int] { Continue(n + p.len()) }, limit: 10) {
    Ok(_) => print("folded")
    Err(e) => print("fold: ${e}")
  }
  match c.send_unfold(http.request("POST", "${base}/b"), 0, fn(i: Int) -> Option[(Bytes, Int)] { None }) {
    Ok(_) => print("sent")
    Err(e) => print("unfold: ${e}")
  }
  match c.get_range("${base}/c", from: 0, len: 1) {
    Ok(_) => print("ranged")
    Err(e) => print("range: ${e}")
  }
}
"#,
    );
    let out = dir.run(&server.url(""), 4, &[]);
    assert!(
        out.lines().count() == 3 && out.lines().all(|l| l.contains("[net]")),
        "{out}"
    );
    assert!(server.requests().is_empty());
}

fn calls<'a>(recording: &'a str, call: &str) -> Vec<&'a str> {
    let tag = format!(" {call} ");
    recording.lines().filter(|l| l.contains(&tag)).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

const RECORDED: &str = r#"
import "std/http"

pub fn main() with Net, Stdio, Env {
  let base = args().get(0).unwrap_or("")
  let c = http.client()
  let up = c.send_unfold(http.request("POST", "${base}/upload"), 0, fn(i: Int) -> Option[(Bytes, Int)] {
    if i < 3 { Some(("row ${i}\n".to_bytes(), i + 1)) } else { None }
  })
  match up {
    Ok(res) => print("${res.status} ${res.text().unwrap_or("?")}")
    Err(e) => print("error: ${e}")
  }
  match c.get_fold("${base}/data", "", fn(s: String, p: Bytes) -> Step[String] { Continue(s + p.decode_utf8().unwrap_or("?") + "|") }, limit: 100) {
    Ok((res, s)) => print("${res.status} ${s}")
    Err(e) => print("error: ${e}")
  }
  match c.get_range("${base}/data", from: 2, len: 3) {
    Ok(res) => print("${res.status} ${res.text().unwrap_or("?")}")
    Err(e) => print("error: ${e}")
  }
}
"#;

fn recorded_server() -> Server {
    Server::new(|req, conn, _| {
        let out = match req.path() {
            "/upload" => reply(
                "201 Created",
                &[],
                format!("got {}", req.body.len()).as_bytes(),
            ),
            _ => chunked(b"aaaabbbbaaaacc", &[5]),
        };
        let _ = conn.write_all(&out);
    })
}

#[test]
fn a_recording_keeps_bodies_by_content_and_replays_them() {
    let dir = Dir::new("record");
    dir.write("main.ayu", RECORDED);
    let server = recorded_server();
    let base = server.url("");
    let (ok, out, err) = dir.ayu(
        &["run", "main.ayu", "--record=run.ayurec", "--", &base],
        &[("AYU_TEST_HTTP_CHUNK", "4")],
    );
    assert!(ok, "{err}");
    let want = "201 got 18\n200 aaaa|bbbb|aaaa|cc|\n200 aab\n";
    assert_eq!(out, want);
    let text = std::fs::read_to_string(dir.path("run.ayurec")).unwrap();
    // Four pieces read, of three contents: `aaaa` read twice is kept once;
    // the range is kept as a piece too.
    let chunks = calls(&text, "http.chunk");
    assert_eq!(chunks.len(), 5, "{text}");
    let pieces: Vec<&&str> = chunks.iter().filter(|l| l.contains(" @")).collect();
    assert_eq!(pieces.len(), 4, "{text}");
    let ranges = calls(&text, "http.range");
    assert!(ranges.len() == 1 && ranges[0].contains(" @"), "{text}");
    for b in ["aaaa", "bbbb", "cc"] {
        assert!(
            dir.path("run.blobs")
                .join(ayu::replay::sha256(b.as_bytes()))
                .exists(),
            "{b}"
        );
    }
    // What was sent is kept by its hash and length.
    let writes = calls(&text, "http.write");
    assert_eq!(writes.len(), 3);
    assert!(!text.contains(&hex(b"row 0")), "{text}");
    // The replay connects to nothing: the server is gone.
    drop(server);
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, want);
    assert!(err.contains("the run matched the recording"), "{err}");
    // A write of other bytes than were recorded is a divergence.
    let first = writes[0];
    let payload = first.rsplit(' ').next().unwrap();
    let other = hex(format!("sha256 {} (5 bytes)", ayu::replay::sha256(b"other")).as_bytes());
    let changed = text.replace(first, &first.replace(payload, &other));
    std::fs::write(dir.path("changed.ayurec"), changed).unwrap();
    copy_dir(&dir.path("run.blobs"), &dir.path("changed.blobs"));
    let (ok, _, err) = dir.ayu(&["replay", "changed.ayurec"], &[]);
    assert!(!ok, "{err}");
    assert!(
        err.contains("the replay diverged from the recording: thread 0 wrote sha256 ")
            && err.contains(&format!(
                "but the recording has sha256 {} (5 bytes)",
                ayu::replay::sha256(b"other")
            )),
        "{err}"
    );
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

#[test]
fn past_max_blob_a_recording_keeps_hashes_and_a_replay_names_the_body() {
    let dir = Dir::new("max-blob");
    dir.write("main.ayu", RECORDED);
    // Six bytes of each body: its first piece is kept, the rest only by
    // their hashes.
    dir.write(
        "ayu.toml",
        "[package]\nname = \"p\"\n\n[record]\nmax_blob = \"6B\"\n",
    );
    let server = recorded_server();
    let base = server.url("");
    let (ok, _, err) = dir.ayu(
        &["run", "main.ayu", "--record=run.ayurec", "--", &base],
        &[("AYU_TEST_HTTP_CHUNK", "4")],
    );
    assert!(ok, "{err}");
    drop(server);
    let text = std::fs::read_to_string(dir.path("run.ayurec")).unwrap();
    let chunks = calls(&text, "http.chunk");
    let bbbb = ayu::replay::sha256(b"bbbb");
    assert!(chunks[0].contains(" @"), "{text}");
    assert!(chunks[1].contains(&format!(" #{bbbb}:4 ")), "{text}");
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(!ok);
    let blob = Path::new("run.blobs").join(&bbbb);
    assert!(
        err.contains(&format!(
            "the replay stopped: http.chunk(\"GET {base}/data\", "
        )) && err.contains(&format!(
            "read 4 bytes, sha256 {bbbb}, which the recording keeps only by its hash ([record] max_blob in ayu.toml): put those bytes in {} and replay again",
            blob.display()
        )),
        "{err}"
    );
    // Wrong bytes are not taken in their place.
    std::fs::write(dir.path("run.blobs").join(&bbbb), "bbbx").unwrap();
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(!ok && err.contains("holds other bytes"), "{err}");
    // Given the bytes (a recording that kept them all has them: the range's
    // answer too), the replay goes on.
    std::fs::write(dir.path("ayu.toml"), "[record]\nmax_blob = \"none\"\n").unwrap();
    let server = recorded_server();
    let (ok, _, err) = dir.ayu(
        &[
            "run",
            "main.ayu",
            "--record=all.ayurec",
            "--",
            &server.url(""),
        ],
        &[("AYU_TEST_HTTP_CHUNK", "4")],
    );
    assert!(ok, "{err}");
    drop(server);
    copy_dir(&dir.path("all.blobs"), &dir.path("run.blobs"));
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "201 got 18\n200 aaaa|bbbb|aaaa|cc|\n200 aab\n");
}

#[test]
fn the_example_downloads_and_uploads_in_pieces() {
    let server = Server::new(|req, conn, _| {
        let out = if req.head.starts_with("POST") {
            reply("200 OK", &[], &req.body)
        } else if req.header("range").is_some() {
            reply(
                "206 Partial Content",
                &["Content-Range: bytes 0-7/12"],
                b"one\ntwo\n",
            )
        } else {
            chunked(b"one\ntwo\nfish", &[5])
        };
        let _ = conn.write_all(&out);
    });
    let dir = Dir::new("example");
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/download.ayu");
    let url = server.url("/data");
    let (ok, out, err) = dir.ayu(
        &["run", example.to_str().unwrap(), "--", &url],
        &[("AYU_TEST_HTTP_CHUNK", "5")],
    );
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "200: 12 bytes, 2 lines\n206: it begins with one\ntwo\n\n200: 2 lines sent back\n"
    );
    let got = server.requests();
    assert_eq!(got.last().unwrap().body, b"line 0\nline 1\n");
}
