//! The client side of the tests of a server's bodies in pieces
//! (`tests/server_pieces.rs`, and executables in `tests/exe.rs`): a server
//! program, and what is sent to it.

#![allow(dead_code)]

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// A server whose route `PUT /files/:name` takes its body in pieces: it
/// answers the bytes and a sum of them, refuses a request without
/// `Authorization`, and stops after the first piece when asked to. Every
/// other request is read whole. It stops after four connections.
pub const SERVER: &str = r#"import "std/http"

fn app(req: http.Request) -> http.Response = http.text(200, "whole ${req.method} ${req.body.len()}\n")

fn add(s: (Int, Int), piece: Bytes) -> Step[(Int, Int)] {
  var sum = s.1
  for b in piece {
    sum = (sum * 31 + b) % 1000000007
  }
  Continue((s.0 + piece.len(), sum))
}

fn first(s: (Int, Int), piece: Bytes) -> Step[(Int, Int)] = Stop((piece.len(), 0))

fn upload(req: http.Request, body: http.Incoming) -> http.Response with Net {
  if req.header("Authorization").is_none() {
    return body.refuse(http.text(401, "no\n"))
  }
  let f = if req.header("Stop").is_some() { first } else { add }
  match body.fold((0, 0), f, limit: 1000000, within_ms: 20000) {
    Ok((n, sum)) => http.text(200, "took ${n} sum ${sum}\n")
    Err(why) => why.response()
  }
}

pub fn main() with Net, Spawn, Stdio {
  match http.server().on("127.0.0.1", port: 0).stop_after(4).run_streaming(app, ["PUT /files/:name"].to_list(), upload) {
    Ok(_) => print("stopped")
    Err(e) => print("error: " + e)
  }
}
"#;

/// The body each upload sends: 4,500 bytes, in three pieces.
pub fn body() -> Vec<u8> {
    (0..4500u32).map(|i| (i * 7 % 251) as u8).collect()
}

/// What `add` makes of `bytes`.
fn sum(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0u64, |s, b| (s * 31 + u64::from(*b)) % 1_000_000_007)
}

/// `body` in chunks of 1,500 bytes, as `Transfer-Encoding: chunked` sends it.
fn chunked(body: &[u8]) -> Vec<Vec<u8>> {
    let mut pieces: Vec<Vec<u8>> = body
        .chunks(1500)
        .map(|c| {
            let mut p = format!("{:X}\r\n", c.len()).into_bytes();
            p.extend_from_slice(c);
            p.extend_from_slice(b"\r\n");
            p
        })
        .collect();
    pieces.push(b"0\r\n\r\n".to_vec());
    pieces
}

/// Writes `pieces` on `conn`, each a little after the one before, so that
/// the server reads them apart.
fn send(conn: &mut TcpStream, pieces: &[Vec<u8>]) {
    for p in pieces {
        std::thread::sleep(Duration::from_millis(60));
        // (The server may have answered and closed: a refused body.)
        let _ = conn.write_all(p);
    }
}

/// One response from `conn`: its head and its body, by its
/// `Content-Length`.
fn response(conn: &mut TcpStream) -> (String, String) {
    let mut reader = std::io::BufReader::new(conn);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "the connection ended inside a head: {head}");
        head.push_str(&line);
        if line == "\r\n" {
            break;
        }
    }
    let length: usize = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse().unwrap())
        })
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();
    (head, String::from_utf8(body).unwrap())
}

/// Whether the server closes `conn`: it ends within a few seconds, with
/// nothing more.
fn closed(conn: &mut TcpStream) -> bool {
    conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut rest = Vec::new();
    conn.read_to_end(&mut rest).is_ok() && rest.is_empty()
}

const HEAD: &str = "PUT /files/a HTTP/1.1\r\nHost: x\r\nAuthorization: t\r\n";

