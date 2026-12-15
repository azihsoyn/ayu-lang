//! `listener.accept_tls(chain, key)`: connections accepted inside TLS
//! (SPEC §13.6, "TLS"), served by an Ayu program and spoken to by a rustls
//! client that trusts the test's own authority.

mod tls_util;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;
use tls_util::{Ca, literal};

/// Runs `src` and gives the process and the port it listens on. The
/// process's standard error is read up to that line and then dropped.
fn serve(src: &str, name: &str) -> (std::process::Child, u16) {
    let dir = std::env::temp_dir().join(format!("ayu-tls-server-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.ayu"));
    std::fs::write(&file, src).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap()])
        .env("AYU_NO_CACHE", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The host says where it listens on standard error.
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut before = Vec::new();
    let port = loop {
        let Some(line) = lines.next() else {
            // It ended without listening: say what it printed and how it
            // ended, which a bare "printed nothing" hid.
            let status = child.wait();
            let mut out = String::new();
            if let Some(mut o) = child.stdout.take() {
                let _ = o.read_to_string(&mut out);
            }
            panic!(
                "{name}.ayu ended before it listened ({status:?})\nstderr:\n{}\nstdout:\n{out}",
                before.join("\n")
            );
        };
        let line = line.unwrap();
        if let Some(rest) = line.strip_prefix("listening on 127.0.0.1:") {
            break rest.split(' ').next().unwrap().parse().unwrap();
        }
        before.push(line);
    };
    (child, port)
}

fn client(ca: &Ca) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    use rustls::pki_types::pem::PemObject;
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

/// Speaks to the server at `port` inside TLS: sends `send`, reads to the
/// end, and gives what came back.
fn talk(config: Arc<rustls::ClientConfig>, port: u16, send: &str) -> std::io::Result<String> {
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let mut conn = rustls::ClientConnection::new(config, name).unwrap();
    let mut sock = std::net::TcpStream::connect(("127.0.0.1", port))?;
    sock.set_read_timeout(Some(std::time::Duration::from_secs(20)))?;
    let mut tls = rustls::Stream::new(&mut conn, &mut sock);
    tls.write_all(send.as_bytes())?;
    let mut out = String::new();
    tls.read_to_string(&mut out)?;
    Ok(out)
}

const ECHO: &str = r#"
pub fn main() -> Result[(), String] with Net, Stdio {
  let l = listen(0)?
  var served = 0
  while served < 2 {
    let c = l.accept_tls(@CHAIN@, Secret.new(@KEY@))?
    let got = c.read()?
    // More than TLS holds at once (64 KiB), in one write.
    if got == "big" {
      c.write("x".repeat(200000))?
    } else {
      c.write("you sent: " + got)?
    }
    c.close()
    served = served + 1
  }
  Ok(())
}
"#;

#[test]
fn a_program_serves_connections_inside_tls() {
    let ca = Ca::new("Ayu test authority");
    let leaf = ca.server(&["localhost"]);
    let src = ECHO
        .replace("@CHAIN@", &literal(&leaf.cert))
        .replace("@KEY@", &literal(&leaf.key));
    let (mut child, port) = serve(&src, "echo");
    let config = client(&ca);
    // Two connections, one after the other: the configuration is reused.
    let out = talk(config.clone(), port, "鮎").unwrap();
    assert_eq!(out, "you sent: 鮎");
    let out = talk(config, port, "big").unwrap();
    assert_eq!(out.len(), 200000);
    let status = child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn a_client_that_does_not_trust_the_server_gets_nothing() {
    let ca = Ca::new("Ayu test authority");
    let other = Ca::new("Another authority");
    let leaf = ca.server(&["localhost"]);
    let src = r#"
pub fn main() -> Result[(), String] with Net, Stdio {
  let l = listen(0)?
  let c = l.accept_tls(@CHAIN@, Secret.new(@KEY@))?
  match c.read() {
    Ok(_) => print("read"),
    Err(e) => print("failed: " + e),
  }
  Ok(())
}
"#
    .replace("@CHAIN@", &literal(&leaf.cert))
    .replace("@KEY@", &literal(&leaf.key));
    let (child, port) = serve(&src, "untrusted");
    assert!(talk(client(&other), port, "hello").is_err());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("failed: read"), "{text}");
}

#[test]
fn a_key_that_does_not_fit_is_an_error_that_quotes_no_key() {
    let ca = Ca::new("Ayu test authority");
    let leaf = ca.server(&["localhost"]);
    let wrong = ca.server(&["localhost"]);
    let src = r#"
pub fn main() -> Result[(), String] with Net, Stdio {
  let l = listen(0)?
  match l.accept_tls(@CHAIN@, Secret.new(@KEY@)) {
    Ok(_) => print("accepted"),
    Err(e) => print(e),
  }
  Ok(())
}
"#
    .replace("@CHAIN@", &literal(&leaf.cert))
    .replace("@KEY@", &literal(&wrong.key));
    let (child, _) = serve(&src, "wrong_key");
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("the key given to accept_tls does not fit its certificate"),
        "{text}"
    );
    let body = wrong.key.lines().nth(1).unwrap();
    assert!(!text.contains(body));
}

#[test]
fn tls_accept_is_the_preludes() {
    let e = match ayu::check("pub fn main() with Net {\n  let _ = tls_accept\n}\n") {
        Ok(_) => panic!("compiled"),
        Err(e) => e.to_string(),
    };
    assert!(e.contains("tls_accept"), "{e}");
}
