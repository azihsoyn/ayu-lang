// Connections and servers.
mod common;
use common::*;

#[test]
fn cancel_interrupts_accept() {
    let out = run(&wasm(CANCEL_NET), "accepting", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(out, ["cancelled", "promptly", "still open"]);
}

#[test]
fn cancel_interrupts_reads_and_writes() {
    let wasm = wasm(CANCEL_NET);
    let (port, server) = serving(wasm, "reading", vec![0]);
    let connect = || loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(c) => break c,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    // Silent clients, kept open until the server is done.
    let clients = [connect(), connect(), connect()];
    let out = server.join().unwrap().unwrap().1.output;
    drop(clients);
    assert_eq!(
        out,
        [
            "cancelled",
            "read promptly",
            "cancelled",
            "read_bytes promptly",
            "cancelled",
            "write promptly"
        ]
    );
}

#[test]
fn echo_server_handles_clients_concurrently() {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    let wasm = wasm(&std::fs::read_to_string("examples/echo.ayu").unwrap());
    let (port, server) = serving(wasm, "serve", vec![0, 3]);
    let connect = || TcpStream::connect(("127.0.0.1", port)).unwrap();
    // Three clients at once: each is served by its own task, so the first
    // one staying open does not block the others.
    let mut clients: Vec<TcpStream> = (0..3).map(|_| connect()).collect();
    for (i, c) in clients.iter_mut().enumerate().rev() {
        c.write_all(format!("hello {i}").as_bytes()).unwrap();
        let mut buf = [0; 64];
        let n = c.read(&mut buf).unwrap();
        assert_eq!(
            std::str::from_utf8(&buf[..n]).unwrap(),
            format!("echo: hello {i}")
        );
    }
    drop(clients);
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(3));
}

/// `peer_address(conn)` is the other end of the connection as the socket
/// has it: the client's IP and port, the port the client was given; and
/// `None` once the connection is closed.
#[test]
fn a_connection_knows_its_peer() {
    use std::net::TcpStream;
    let src = r#"
pub fn serve(port: Int) -> Result[Int, String] with Net {
  let l = listen(port)?
  let conn = l.accept()?
  let got = match peer_address(conn) {
    Some((ip, p)) => if ip == "127.0.0.1" { p } else { -1 }
    None => -2
  }
  conn.close()
  l.close()
  Ok(if peer_address(conn).is_none() { got } else { -3 })
}

pub fn main_serve(port: Int) -> Int with Net = serve(port).unwrap_or(-4)
"#;
    let (port, server) = serving(wasm(src), "main_serve", vec![0]);
    let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mine = client.local_addr().unwrap().port();
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(i64::from(mine)));
}

/// `conn.set_deadline(Duration.ms(ms))`: a read that waits past the deadline fails, a
/// later one at once, and clearing it waits again.
#[test]
fn a_read_past_its_deadline_fails() {
    use std::io::Write;
    let src = r#"
pub fn serve(port: Int) -> Result[Int, String] with Net, Clock {
  let l = listen(port)?
  let conn = l.accept()?
  // Before the deadline is set, which counts from then: a pause between
  // the two would make the wait look shorter than it is.
  let start = Instant.now()
  conn.set_deadline(Duration.ms(100))
  let first = match conn.read() { Ok(_) => 0, Err(why) => if why == "read: the connection's deadline passed" { 1 } else { 0 } }
  let waited = start.elapsed().as_ms()
  let second = match conn.read() { Ok(_) => 0, Err(_) => 10 }
  conn.set_deadline(Duration.ms(0))
  let third = match conn.read() { Ok(text) => if text == "late" { 100 } else { 0 }, Err(_) => 0 }
  conn.close()
  l.close()
  Ok(if waited >= 90 && waited < 2000 { first + second + third } else { -waited })
}

pub fn main_serve(port: Int) -> Int with Net, Clock = serve(port).unwrap_or(-1)
"#;
    let wasm = wasm(src);
    let (port, server) = serving(wasm, "main_serve", vec![0]);
    let mut client = loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(c) => break c,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    // Silent past the deadline, then sends once it is cleared.
    std::thread::sleep(std::time::Duration::from_millis(400));
    client.write_all(b"late").unwrap();
    // If the deadline never fired, the first read took "late" and the second
    // waits for more: closing the client ends it, so the test fails instead
    // of hanging.
    let started = std::time::Instant::now();
    while !server.is_finished() && started.elapsed() < std::time::Duration::from_secs(30) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let hung = !server.is_finished();
    let _ = client.shutdown(std::net::Shutdown::Both);
    let (result, _) = server.join().unwrap().unwrap();
    assert!(!hung, "the server was still reading after 30 s: {result:?}");
    assert_eq!(result, Some(111));
}

#[test]
fn net_errors() {
    let err = compile_err("fn f() { let l = listen(0) }");
    assert!(
        err.contains("needs capability Net") || err.contains("Net"),
        "{err}"
    );
    let err = compile_err("fn f(c: Conn) with Net { c.send(1) }");
    assert!(
        err.contains("type Conn has no method 'send'; it has read(), write(text), read_bytes(), write_bytes(bytes), set_deadline(d) and close()"),
        "{err}"
    );
    let err = compile_err("fn f(c: Conn) with Net { accept(c) }");
    assert!(err.contains("unknown function 'accept'"), "{err}");
    let err = compile_err("struct Conn { x: Int }");
    assert!(err.contains("type 'Conn' is built in"), "{err}");
    // Failures are values: a port in use, a closed connection.
    let src = r#"
fn show(r: Result[Listener, String]) -> String = match r {
  Ok(_) => "ok"
  Err(e) => e
}
pub fn main() with Net, Stdio {
  match listen(0) {
    Ok(a) => {
      print(show(listen(a.port())))
      print(show(listen(-1)))
      a.close()
      match a.accept() {
        Ok(_) => print("accepted?")
        Err(e) => print(e)
      }
    }
    Err(e) => print(e)
  }
}
"#;
    let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out.len(), 3, "{out:?}");
    assert!(out[0].starts_with("listen on 127.0.0.1:"), "{out:?}");
    assert!(out[0].contains("in use"), "{out:?}");
    assert_eq!(out[1], "bad port -1");
    assert_eq!(out[2], "use of a closed listener");
    let err = compile_err("fn f() -> Listener with Net { listen(0) }");
    assert!(err.contains("found Result[Listener, String]"), "{err}");
}