/// Four connections to the server at `port`: a body with its length and
/// one in chunks, each read to its end and followed by a second request on
/// the same connection; a body refused, and one the handler stopped
/// reading, each closing its connection.
pub fn exercise(port: u16) {
    let body = body();
    let took = format!("took 4500 sum {}\n", sum(&body));
    let pieces: Vec<Vec<u8>> = body.chunks(1500).map(<[u8]>::to_vec).collect();
    // (The bodies not read to their end are others: see the recording's
    // test.)
    let other: Vec<Vec<u8>> = vec![vec![b'z'; 1500]; 3];
    let next = b"GET /next HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".to_vec();
    let connect = || {
        let c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        c
    };

    // 1. A body with its length, read to its end: the connection goes on.
    //    It is sent when the server says so.
    let mut conn = connect();
    let head = format!("{HEAD}Expect: 100-continue\r\nContent-Length: 4500\r\n\r\n");
    conn.write_all(head.as_bytes()).unwrap();
    let mut told = [0u8; 25];
    conn.read_exact(&mut told).unwrap();
    assert_eq!(&told, b"HTTP/1.1 100 Continue\r\n\r\n");
    send(&mut conn, &pieces);
    let (head, text) = response(&mut conn);
    assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
    assert_eq!(text, took);
    assert!(!head.to_lowercase().contains("connection: close"), "{head}");
    send(&mut conn, std::slice::from_ref(&next));
    let (head, text) = response(&mut conn);
    assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
    assert_eq!(text, "whole GET 0\n");
    assert!(closed(&mut conn));

    // 2. The same in chunks.
    let mut conn = connect();
    let head = format!("{HEAD}Transfer-Encoding: chunked\r\n\r\n").into_bytes();
    send(&mut conn, &[vec![head], chunked(&body)].concat());
    let (head, text) = response(&mut conn);
    assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
    assert_eq!(text, took);
    assert!(!head.to_lowercase().contains("connection: close"), "{head}");
    send(&mut conn, std::slice::from_ref(&next));
    let (_, text) = response(&mut conn);
    assert_eq!(text, "whole GET 0\n");
    assert!(closed(&mut conn));

    // 3. A body refused: what follows cannot be told from it.
    let mut conn = connect();
    let head = b"PUT /files/a HTTP/1.1\r\nHost: x\r\nContent-Length: 4500\r\n\r\n".to_vec();
    send(&mut conn, &[vec![head], other.clone()].concat());
    let (head, text) = response(&mut conn);
    assert!(head.starts_with("HTTP/1.1 401 "), "{head}");
    assert_eq!(text, "no\n");
    assert!(head.to_lowercase().contains("connection: close"), "{head}");
    assert!(closed(&mut conn));

    // 4. A body the handler stopped reading.
    let mut conn = connect();
    let head = format!("{HEAD}Stop: yes\r\nContent-Length: 4500\r\n\r\n").into_bytes();
    send(&mut conn, &[vec![head], other].concat());
    let (head, text) = response(&mut conn);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && text.starts_with("took ") && text != took,
        "{head}{text}"
    );
    assert!(head.to_lowercase().contains("connection: close"), "{head}");
    assert!(closed(&mut conn));
}

/// Starts `cmd`, a server that reports its port on stderr, runs
/// [`exercise`] against it, and waits for it to stop: it must say
/// `stopped`.
pub fn serve(mut cmd: Command) {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = Killed(cmd.spawn().unwrap());
    let stderr = child.0.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut all = String::new();
        for line in std::io::BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if let Some(rest) = line.strip_prefix("listening on ") {
                let port: u16 = rest
                    .split(" (")
                    .next()
                    .unwrap()
                    .rsplit(':')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                let _ = tx.send(port);
            }
            all.push_str(&line);
            all.push('\n');
        }
        all
    });
    let port = rx
        .recv_timeout(Duration::from_secs(120))
        .expect("the server's port");
    exercise(port);
    let mut out = String::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    let status = child.0.wait().unwrap();
    let err = reader.join().unwrap();
    assert!(status.success() && out == "stopped\n", "{out}{err}");
}

/// A process killed when dropped, so a failed test leaves no server.
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}
