//! `http.server().tls(chain, key)`: std/http's server inside TLS (SPEC
//! §13.6), spoken to by a rustls client and by std/http's own client, each
//! trusting the test's own authority.

mod tls_util;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;
use tls_util::{Ca, literal};

fn dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-e2e-https-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `src` and gives the process and the port it listens on. A thread
/// reads the process's standard error to its end, so a server that writes
/// more (a handshake that failed, say) never finds the pipe closed; one that
/// ends without listening fails the test with what it wrote.
fn serve(src: &str, name: &str) -> (std::process::Child, u16) {
    let file = dir().join(format!("{name}.ayu"));
    std::fs::write(&file, src).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap()])
        .env("AYU_NO_CACHE", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut seen = Vec::new();
        let mut tx = Some(tx);
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if let Some(rest) = line.strip_prefix("listening on 127.0.0.1:")
                && let Some(tx) = tx.take()
            {
                let _ = tx.send(Ok(rest.split(' ').next().unwrap().parse::<u16>().unwrap()));
            } else if tx.is_some() {
                seen.push(line);
            }
        }
        if let Some(tx) = tx {
            let _ = tx.send(Err(seen.join("\n")));
        }
    });
    match rx.recv_timeout(std::time::Duration::from_secs(120)) {
        Ok(Ok(port)) => (child, port),
        Ok(Err(text)) => panic!("{name} ended without listening; it wrote:\n{text}"),
        Err(_) => {
            let _ = child.kill();
            panic!("{name} did not listen within 120 s")
        }
    }
}

fn client(ca: &Ca) -> Arc<rustls::ClientConfig> {
    use rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls::pki_types::CertificateDer::from_pem_slice(ca.pem().as_bytes()).unwrap())
        .unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
}

/// Sends one request inside TLS and reads the response to the end.
fn get(config: Arc<rustls::ClientConfig>, port: u16, path: &str) -> std::io::Result<String> {
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let mut conn = rustls::ClientConnection::new(config, name).unwrap();
    let mut sock = std::net::TcpStream::connect(("127.0.0.1", port))?;
    sock.set_read_timeout(Some(std::time::Duration::from_secs(20)))?;
    let mut tls = rustls::Stream::new(&mut conn, &mut sock);
    write!(
        tls,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )?;
    let mut out = String::new();
    tls.read_to_string(&mut out)?;
    Ok(out)
}

const SERVER: &str = r#"
import "std/http"

fn app(req: http.Request) -> http.Response {
  let at = req.route(["GET /hello"])
  match at.pattern {
    "GET /hello" => http.text(200, "hello over TLS\n")
    _ => at.unmatched()
  }
}

pub fn main() -> Result[(), String] with Net, Spawn, Stdio =
  http.server().on("127.0.0.1", port: 0).stop_after(@STOP@).tls(@CHAIN@, Secret.new(@KEY@)).run(app)
"#;

fn server_src(leaf: &tls_util::Leaf, key: &str, stop: usize) -> String {
    SERVER
        .replace("@CHAIN@", &literal(&leaf.cert))
        .replace("@KEY@", &literal(key))
        .replace("@STOP@", &stop.to_string())
}

#[test]
fn the_server_answers_inside_tls() {
    let ca = Ca::new("Ayu test authority");
    let leaf = ca.server(&["localhost"]);
    let (mut child, port) = serve(&server_src(&leaf, &leaf.key, 2), "hello");
    let config = client(&ca);
    let out = get(config.clone(), port, "/hello").unwrap();
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.ends_with("hello over TLS\n"), "{out}");
    let out = get(config, port, "/nothing").unwrap();
    assert!(out.starts_with("HTTP/1.1 404"), "{out}");
    assert!(child.wait().unwrap().success());
}

#[test]
fn std_https_client_reaches_std_https_server() {
    let ca = Ca::new("Ayu test authority");
    let leaf = ca.server(&["localhost"]);
    let (mut server, port) = serve(&server_src(&leaf, &leaf.key, 1), "for_client");
    let src = r#"
import "std/http"

pub fn main() with Net, Stdio {
  match http.client().trust(@CA@).get("https://localhost:@PORT@/hello") {
    Ok(res) => print("${res.status} ${res.text().unwrap_or("")}")
    Err(e) => print("failed: ${e}")
  }
}
"#
    .replace("@CA@", &literal(&ca.pem()))
    .replace("@PORT@", &port.to_string());
    let file = dir().join("client.ayu");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap()])
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.trim_end(), "200 hello over TLS", "{text}");
    assert!(server.wait().unwrap().success());
}

#[test]
fn a_client_that_does_not_trust_the_server_gets_nothing_and_the_server_goes_on() {
    let ca = Ca::new("Ayu test authority");
    let other = Ca::new("Another authority");
    let leaf = ca.server(&["localhost"]);
    let (mut child, port) = serve(&server_src(&leaf, &leaf.key, 2), "untrusted");
    // The handshake fails for this one alone.
    assert!(get(client(&other), port, "/hello").is_err());
    let out = get(client(&ca), port, "/hello").unwrap();
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(child.wait().unwrap().success());
}

#[test]
fn a_key_that_does_not_fit_stops_the_server_with_an_error_that_quotes_no_key() {
    let ca = Ca::new("Ayu test authority");
    let leaf = ca.server(&["localhost"]);
    let wrong = ca.server(&["localhost"]);
    let src = server_src(&leaf, &wrong.key, 1).replace(
        "pub fn main() -> Result[(), String] with Net, Spawn, Stdio =\n  ",
        "pub fn main() with Net, Spawn, Stdio {\n  match ",
    ) + "\n";
    let src = src.replace(
        ".run(app)\n",
        ".run(app) {\n    Ok(_) => print(\"served\")\n    Err(e) => print(e)\n  }\n}\n",
    );
    let file = dir().join("wrong_key.ayu");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap()])
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!text.contains("served"), "{text}");
    assert!(text.contains("does not fit its certificate"), "{text}");
    let body = wrong.key.lines().nth(1).unwrap();
    assert!(!text.contains(body), "{text}");
}