#[test]
fn connections_carry_bytes_and_whole_characters() {
    use std::io::{Read, Write};
    let src = r#"
fn echo(l: Listener) -> Result[String, String] with Net {
  let c = l.accept()?
  // Bytes as they come, written back reversed.
  let b = c.read_bytes()?
  var out = Bytes.new()
  var i = b.len()
  while i > 0 {
    i = i - 1
    out = out.push(b.at(i))
  }
  c.write_bytes(out)?
  // Text never ends inside a character: "é" arrives in two pieces.
  let first = c.read()?
  let second = c.read()?
  c.write("${first.len()} ${second.len()}")?
  // Bytes that are not UTF-8 are an error for `read`, and are left for
  // `read_bytes`.
  let bad = match c.read() {
    Ok(t) => "read ${t.len()}",
    Err(e) => e,
  }
  let rest = c.read_bytes()?
  c.write("${bad}|${rest.len()}")?
  c.close()
  Ok("done")
}
pub fn serve(port: Int) -> Int with Net {
  match listen_on("127.0.0.1", port) {
    Ok(l) => match echo(l) {
      Ok(_) => 1,
      Err(_) => -1,
    },
    Err(_) => -2,
  }
}
"#;
    let wasm = wasm(src);
    let (port, server) = serving(wasm, "serve", vec![0]);
    let mut c = loop {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(c) => break c,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    let pause = || std::thread::sleep(std::time::Duration::from_millis(100));
    let mut got = vec![0; 64];
    c.write_all(&[0, 255, 7]).unwrap();
    let n = c.read(&mut got).unwrap();
    assert_eq!(&got[..n], &[7, 255, 0]);
    let e = "aé".as_bytes();
    c.write_all(&e[..2]).unwrap();
    pause();
    c.write_all(&e[2..]).unwrap();
    let n = c.read(&mut got).unwrap();
    assert_eq!(std::str::from_utf8(&got[..n]).unwrap(), "1 2");
    c.write_all(&[0xff, 0xfe]).unwrap();
    pause();
    c.write_all(&[1, 2, 3]).unwrap();
    let mut text = String::new();
    c.read_to_string(&mut text).unwrap();
    assert_eq!(
        text,
        "read: the connection sent bytes that are not UTF-8 text; use read_bytes()|5"
    );
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(1));
}

#[test]
fn http_example_serves_requests() {
    use std::io::{Read, Write};
    let wasm = wasm(&std::fs::read_to_string("examples/http.ayu").unwrap());
    let requests = [
        (
            "GET /square/12 HTTP/1.1\r\nHost: x\r\n\r\n",
            "200 OK",
            "144\n",
        ),
        (
            "GET / HTTP/1.1\r\nHost: x\r\n\r\n",
            "200 OK",
            "hello from Ayu\n",
        ),
        (
            "GET /nope HTTP/1.1\r\nHost: x\r\n\r\n",
            "404 Not Found",
            "not found: /nope\n",
        ),
        (
            "DELETE / HTTP/1.1\r\nHost: x\r\n\r\n",
            "405 Method Not Allowed",
            "method DELETE not allowed\n",
        ),
        ("nonsense\r\n\r\n", "400 Bad Request", "bad request\n"),
    ];
    let n = requests.len() as i64;
    let (port, server) = serving(wasm, "serve", vec![0, n]);
    let clients: Vec<_> = requests
        .into_iter()
        .map(|(req, status, body)| {
            std::thread::spawn(move || {
                let mut c = loop {
                    match std::net::TcpStream::connect(("127.0.0.1", port)) {
                        Ok(c) => break c,
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    }
                };
                // The head arrives in two pieces, as it may over a network.
                let (a, b) = req.split_at(req.len() / 2);
                c.write_all(a.as_bytes()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                c.write_all(b.as_bytes()).unwrap();
                let mut reply = String::new();
                c.read_to_string(&mut reply).unwrap();
                assert!(
                    reply.starts_with(&format!("HTTP/1.1 {status}\r\n")),
                    "{reply}"
                );
                assert!(
                    reply.contains(&format!("Content-Length: {}\r\n", body.len())),
                    "{reply}"
                );
                assert!(reply.ends_with(&format!("\r\n\r\n{body}")), "{reply}");
            })
        })
        .collect();
    for c in clients {
        c.join().unwrap();
    }
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(n));
}

/// `std/http` over real connections: `examples/server.ayu`.
#[test]
fn http_package_serves_requests() {
    use std::io::{Read, Write};
    let wasm = wasm(&std::fs::read_to_string("examples/server.ayu").unwrap());
    let big = "a".repeat(200_000);
    let requests: Vec<(String, &str, String)> = vec![
        (
            "GET /square/12 HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "200 OK",
            "144\n".into(),
        ),
        (
            "GET /greet?name=a%20b HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "200 OK",
            "hello, a b\n".into(),
        ),
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\ncontent-length: 22\r\n\r\n{\"numbers\": [1, 2, 3]}"
                .into(),
            "200 OK",
            "{\"count\":3,\"total\":6}".into(),
        ),
        // A body that comes in many pieces, and is not JSON.
        (
            format!(
                "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{big}",
                big.len()
            ),
            "422 Unprocessable Content",
            "1:1: expected a value\n".into(),
        ),
        // A handler that fails (a contract) is a 500, and the rest are served.
        (
            "GET /percent/1/0 HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "500 Internal Server Error",
            "internal server error\n".into(),
        ),
        (
            "DELETE /sum HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "405 Method Not Allowed",
            "method not allowed\n".into(),
        ),
        (
            "GET /nope HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "404 Not Found",
            "not found\n".into(),
        ),
        (
            "nonsense\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: the first line is not `METHOD /path HTTP/1.1`\n".into(),
        ),
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length: 99999999999999999999\r\n\r\n".into(),
            "413 Content Too Large",
            "the request's body is too large\n".into(),
        ),
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n".into(),
            "411 Length Required",
            "a request's body needs a Content-Length\n".into(),
        ),
        (
            format!(
                "GET / HTTP/1.1\r\nHost: x\r\nX: {}\r\n\r\n",
                "h".repeat(20_000)
            ),
            "431 Request Header Fields Too Large",
            "the request's head is too large\n".into(),
        ),
        // What makes a proxy and the server behind it read one stream of
        // bytes as different requests (request smuggling): each is refused,
        // and the connection is closed. Two lengths.
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\nContent-Length: 22\r\n\r\n{\"numbers\": [1, 2, 3]}".into(),
            "400 Bad Request",
            "bad request: more than one Content-Length\n".into(),
        ),
        // A length and a transfer encoding.
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n".into(),
            "411 Length Required",
            "a request's body needs a Content-Length\n".into(),
        ),
        // A header that one reader sees and another does not: after a line
        // break that is not CR LF, after a space before its colon, on a
        // line that goes on from the one before.
        (
            "GET / HTTP/1.1\r\nHost: x\r\nX: a\nTransfer-Encoding: chunked\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: a control character in the head\n".into(),
        ),
        (
            "POST /sum HTTP/1.1\r\nHost: x\r\nContent-Length : 22\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: a header's name is not a word\n".into(),
        ),
        (
            "GET / HTTP/1.1\r\nHost: x\r\nX: a\r\n Content-Length: 5\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: a header's name is not a word\n".into(),
        ),
        (
            "GET /a\0b HTTP/1.1\r\nHost: x\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: a control character in the head\n".into(),
        ),
        // No host, and two: what routes by the first and what routes by
        // the last would disagree. (HTTP/1.0 has none to give.)
        (
            "GET /square/12 HTTP/1.1\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: no Host\n".into(),
        ),
        (
            "GET /square/12 HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n".into(),
            "400 Bad Request",
            "bad request: more than one Host\n".into(),
        ),
        (
            "GET /square/12 HTTP/1.0\r\n\r\n".into(),
            "200 OK",
            "144\n".into(),
        ),
    ];
    // One more, whose body is not text: every byte there is, many times over.
    // It asks for the connection to be closed after it, so that its response
    // is the same whether or not the others came first (a server that is
    // stopping closes after each response).
    let n = requests.len() as i64 + 1;
    let (port, server) = serving(wasm, "serve", vec![0, n]);
    let binary = std::thread::spawn(move || {
        let body: Vec<u8> = (0..10_000u32).map(|i| (i % 256) as u8).collect();
        let mut req = format!(
            "POST /echo HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        req.extend_from_slice(&body);
        let mut c = loop {
            match std::net::TcpStream::connect(("127.0.0.1", port)) {
                Ok(c) => break c,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
            }
        };
        // Cut in the middle of the body, at a byte that is no character's end.
        let (a, b) = req.split_at(req.len() - 4_999);
        c.write_all(a).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        c.write_all(b).unwrap();
        let mut reply = Vec::new();
        c.read_to_end(&mut reply).unwrap();
        let head = b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nX-Content-Type-Options: nosniff\r\nContent-Length: 10000\r\nConnection: close\r\n\r\n";
        assert!(
            reply.starts_with(head),
            "{}",
            String::from_utf8_lossy(&reply[..reply.len().min(200)])
        );
        assert!(
            reply[head.len()..] == body[..],
            "the body came back changed"
        );
    });
    let clients: Vec<_> = requests
        .into_iter()
        .map(|(req, status, body)| {
            std::thread::spawn(move || {
                let mut c = loop {
                    match std::net::TcpStream::connect(("127.0.0.1", port)) {
                        Ok(c) => break c,
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    }
                };
                // The request arrives in two pieces, as it may over a network.
                let (a, b) = req.split_at(req.len() / 2);
                c.write_all(a.as_bytes()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                // (A server that has answered already may have closed.)
                let _ = c.write_all(b.as_bytes());
                let mut reply = String::new();
                c.read_to_string(&mut reply).unwrap();
                assert!(
                    reply.starts_with(&format!("HTTP/1.1 {status}\r\n")),
                    "{reply}"
                );
                assert!(
                    reply.contains(&format!("Content-Length: {}\r\n", body.len())),
                    "{reply}"
                );
                assert!(reply.ends_with(&format!("\r\n\r\n{body}")), "{reply}");
            })
        })
        .collect();
    for c in clients {
        c.join().unwrap();
    }
    binary.join().unwrap();
    let (result, _) = server.join().unwrap().unwrap();
    assert_eq!(result, Some(0));
}

// An error message from the host reaches the program whole, however long:
// a host name of 700 bytes is in it, where it was once cut at 512 bytes.
#[test]
fn a_long_net_error_is_whole() {
    let out = printed(
        r#"
pub fn main() with Stdio, Net {
  var host = "h"
  var i = 0
  while i < 700 {
    host = host + "é"
    i = i + 1
  }
  match listen_on(host, 0) {
    Ok(_) => print("listening")
    Err(e) => print("${e.len() > 1400} ${e.contains(host)}")
  }
}
"#,
    );
    let out: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["true true"]);
}

#[test]
fn replays_answer_net_calls_from_the_recording() {
    use std::io::{BufRead, Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-replay-net-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("echo.ayu");
    std::fs::write(
        &program,
        r#"
fn serve(c: Conn) with Net, Stdio, Spawn {
  match c.read() {
    Ok(text) => {
      print("got ${text}")
      let _ = c.write("echo ${text}")
    }
    Err(e) => print(e)
  }
  c.close()
}

pub fn main() with Net, Stdio, Spawn {
  match listen(0) {
    Ok(l) => {
      print(l.port())
      var i = 0
      while i < 3 {
        match l.accept() {
          Ok(c) => { let _ = spawn serve(c) }
          Err(e) => print(e)
        }
        i = i + 1
      }
    }
    Err(e) => print(e)
  }
}
"#,
    )
    .unwrap();
    let rec = dir.join("echo.ayurec");
    // The program listens on a port the system picks, and prints it.
    let mut child = Spawned::new(
        ayu_run(&program)
            .arg(format!("--record={}", rec.display()))
            .env("AYU_NO_CACHE", "1"),
    );
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut port = String::new();
    stdout.read_line(&mut port).unwrap();
    let port: u16 = port.trim().parse().unwrap();
    for word in ["one", "two", "three"] {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(word.as_bytes()).unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).unwrap();
        assert_eq!(reply, format!("echo {word}"));
    }
    let status = child.wait().unwrap();
    assert!(status.success());
    let mut recorded = port.to_string() + "\n";
    stdout.read_to_string(&mut recorded).unwrap();
    // The replay listens on nothing and reads what the clients sent then.
    let (ok, replayed, err) = ayu_cli(&["replay", rec.to_str().unwrap()]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(replayed, recorded);
    for word in ["got one", "got two", "got three"] {
        assert!(replayed.contains(word), "{replayed}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server does not wait for ever: a head or a body that comes too slowly is
/// answered 408, and a request that comes in pieces within the time is served.
#[test]
fn a_server_gives_up_on_a_slow_request() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-slow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        "import \"std/http\"\n\
         fn app(req: http.Request) -> http.Response = http.text(200, \"got ${req.body.len()}\\n\")\n\
         pub fn main() with Net, Spawn, Stdio {\n  match http.server().on(\"127.0.0.1\", port: 0).head_timeout(Duration.s(1)).body_timeout(Duration.s(1)).stop_after(3).run(app) {\n    Ok(_) => print(\"stopped\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    // What the server answers to a request sent in two pieces, the second
    // (if any) a little later.
    let talk = |first: &str, later: Option<&str>| {
        let mut conn = connect(port);
        conn.write_all(first.as_bytes()).unwrap();
        if let Some(rest) = later {
            std::thread::sleep(std::time::Duration::from_millis(50));
            conn.write_all(rest.as_bytes()).unwrap();
        }
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        response
    };
    let slow_head = talk("GET / HTTP/1.1\r\nHost", None);
    assert!(
        slow_head.starts_with("HTTP/1.1 408 Request Timeout\r\n")
            && slow_head.ends_with("the request's head took too long\n"),
        "{slow_head}"
    );
    let slow_body = talk(
        "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nabc",
        None,
    );
    assert!(
        slow_body.starts_with("HTTP/1.1 408 ")
            && slow_body.ends_with("the request's body took too long\n"),
        "{slow_body}"
    );
    let in_pieces = talk(
        "POST / HTTP/1.1\r\nHost: x\r\nContent-Le",
        Some("ngth: 3\r\n\r\nabc"),
    );
    assert!(
        in_pieces.starts_with("HTTP/1.1 200 OK\r\n") && in_pieces.ends_with("got 3\n"),
        "{in_pieces}"
    );
    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("stopped"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server has no more connections at one time than it was told: one more
/// is answered 503, and a place is free again once a connection is closed.
#[test]
fn a_server_turns_away_connections_beyond_its_limit() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-full-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        "import \"std/http\"\n\
         fn slow(req: http.Request) -> http.Response with Clock {\n  let _ = sleep(Duration.ms(600))\n  http.text(200, \"done\\n\")\n}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {\n  match http.server().on(\"127.0.0.1\", port: 0).max_connections(1).stop_after(3).run(slow) {\n    Ok(_) => print(\"stopped\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    let ask = || {
        let mut conn = connect(port);
        conn.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
        conn
    };
    let answer = |mut conn: std::net::TcpStream| {
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        response
    };
    // The first is still being answered when the second comes.
    let first = ask();
    std::thread::sleep(std::time::Duration::from_millis(150));
    let second = answer(ask());
    assert!(
        second.starts_with("HTTP/1.1 503 Service Unavailable\r\n")
            && second.contains("Retry-After: 1\r\n")
            && second.ends_with("the server has too many connections\n"),
        "{second}"
    );
    let first = answer(first);
    assert!(first.starts_with("HTTP/1.1 200 OK\r\n"), "{first}");
    // Its place is free once it is closed.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let third = answer(ask());
    assert!(third.starts_with("HTTP/1.1 200 OK\r\n"), "{third}");
    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("stopped"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A connection carries its requests one after another, those sent ahead of
/// their responses too, and is closed when asked, and when it is idle.
#[test]
fn a_connection_carries_more_than_one_request() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-keep-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        "import \"std/http\"\n\
         fn app(req: http.Request) -> http.Response = http.text(200, \"${req.method} ${req.path} ${req.body.len()}\\n\")\n\
         pub fn main() with Net, Spawn, Stdio {\n  match http.server().on(\"127.0.0.1\", port: 0).idle_timeout(Duration.s(3)).stop_after(5).run(app) {\n    Ok(_) => print(\"stopped\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    // What comes back for requests sent in pieces, each after a wait, up to
    // the connection's close; and how long that took.
    let talk = |pieces: &[(u64, &str)]| {
        let mut conn = connect(port);
        let start = std::time::Instant::now();
        for (wait, piece) in pieces {
            std::thread::sleep(std::time::Duration::from_millis(*wait));
            conn.write_all(piece.as_bytes()).unwrap();
        }
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        (response, start.elapsed().as_millis())
    };
    let bodies = |response: &str| -> Vec<String> {
        response
            .lines()
            .filter(|l| l.contains(" /"))
            .map(str::to_string)
            .collect()
    };
    // Two requests, the second after the first's response; then nothing, and
    // the server closes the connection once it was idle for its time.
    let (two, took) = talk(&[
        (0, "GET /a HTTP/1.1\r\nHost: x\r\n\r\n"),
        (
            150,
            "POST /b HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabc",
        ),
    ]);
    assert_eq!(bodies(&two), ["GET /a 0", "POST /b 3"], "{two}");
    assert!(!two.contains("Connection: close"), "{two}");
    assert!((3000..15000).contains(&took), "closed after {took}ms");
    // Three sent at once: answered in order, and closed when the last asks.
    let (piped, took) = talk(&[(
        0,
        "POST /a HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\nhiGET /b HTTP/1.1\r\nHost: x\r\n\r\nGET /c HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )]);
    assert_eq!(
        bodies(&piped),
        ["POST /a 2", "GET /b 0", "GET /c 0"],
        "{piped}"
    );
    assert_eq!(piped.matches("Connection: close").count(), 1, "{piped}");
    assert!(took < 2500, "closed after {took}ms");
    // A HEAD is answered with the head alone, and the connection goes on.
    let (head, _) = talk(&[(
        0,
        "HEAD /a HTTP/1.1\r\nHost: x\r\n\r\nGET /b HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )]);
    assert!(
        head.contains("Content-Length: 10\r\n\r\nHTTP/1.1 200 OK\r\n")
            && head.ends_with("GET /b 0\n"),
        "{head}"
    );
    // What is refused ends the connection: the request after it is not read.
    let (refused, _) = talk(&[
        (0, "GET /a HTTP/1.1\r\nHost: x\r\n\r\n"),
        (100, "nonsense\r\n\r\nGET /b HTTP/1.1\r\nHost: x\r\n\r\n"),
    ]);
    assert!(
        refused.contains("GET /a 0") && !refused.contains("GET /b 0"),
        "{refused}"
    );
    assert!(refused.contains("HTTP/1.1 400 Bad Request"), "{refused}");
    // HTTP/1.0 is one request to a connection. (It is the last the server
    // takes: a server that is stopping closes after each response.)
    let (old, took) = talk(&[(0, "GET /a HTTP/1.0\r\n\r\n")]);
    assert!(
        old.contains("Connection: close") && took < 2500,
        "{old} {took}ms"
    );
    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("stopped"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// SIGTERM closes a server's listener: `http.serve` returns `Ok` once the
/// request in flight is answered, and the process exits normally. Without a
/// listener (a CLI), a signal ends the run at once with the shell's status.
#[cfg(unix)]
#[test]
fn a_signal_shuts_a_server_down_gracefully() {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("ayu-shutdown-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        "import \"std/http\"\n\
         fn slow(req: http.Request) -> http.Response with Clock, Stdio {\n  print(\"handling\")\n  let _ = sleep(Duration.ms(1000))\n  http.text(200, \"done\\n\")\n}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {\n  match http.serve(0, slow) {\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    // Waits until the handler has the request (it prints "handling"): a
    // signal sent before the server accepts the connection would close the
    // listener with the connection still in its queue. Returns the reader,
    // for the rest of stdout.
    let handling = |child: &mut std::process::Child| {
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        std::io::BufRead::read_line(&mut out, &mut line).unwrap();
        assert_eq!(line, "handling\n");
        out
    };
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    let kill = |signal: &str, pid: u32| {
        Command::new("kill")
            .args([signal, &pid.to_string()])
            .status()
            .unwrap();
    };
    let mut conn = connect(port);
    conn.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut stdout = handling(&mut child);
    kill("-TERM", child.id());
    let mut response = String::new();
    conn.read_to_string(&mut response).unwrap();
    assert!(response.ends_with("done\n"), "{response}");
    let stdout = {
        let mut rest = String::new();
        stdout.read_to_string(&mut rest).unwrap();
        rest
    };
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("stopped cleanly"), "{stdout}{stderr}");
    assert!(stderr.contains("SIGTERM: stopping"), "{stderr}");

    // A request that does not finish within the grace period is cancelled:
    // its wait gives `Err("cancelled")`, and the server still stops cleanly.
    let stuck = dir.join("stuck.ayu");
    std::fs::write(
        &stuck,
        "import \"std/http\"\n\
         fn stuck(req: http.Request) -> http.Response with Clock, Stdio {\n  print(\"handling\")\n  match sleep(Duration.ms(60000)) {\n    Ok(_) => http.text(200, \"done\\n\")\n    Err(why) => http.text(503, \"${why}\\n\")\n  }\n}\n\
         pub fn main() with Net, Spawn, Clock, Stdio {\n  match http.serve(0, stuck) {\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n",
    )
    .unwrap();
    // Its handler waits a minute whatever the signal: if the test fails
    // before the server stops, dropping `child` kills it.
    let mut child = Spawned::new(ayu_run(&stuck).env("AYU_GRACE_MS", "500"));
    let port = child.port();
    let mut conn = connect(port);
    conn.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut stdout = handling(&mut child);
    let signalled = std::time::Instant::now();
    kill("-TERM", child.id());
    let mut response = String::new();
    conn.read_to_string(&mut response).unwrap();
    let took = signalled.elapsed();
    assert!(response.starts_with("HTTP/1.1 503"), "{response}");
    assert!(
        took >= std::time::Duration::from_millis(450) && took < std::time::Duration::from_secs(20),
        "{took:?}"
    );
    let stdout = {
        let mut rest = String::new();
        stdout.read_to_string(&mut rest).unwrap();
        rest
    };
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("stopped cleanly"), "{stdout}{stderr}");
    assert!(stderr.contains("the grace period is over"), "{stderr}");

    let cli = dir.join("cli.ayu");
    std::fs::write(
        &cli,
        "pub fn main() with Clock, Stdio {\n  print(\"started\")\n  let _ = sleep(Duration.ms(30000))\n}\n",
    )
    .unwrap();
    let mut child = Spawned::new(ayu_run(&cli).stderr(Stdio::inherit()));
    let mut first = [0u8; 7];
    child
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut first)
        .unwrap();
    kill("-INT", child.id());
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(130));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The admin port (SPEC §12.9): `/livez` and `/readyz` from the host, and a
/// SIGTERM that turns readiness off at once, keeps accepting for the drain,
/// then closes the listeners and ends cleanly.
#[test]
fn probes_and_the_drain_on_the_admin_port() {
    let dir = std::env::temp_dir().join(format!("ayu-probes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(&server, hello_server()).unwrap();
    let (mut child, port) = start_server(
        &server,
        &[("AYU_ADMIN_PORT", "0"), ("AYU_DRAIN_MS", "3000")],
    );
    let admin = child.admin_port();
    assert_eq!(http_get(admin, "/livez"), Some((200, "ok\n".into())));
    assert_eq!(http_get(admin, "/readyz"), Some((200, "ok\n".into())));
    assert_eq!(
        http_get(admin, "/readyz?verbose"),
        Some((200, "ok\n".into()))
    );
    assert_eq!(http_get(admin, "/").map(|r| r.0), Some(404));
    assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));

    let signalled = std::time::Instant::now();
    std::process::Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    // Not ready at once; the program's port still accepts during the drain.
    let deadline = signalled + std::time::Duration::from_millis(500);
    let readyz = loop {
        let r = http_get(admin, "/readyz");
        if r.as_ref().is_some_and(|r| r.0 == 503) || std::time::Instant::now() > deadline {
            break r;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(
        readyz,
        Some((503, "not ready: shutting down (SIGTERM)\n".into()))
    );
    assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));
    assert_eq!(http_get(admin, "/livez").map(|r| r.0), Some(200));
    assert!(signalled.elapsed() < std::time::Duration::from_millis(2500));
    let out = child.wait_with_output().unwrap();
    let took = signalled.elapsed();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("stopped cleanly"), "{stdout}{stderr}");
    assert!(
        took >= std::time::Duration::from_millis(2950),
        "{took:?}: {stderr}"
    );
    assert!(
        stderr.contains("the listeners close after 3000 ms (AYU_DRAIN_MS)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("SIGTERM: the drain is over: closing the listeners"),
        "{stderr}"
    );
    // The program's port is closed once the drain is over.
    assert_eq!(http_get(port, "/"), None);

    // No admin port: no admin server, and the listeners close at once.
    let (child, _) = start_server(&server, &[]);
    assert_eq!(http_get(admin, "/livez"), None);
    std::process::Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(
        stderr.contains("SIGTERM: stopping: closing the listeners"),
        "{stderr}"
    );
    assert!(!stderr.contains("drain"), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `@health(ready)` gives `/readyz` the program's own check (SPEC §12.9):
/// `Ok` is ready, `Err` says why not, a check that fails or hangs is not
/// ready (within `AYU_READY_TIMEOUT_MS`), and `--record` leaves it out.
/// On greent (the default) and on OS threads.
#[test]
fn a_readiness_check_decides_readyz() {
    for runtime in ["greent", "threads"] {
        readiness_check_decides_readyz(runtime);
    }
}

/// A route given to `run_streaming` takes its body not read yet, as a
/// linear `http.Incoming` that the handler folds over or refuses (SPEC
/// §13.6): a body larger than an ordinary request may be, one sent in
/// chunks, `Expect: 100-continue`, the limit and the time said at the fold,
/// and what other servers' bugs are made of (a length and a coding, a
/// chunk's size that is not hex digits alone).
#[test]
fn a_server_reads_a_body_in_pieces() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-streamed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        r#"import "std/http"
import "std/csv"

fn app(req: http.Request) -> http.Response = http.text(200, "whole ${req.body.len()}\n")

struct Count {
  reader: csv.Reader
  rows: Int
  bytes: Int
  bad: Bool
}

fn import_csv(req: http.Request, body: http.Incoming) -> http.Response with Net {
  if req.header("Authorization").is_none() {
    return body.refuse(http.text(401, "no\n"))
  }
  let read = body.fold(Count { reader: csv.reader(), rows: 0, bytes: 0, bad: false }, fn(c: Count, piece: Bytes) -> Step[Count] {
    match c.reader.feed(piece) {
      Ok(fed) => Continue(Count { reader: fed.0, rows: c.rows + fed.1.len(), bytes: c.bytes + piece.len(), bad: false })
      Err(_) => Stop(Count { reader: c.reader, rows: c.rows, bytes: c.bytes, bad: true })
    }
  }, limit: 4000000, within: Duration.ms(1500))
  match read {
    Ok(c) => if c.bad { http.text(422, "not CSV\n") } else { http.text(200, "rows ${c.rows} bytes ${c.bytes} for ${req.route(["POST /imports/:name"]).param("name")}\n") }
    Err(why) => why.response()
  }
}

pub fn main() with Net, Spawn, Stdio {
  match http.server().on("127.0.0.1", port: 0).stop_after(16).run_streaming(app, ["POST /imports/:name"], import_csv) {
    Ok(_) => print("stopped")
    Err(e) => print("error: " + e)
  }
}
"#,
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    // What the server answers to these pieces, each sent a little after the
    // one before; then the sending side is closed if `end` says so.
    let talk = |pieces: &[&[u8]], end: bool| {
        let mut conn = connect(port);
        for (i, piece) in pieces.iter().enumerate() {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            // (The server may have answered and closed: a refused body.)
            let _ = conn.write_all(piece);
        }
        if end {
            let _ = conn.shutdown(std::net::Shutdown::Write);
        }
        let mut response = Vec::new();
        let _ = conn.read_to_end(&mut response);
        String::from_utf8_lossy(&response).into_owned()
    };
    // (Each asks for its connection to be closed: one whose body is read to
    // its end goes on otherwise, `tests/server_pieces.rs`.)
    let head = |more: &str| {
        format!(
            "POST /imports/march HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer t\r\nConnection: close\r\n{more}\r\n"
        )
    };
    // 60,000 rows are 2.1 MB: twice what an ordinary request may be.
    let mut rows = String::from("id,name\r\n");
    for i in 0..60000 {
        rows.push_str(&format!("{},\"customer, {:>20}\"\r\n", 100000 + i, i));
    }
    let csv = rows.as_bytes();
    assert!(csv.len() > 2_000_000 && csv.len() < 4_000_000);
    let counted = format!("rows 60001 bytes {} for march\n", csv.len());

    // 1. A body with its length, in two pieces.
    let sized = talk(
        &[
            head(&format!("Content-Length: {}\r\n", csv.len())).as_bytes(),
            &csv[..1000],
            &csv[1000..],
        ],
        false,
    );
    assert!(
        sized.starts_with("HTTP/1.1 200 OK\r\n") && sized.ends_with(&counted),
        "{sized}"
    );
    // The connection ends with it, as asked.
    assert!(
        sized.to_lowercase().contains("connection: close"),
        "{sized}"
    );

    // 2. The same in chunks of odd sizes, cut inside rows and inside a
    //    chunk's own lines, with a trailer.
    let mut chunked = Vec::new();
    let mut at = 0;
    let mut size = 1;
    while at < csv.len() {
        let to = (at + size).min(csv.len());
        chunked.extend_from_slice(format!("{:X}\r\n", to - at).as_bytes());
        chunked.extend_from_slice(&csv[at..to]);
        chunked.extend_from_slice(b"\r\n");
        at = to;
        size = size * 7 % 70001 + 1;
    }
    chunked.extend_from_slice(b"0\r\nChecked: yes\r\n\r\n");
    let mid = chunked.len() / 2 + 1;
    let in_chunks = talk(
        &[
            head("Transfer-Encoding: chunked\r\n").as_bytes(),
            &chunked[..3],
            &chunked[3..mid],
            &chunked[mid..],
        ],
        false,
    );
    assert!(
        in_chunks.starts_with("HTTP/1.1 200 OK\r\n") && in_chunks.ends_with(&counted),
        "{in_chunks}"
    );

    // 3. One who asks first is told to send only when the handler reads.
    {
        let mut conn = connect(port);
        conn.write_all(head("Content-Length: 10\r\nExpect: 100-continue\r\n").as_bytes())
            .unwrap();
        let mut told = [0u8; 25];
        conn.read_exact(&mut told).unwrap();
        assert_eq!(&told, b"HTTP/1.1 100 Continue\r\n\r\n");
        conn.write_all(b"id\r\n1\r\n2\r\n").unwrap();
        let mut response = String::new();
        conn.read_to_string(&mut response).unwrap();
        assert!(
            response.ends_with("rows 3 bytes 10 for march\n"),
            "{response}"
        );
    }
    // 4. And is refused without being told to: none of the body is sent.
    let refused = talk(
        &[b"POST /imports/march HTTP/1.1\r\nHost: x\r\nContent-Length: 300000000\r\nExpect: 100-continue\r\n\r\n"],
        false,
    );
    assert!(
        refused.starts_with("HTTP/1.1 401 ") && !refused.contains("100 Continue"),
        "{refused}"
    );

    // 5. A length over the limit is refused before any of it is read.
    let too_large = talk(&[head("Content-Length: 4000001\r\n").as_bytes()], false);
    assert!(too_large.starts_with("HTTP/1.1 413 "), "{too_large}");
    // 6. And one in chunks when the chunks pass it.
    let big_chunks = talk(
        &[
            head("Transfer-Encoding: chunked\r\n").as_bytes(),
            b"3D0901\r\n",
            &vec![b'a'; 1000],
            b"\r\n3\r\n",
        ],
        false,
    );
    assert!(big_chunks.starts_with("HTTP/1.1 413 "), "{big_chunks}");

    // 7. A body that does not come within its time, and one that ends early.
    let started = std::time::Instant::now();
    let slow = talk(
        &[head("Content-Length: 100\r\n").as_bytes(), b"id\r\n"],
        false,
    );
    assert!(slow.starts_with("HTTP/1.1 408 "), "{slow}");
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(1400),
        "{:?}",
        started.elapsed()
    );
    let cut = talk(
        &[head("Content-Length: 100\r\n").as_bytes(), b"id\r\n"],
        true,
    );
    assert!(
        cut.starts_with("HTTP/1.1 400 ") && cut.contains("closed before the body ended"),
        "{cut}"
    );

    // 8. What readers take differently is refused: a length and a coding, a
    //    coding that is not chunked alone, a chunk's size with more than hex
    //    digits, a chunk without its line end.
    let both = talk(
        &[
            head("Content-Length: 5\r\nTransfer-Encoding: chunked\r\n").as_bytes(),
            b"0\r\n\r\n",
        ],
        false,
    );
    assert!(
        both.starts_with("HTTP/1.1 400 ")
            && both.contains("a Transfer-Encoding and a Content-Length"),
        "{both}"
    );
    let coded = talk(
        &[head("Transfer-Encoding: gzip, chunked\r\n").as_bytes()],
        false,
    );
    assert!(coded.starts_with("HTTP/1.1 501 "), "{coded}");
    for bad in [
        "2;x=1\r\nid\r\n0\r\n\r\n",
        "2 \r\nid\r\n0\r\n\r\n",
        "+2\r\nid\r\n0\r\n\r\n",
        "2\r\nidX\r\n0\r\n\r\n",
    ] {
        let got = talk(
            &[
                head("Transfer-Encoding: chunked\r\n").as_bytes(),
                bad.as_bytes(),
            ],
            false,
        );
        assert!(got.starts_with("HTTP/1.1 400 "), "{bad}: {got}");
    }

    // 9. Every other request is read whole, as before: a body in chunks
    //    there still needs a length.
    let whole = talk(
        &[b"POST /other HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"],
        false,
    );
    assert!(whole.ends_with("whole 3\n"), "{whole}");
    let no_length = talk(
        &[b"POST /other HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"],
        false,
    );
    assert!(no_length.starts_with("HTTP/1.1 411 "), "{no_length}");

    let out = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("stopped"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A streaming route answers in pieces (SPEC §13.6): `Incoming.reply` or
/// `fold_to_reply` gives a linear `http.Outgoing`, and `stream` sends what
/// its function gives, in chunks. A response that cannot be finished
/// (`Fail`), or whose time is over, is cut without the chunk that ends one,
/// so that it is not taken for a whole one; and one who stops reading does
/// not hold the server.
#[test]
fn a_server_answers_in_pieces() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("ayu-outgoing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        r#"import "std/http"
import "std/csv"
import "std/json"

fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

struct Filter derives FromJson {
  pieces: Int
  fail_at: Int
}

// A piece is ten rows.
fn piece(i: Int) -> Bytes {
  var out = Bytes.new()
  for k in 0..10 {
    out = out.concat(csv.record(["${i * 10 + k}", "customer, ${i}"]).to_bytes())
  }
  out
}

fn rows(out: http.Outgoing, pieces: Int, fail_at: Int, wait_ms: Int, within_ms: Int) -> http.Response with Net, Stdio, Clock =
  out.stream(http.empty(200).with_header("Content-Type", "text/csv").with_header("Content-Length", "5"), 0, fn(i: Int) -> http.Piece[Int] with Stdio, Clock {
    let _ = sleep(Duration.ms(wait_ms))
    if i == fail_at {
      print("failed at ${i}")
      http.Fail("the database went away")
    } else if i >= pieces {
      http.End
    } else {
      http.More(piece(i), i + 1)
    }
  }, within: Duration.ms(within_ms))

fn number(text: String) -> Int = match json.parse(text) {
  Ok(json.Int(n)) => n
  _ => 0
}

fn export(req: http.Request, body: http.Incoming) -> http.Response with Net, Stdio, Clock {
  let at = req.route(["GET /export/:pieces", "HEAD /export/:pieces", "GET /slow", "POST /report"])
  if at.pattern == "POST /report" {
    let (read, out) = body.fold_to_reply(Bytes.new(), fn(all: Bytes, part: Bytes) -> Step[Bytes] { Continue(all.concat(part)) }, limit: 1000, within: Duration.s(1))
    let all = match read {
      Ok(all) => all
      Err(why) => return out.send(why.response())
    }
    let filter: Filter = match json.read_bytes(all) {
      Ok(f) => f
      Err(_) => return out.send(http.text(422, "not a filter\n"))
    }
    rows(out, filter.pieces, filter.fail_at, 0, 5000)
  } else if at.pattern == "GET /slow" {
    rows(body.reply(), 20, -1, 100, 350)
  } else {
    rows(body.reply(), number(at.param("pieces")), -1, 0, 5000)
  }
}

pub fn main() with Net, Spawn, Stdio, Clock {
  match http.server().on("127.0.0.1", port: 0).stop_after(9).run_streaming(app, ["GET /export/:pieces", "HEAD /export/:pieces", "GET /slow", "POST /report"], export) {
    Ok(_) => print("stopped")
    Err(e) => print("error: " + e)
  }
}
"#,
    )
    .unwrap();
    let mut child = Spawned::new(&mut ayu_run(&server));
    let port = child.port();
    // (Each asks that the connection end with the response: one whose body
    // was read to its end would go on otherwise, and this reads to the end.)
    let talk = |request: &str| {
        let mut conn = connect(port);
        let request = request.replacen("\r\n", "\r\nConnection: close\r\n", 1);
        conn.write_all(request.as_bytes()).unwrap();
        let mut response = Vec::new();
        let _ = conn.read_to_end(&mut response);
        let text = String::from_utf8_lossy(&response).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        (head.to_string(), body.to_string())
    };
    // What a body in chunks holds, and whether it has the chunk that ends it.
    let unchunked = |body: &str| {
        let mut out = String::new();
        let mut rest = body;
        loop {
            let Some((size, after)) = rest.split_once("\r\n") else {
                return (out, false);
            };
            let Ok(size) = usize::from_str_radix(size, 16) else {
                return (out, false);
            };
            if size == 0 {
                return (out, after == "\r\n");
            }
            if after.len() < size + 2 {
                return (out, false);
            }
            out.push_str(&after[..size]);
            rest = &after[size + 2..];
        }
    };
    let expected = |pieces: usize| {
        let mut rows = String::new();
        for i in 0..pieces * 10 {
            rows.push_str(&format!("{i},\"customer, {}\"\r\n", i / 10));
        }
        rows
    };

    // 1. 3,000 pieces (some 750 KB), whole: in chunks, without a length (the
    //    one the handler wrote is not sent), and the connection ends.
    let (head, body) = talk("GET /export/3000 HTTP/1.1\r\nHost: x\r\n\r\n");
    let lower = head.to_lowercase();
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(
        lower.contains("transfer-encoding: chunked")
            && lower.contains("content-type: text/csv")
            && lower.contains("connection: close")
            && !lower.contains("content-length"),
        "{head}"
    );
    let (rows, whole) = unchunked(&body);
    assert!(
        whole && rows == expected(3000),
        "{} bytes, whole: {whole}",
        rows.len()
    );

    // 2. A body read first, then the response in pieces; and a response
    //    sent whole from the same handler.
    let filter = r#"{"pieces":5,"fail_at":-1}"#;
    let (head, body) = talk(&format!(
        "POST /report HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{filter}",
        filter.len()
    ));
    let (rows, whole) = unchunked(&body);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && whole && rows == expected(5),
        "{head}\n{body}"
    );
    let (head, body) = talk("POST /report HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\n{{{");
    assert!(
        head.starts_with("HTTP/1.1 422 ")
            && head.to_lowercase().contains("content-length: 13")
            && body == "not a filter\n",
        "{head}\n{body}"
    );

    // 3. A response that cannot be finished is cut: what came is three
    //    pieces, and not the chunk that ends a response.
    let filter = r#"{"pieces":10,"fail_at":3}"#;
    let (head, body) = talk(&format!(
        "POST /report HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{filter}",
        filter.len()
    ));
    let (rows, whole) = unchunked(&body);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && !whole && rows == expected(3),
        "{head}\n{body}"
    );
    assert!(!body.contains("database"), "{body}");

    // 4. So is one whose time is over: 100 ms a piece, 350 ms for all.
    let (head, body) = talk("GET /slow HTTP/1.1\r\nHost: x\r\n\r\n");
    let (rows, whole) = unchunked(&body);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && !whole,
        "{head}\n{body}"
    );
    assert!(
        rows.len() < expected(20).len() && expected(20).starts_with(&rows),
        "{body}"
    );

    // 5. A HEAD is answered with the head alone.
    let (head, body) = talk("HEAD /export/5 HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(
        head.starts_with("HTTP/1.1 200 ") && body.is_empty(),
        "{head}\n{body}"
    );

    // 6. HTTP/1.0 has no chunks: the pieces as they are, without a length
    //    or a coding, to where the connection ends (RFC 9112, 6.3).
    let (head, body) = talk("GET /export/5 HTTP/1.0\r\n\r\n");
    let lower = head.to_lowercase();
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}\n{body}");
    assert!(
        !lower.contains("transfer-encoding")
            && !lower.contains("content-length")
            && lower.contains("connection: close")
            && lower.contains("x-content-type-options: nosniff"),
        "{head}"
    );
    assert_eq!(body, expected(5));

    // 7. One who stops reading does not hold the server: the next request
    //    is answered.
    {
        let mut conn = connect(port);
        conn.write_all(b"GET /export/3000 HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut some = [0u8; 1000];
        conn.read_exact(&mut some).unwrap();
    }
    let (head, body) = talk("GET /export/2 HTTP/1.1\r\nHost: x\r\n\r\n");
    let (rows, whole) = unchunked(&body);
    assert!(
        head.starts_with("HTTP/1.1 200 ") && whole && rows == expected(2),
        "{head}\n{body}"
    );

    let out = child.wait_with_output().unwrap();
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(
        printed.contains("stopped") && printed.contains("failed at 3"),
        "{printed}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
