//! TLS for outgoing connections (SPEC §13.6, "TLS"; SPEC §6.1, `sslmode`):
//! `std/http`'s client calling `https://`, and `std/db` connecting to
//! Postgres inside TLS, against servers the tests start on port 0 of this
//! machine, with a certificate authority each test makes (`tls_util`).
//! Nothing here reaches another machine.

mod tls_util;

use ayu::runtime::{RunOptions, Value, run_with};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tls_util::{Ca, TlsServer, literal, reply, server_config};

/// Runs `main` of `src`: what it printed, one line each.
fn run(src: &str) -> Vec<String> {
    let wasm = ayu::compile(src).unwrap_or_else(|e| panic!("compile error: {e}\n{src}"));
    let (_, host) = run_with(&wasm, "main", &[], RunOptions::default()).unwrap();
    host.output
        .iter()
        .map(|v| match v {
            Value::Str(s) | Value::Stderr(s) => s.clone(),
            Value::Int(n) => n.to_string(),
        })
        .collect()
}

/// A program that prints what each of `calls` (expressions giving a
/// `Result[http.Response, http.ClientError]`) gave: the status and body, or
/// the error's kind and text.
fn program(calls: &[String]) -> String {
    let mut main = String::new();
    for c in calls {
        main.push_str(&format!("  print(shown({c}))\n"));
    }
    format!(
        "import \"std/http\"\n\
         fn shown(r: Result[http.Response, http.ClientError]) -> String = match r {{\n  \
           Ok(res) => \"${{res.status}} ${{res.text().unwrap_or(\"<bytes>\")}}\"\n  \
           Err(http.Tls(why)) => \"tls: ${{why}}\"\n  \
           Err(http.Invalid(why)) => \"invalid: ${{why}}\"\n  \
           Err(http.Redirect(why)) => \"redirect: ${{why}}\"\n  \
           Err(http.Io(why)) => \"io: ${{why}}\"\n  \
           Err(e) => \"error: ${{e}}\"\n}}\n\
         pub fn main() with Net, Stdio {{\n{main}}}\n"
    )
}

fn echo(req: &str) -> Vec<u8> {
    let line = req.lines().next().unwrap_or("");
    let body = req.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    reply("200 OK", &[], &format!("{line} | {body}"))
}

#[test]
fn https_calls_a_server_its_authority_is_trusted_for() {
    let ca = Ca::new("Ayu test authority");
    let server = TlsServer::new(
        server_config(&ca.server(&["localhost", "127.0.0.1"]), None),
        echo,
    );
    let trusting = format!("http.client().trust({})", literal(&ca.pem()));
    let out = run(&program(&[
        format!(
            "{trusting}.get(\"{}\")",
            server.url("localhost", "/hello?x=1")
        ),
        format!(
            "{trusting}.send(http.request(\"POST\", \"{}\").with_body(\"a body\"))",
            server.url("127.0.0.1", "/echo")
        ),
        // A PEM that is not one: refused before anything is sent.
        format!(
            "http.client().trust(\"not a certificate\").get(\"{}\")",
            server.url("localhost", "/")
        ),
    ]));
    assert_eq!(
        out,
        [
            "200 GET /hello?x=1 HTTP/1.1 | ",
            "200 POST /echo HTTP/1.1 | a body",
            "invalid: what was given to trust has no certificate (-----BEGIN CERTIFICATE-----)",
        ]
    );
    let got = server.requests();
    assert_eq!(got.len(), 2);
    let port = server.port;
    assert!(
        got[0].starts_with(&format!(
            "GET /hello?x=1 HTTP/1.1\r\nHost: localhost:{port}\r\n"
        )),
        "{}",
        got[0]
    );
}

/// A certificate is verified, always: by an authority the client trusts,
/// in its validity, and for the host the URL names.
#[test]
fn a_certificate_that_does_not_verify_is_refused() {
    let ca = Ca::new("Ayu test authority");
    let good = TlsServer::new(server_config(&ca.server(&["localhost"]), None), echo);
    let expired = TlsServer::new(
        server_config(&ca.expired_server(&["localhost"]), None),
        echo,
    );
    let elsewhere = TlsServer::new(server_config(&ca.server(&["api.example.com"]), None), echo);
    let other_ca = Ca::new("Another authority");
    let trusting = format!("http.client().trust({})", literal(&ca.pem()));
    let trusting_other = format!("http.client().trust({})", literal(&other_ca.pem()));
    let out = run(&program(&[
        // The public authorities the runner carries do not include the
        // test's.
        format!("http.fetch(\"{}\")", good.url("localhost", "/")),
        format!("{trusting_other}.get(\"{}\")", good.url("localhost", "/")),
        format!("{trusting}.get(\"{}\")", expired.url("localhost", "/")),
        format!("{trusting}.get(\"{}\")", elsewhere.url("localhost", "/")),
        // An address is checked as a name is: the certificate is for
        // `localhost` alone.
        format!("{trusting}.get(\"{}\")", good.url("127.0.0.1", "/")),
    ]));
    assert_eq!(
        out,
        [
            "tls: the certificate of localhost is not trusted: no authority the client trusts issued it",
            "tls: the certificate of localhost is not trusted: no authority the client trusts issued it",
            "tls: the certificate of localhost has expired",
            "tls: the certificate of localhost is for another name",
            "tls: the certificate of 127.0.0.1 is for another name",
        ]
    );
    // Nothing was sent to any of them.
    for s in [&good, &expired, &elsewhere] {
        assert!(s.requests().is_empty());
    }
    assert!(!good.refused().is_empty());
}

/// A server that answers a TLS 1.1 ServerHello, and one that does not
/// speak TLS at all.
#[test]
fn a_server_without_tls_1_2_or_1_3_is_refused() {
    let old = TlsServer::raw(|mut conn, _, _, _| {
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut hello = [0u8; 5];
        if conn.read_exact(&mut hello).is_err() {
            return;
        }
        let mut rest = vec![0u8; u16::from_be_bytes([hello[3], hello[4]]) as usize];
        let _ = conn.read_exact(&mut rest);
        // ServerHello, version 3.2 (TLS 1.1), no extensions.
        let mut body = vec![0x03, 0x02];
        body.extend_from_slice(&[7u8; 32]);
        body.extend_from_slice(&[0x00, 0x00, 0x2f, 0x00]);
        let mut handshake = vec![0x02, 0x00, 0x00, body.len() as u8];
        handshake.extend_from_slice(&body);
        let mut record = vec![0x16, 0x03, 0x02, 0x00, handshake.len() as u8];
        record.extend_from_slice(&handshake);
        let _ = conn.write_all(&record);
        let _ = conn.read(&mut [0u8; 64]);
    });
    let plain = TlsServer::raw(|mut conn, _, _, _| {
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = conn.read(&mut [0u8; 1024]);
        let _ = conn.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
    });
    let out = run(&program(&[
        format!("http.fetch(\"{}\")", old.url("localhost", "/")),
        format!("http.fetch(\"{}\")", plain.url("localhost", "/")),
    ]));
    assert_eq!(
        out[0],
        "tls: localhost does not speak TLS 1.2 or 1.3, the versions the client speaks"
    );
    assert!(
        out[1].starts_with("tls: the TLS handshake with localhost failed"),
        "{out:?}"
    );
}

/// A redirect from https to http is refused; one to another https origin
/// goes without the client's credentials.
#[test]
fn redirects_keep_to_tls_and_secrets_home() {
    let ca = Ca::new("Ayu test authority");
    let config = server_config(&ca.server(&["localhost"]), None);
    let other = TlsServer::new(config.clone(), echo);
    let elsewhere = other.url("localhost", "/landed");
    let server = TlsServer::new(config, move |req| {
        match req.split(' ').nth(1).unwrap_or("") {
            "/in-the-clear" => reply("302 Found", &["Location: http://localhost:1/x"], ""),
            "/away" => reply(
                "307 Temporary Redirect",
                &[&format!("Location: {elsewhere}")],
                "",
            ),
            "/near" => reply("302 Found", &["Location: /here"], ""),
            _ => echo(req),
        }
    });
    let follows = format!(
        "http.client().trust({}).max_redirects(2).bearer(Secret.new(\"tok\"))",
        literal(&ca.pem())
    );
    let out = run(&program(&[
        format!(
            "{follows}.get(\"{}\")",
            server.url("localhost", "/in-the-clear")
        ),
        format!("{follows}.get(\"{}\")", server.url("localhost", "/away")),
        format!("{follows}.get(\"{}\")", server.url("localhost", "/near")),
    ]));
    assert_eq!(
        out[0],
        "redirect: a 302 from localhost is to an http:// URL, and the client does not follow https to http"
    );
    assert_eq!(out[1], "200 GET /landed HTTP/1.1 | ");
    assert_eq!(out[2], "200 GET /here HTTP/1.1 | ");
    let landed = &other.requests()[0];
    assert!(!landed.contains("Authorization"), "{landed}");
    let here = server.requests();
    let near = here.iter().find(|r| r.starts_with("GET /here")).unwrap();
    assert!(near.contains("Authorization: Bearer tok\r\n"), "{near}");
}

/// Mutual TLS: a server that asks for the client's certificate gets it.
#[test]
fn a_client_certificate_is_shown_to_a_server_that_asks() {
    let ca = Ca::new("Ayu test authority");
    let clients = Ca::new("Ayu test clients");
    let server = TlsServer::new(
        server_config(&ca.server(&["localhost"]), Some(&clients)),
        echo,
    );
    let me = clients.client("worker");
    let stranger = Ca::new("Someone else").client("worker");
    let trusting = format!("http.client().trust({})", literal(&ca.pem()));
    let out = run(&program(&[
        format!(
            "{trusting}.client_cert({}, Secret.new({})).get(\"{}\")",
            literal(&me.cert),
            literal(&me.key),
            server.url("localhost", "/mine")
        ),
        format!("{trusting}.get(\"{}\")", server.url("localhost", "/none")),
        format!(
            "{trusting}.client_cert({}, Secret.new({})).get(\"{}\")",
            literal(&stranger.cert),
            literal(&stranger.key),
            server.url("localhost", "/stranger")
        ),
        format!(
            "{trusting}.client_cert({}, Secret.new(\"not a key\")).get(\"{}\")",
            literal(&me.cert),
            server.url("localhost", "/broken")
        ),
        // An empty certificate is a mistake (a secret set to nothing), not
        // "no client certificate".
        format!(
            "{trusting}.client_cert(\"\", Secret.new({})).get(\"{}\")",
            literal(&me.key),
            server.url("localhost", "/empty")
        ),
    ]));
    assert_eq!(out[0], "200 GET /mine HTTP/1.1 | ");
    // In TLS 1.3 the server refuses after the client's side of the
    // handshake is done, so the request may have gone: `Io`.
    assert_eq!(
        out[1],
        "io: localhost asks for a client certificate (client_cert)"
    );
    assert_eq!(
        out[2],
        "io: localhost did not accept the client's certificate"
    );
    assert_eq!(
        out[3],
        "invalid: the key given to client_cert is not a private key in PEM (PKCS #8, PKCS #1 or SEC 1)"
    );
    assert_eq!(
        out[4],
        "invalid: what was given to client_cert has no certificate (-----BEGIN CERTIFICATE-----)"
    );
    assert_eq!(server.requests().len(), 1);
}

struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("ayu-tls-{name}-{}", std::process::id()));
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

/// An https call is recorded as an http one is, above TLS: the replay
/// connects to nothing, and the recording keeps the authority's hash and
/// never the client's key.
#[test]
fn a_recorded_https_call_replays_without_the_server() {
    let dir = Dir::new("record");
    let ca = Ca::new("Ayu test authority");
    let clients = Ca::new("Ayu test clients");
    let me = clients.client("worker");
    let server = TlsServer::new(
        server_config(&ca.server(&["localhost"]), Some(&clients)),
        echo,
    );
    let file = dir.path("main.ayu");
    std::fs::write(
        &file,
        program(&[format!(
            "http.client().trust({}).client_cert({}, Secret.new({})).get(\"{}\")",
            literal(&ca.pem()),
            literal(&me.cert),
            literal(&me.key),
            server.url("localhost", "/hi")
        )]),
    )
    .unwrap();
    let rec = dir.path("main.ayurec");
    let (ok, out, err) = dir.ayu(&["run", &format!("--record={rec}"), &file]);
    assert!(ok, "{out}\n{err}");
    assert_eq!(out, "200 GET /hi HTTP/1.1 | \n");
    drop(server);
    let calls: String = std::fs::read_to_string(&rec)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("N "))
        .map(|l| format!("{l}\n"))
        .collect();
    let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    assert!(calls.contains(" http.send "), "{calls}");
    assert!(calls.contains(&hex("https://localhost:")), "{calls}");
    assert!(calls.contains(&hex(" trust=")), "{calls}");
    assert!(calls.contains(&hex(" client_cert=")), "{calls}");
    let key_line = me.key.lines().nth(1).unwrap();
    assert!(
        !calls.contains(&hex(key_line)),
        "the key is in the recording"
    );
    let (ok, replayed, err) = dir.ayu(&["replay", &rec]);
    assert!(ok, "{replayed}\n{err}");
    assert_eq!(replayed, out);
}

// ------------------------------------------------------------ Postgres

/// A stand-in for Postgres, as far as a connection's start: TLS if the
/// client asks for it (and `tls` is given), the startup message, then
/// `AuthenticationOk` and `ReadyForQuery`, and nothing more. What it saw:
/// `ssl` for an SSLRequest, `startup` for a startup message inside TLS or
/// `plain startup` outside it.
fn fake_postgres(tls: Option<std::sync::Arc<rustls::ServerConfig>>) -> TlsServer {
    TlsServer::raw(move |mut conn, got, _, stop| {
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut first = [0u8; 8];
        if conn.read_exact(&mut first).is_err() {
            return;
        }
        let ready = b"R\x00\x00\x00\x08\x00\x00\x00\x00Z\x00\x00\x00\x05I";
        if first == [0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f] {
            got.lock().unwrap().push("ssl".to_string());
            let Some(config) = &tls else {
                let _ = conn.write_all(b"N");
                return;
            };
            let _ = conn.write_all(b"S");
            let server = rustls::ServerConnection::new(config.clone()).unwrap();
            let mut s = rustls::StreamOwned::new(server, conn);
            let mut len = [0u8; 4];
            if s.read_exact(&mut len).is_err() {
                return;
            }
            let mut rest = vec![0u8; u32::from_be_bytes(len) as usize - 4];
            let _ = s.read_exact(&mut rest);
            got.lock().unwrap().push("startup".to_string());
            let _ = s.write_all(ready);
            let _ = s.flush();
            wait_for_end(&mut s, stop);
        } else {
            let length = u32::from_be_bytes(first[..4].try_into().unwrap()) as usize;
            let mut rest = vec![0u8; length - 8];
            let _ = conn.read_exact(&mut rest);
            got.lock().unwrap().push("plain startup".to_string());
            let _ = conn.write_all(ready);
            wait_for_end(&mut conn, stop);
        }
    })
}

fn wait_for_end(s: &mut impl Read, stop: &AtomicBool) {
    let mut buf = [0u8; 256];
    while !stop.load(Ordering::SeqCst) {
        match s.read(&mut buf) {
            Ok(0) => return,
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// A program that opens a pool for each URL (with `trust`, if not empty),
/// and prints `open` or the error.
fn db_program(opens: &[(String, String)]) -> String {
    let mut main = String::new();
    for (url, trust) in opens {
        let options = if trust.is_empty() {
            format!("db.pool(Secret.new(\"{url}\"))")
        } else {
            format!("db.pool(Secret.new(\"{url}\")).trust({})", literal(trust))
        };
        main.push_str(&format!(
            "  match {options}.max_connections(1).open() {{\n    \
               Ok(pool) => {{\n      print(\"open\")\n      let _ = pool.close()\n    }}\n    \
               Err(e) => print(\"${{e}}\")\n  }}\n"
        ));
    }
    format!("import \"std/db\"\npub fn main() with Db, Stdio {{\n{main}}}\n")
}

#[test]
fn postgres_connects_inside_tls_and_verifies_the_server() {
    let ca = Ca::new("Ayu test authority");
    let pg = fake_postgres(Some(server_config(
        &ca.server(&["localhost", "127.0.0.1"]),
        None,
    )));
    let port = pg.port;
    let url = |host: &str, mode: &str| format!("postgres://ayu@{host}:{port}/ayu?sslmode={mode}");
    let out = run(&db_program(&[
        (url("localhost", "verify-full"), ca.pem()),
        (url("127.0.0.1", "require"), ca.pem()),
        (url("localhost", "verify-ca"), ca.pem()),
        // `require` verifies too: an authority the client does not trust
        // is refused.
        (url("localhost", "require"), String::new()),
        (url("localhost", "prefer"), ca.pem()),
        (url("localhost", "allow"), ca.pem()),
        (url("localhost", "sometimes"), ca.pem()),
    ]));
    assert_eq!(out[..3], ["open", "open", "open"]);
    assert!(
        out[3].contains("the certificate of localhost is not trusted"),
        "{out:?}"
    );
    assert!(
        out[4].contains("sslmode=prefer goes on in the clear"),
        "{out:?}"
    );
    assert!(
        out[5].contains("sslmode=allow goes on in the clear"),
        "{out:?}"
    );
    assert!(
        out[6].contains("sslmode is not disable, require, verify-ca or verify-full"),
        "{out:?}"
    );
    // Neither the URL nor its password is in an error.
    assert!(out.iter().all(|l| !l.contains("postgres://")), "{out:?}");
    let seen = pg.requests();
    assert_eq!(
        seen.iter().filter(|s| *s == "startup").count(),
        3,
        "{seen:?}"
    );
    assert!(!seen.iter().any(|s| s == "plain startup"), "{seen:?}");
}

/// A server that says it has no TLS is refused when TLS was asked for (no
/// falling back to the clear); a database on this machine is connected to
/// in the clear unless the URL says otherwise.
#[test]
fn postgres_without_tls_only_when_said_or_on_this_machine() {
    let none = fake_postgres(None);
    let port = none.port;
    let out = run(&db_program(&[
        (
            format!("postgres://ayu@localhost:{port}/ayu?sslmode=verify-full"),
            String::new(),
        ),
        (
            format!("postgres://ayu@localhost:{port}/ayu"),
            String::new(),
        ),
        (
            format!("postgres://ayu@127.0.0.1:{port}/ayu"),
            String::new(),
        ),
        (
            format!("host=localhost port={port} user=ayu sslmode=disable"),
            String::new(),
        ),
        // Authorities to trust, for a connection in the clear: an error,
        // not a setting that does nothing.
        (
            format!("postgres://ayu@localhost:{port}/ayu"),
            Ca::new("Ayu test authority").pem(),
        ),
        (
            format!("host=localhost port={port} user=ayu sslmode=disable"),
            Ca::new("Ayu test authority").pem(),
        ),
    ]));
    // Our words, whole: tokio-postgres's "server does not support TLS" is
    // matched as text, so a change of its words must fail here.
    assert_eq!(
        out[0],
        "the database could not be reached: the database server has no TLS, which the URL's sslmode asks for, or which Ayu uses for a database on another machine: if the path to it is trusted, write sslmode=disable"
    );
    assert_eq!(out[1..4], ["open", "open", "open"]);
    let in_the_clear =
        "trust is given, and the connection is not inside TLS: write sslmode=verify-full";
    assert_eq!(out[4..], [in_the_clear, in_the_clear]);
    assert_eq!(
        none.requests(),
        ["ssl", "plain startup", "plain startup", "plain startup"]
    );
}

/// Against a real Postgres with TLS, when `AYU_DB_TLS_TEST_URL` names one
/// (without `sslmode`) and `AYU_DB_TLS_TEST_CA` the file of the authority
/// that issued its certificate (for `localhost`). For example, a server
/// made for the test:
///
/// ```text
/// initdb -D <dir>/pg -U ayu -A trust
/// # ssl = on, ssl_cert_file and ssl_key_file in <dir>/pg/postgresql.conf
/// pg_ctl -D <dir>/pg -o "-p 54329 -k <dir>/pg -c listen_addresses=localhost" start
/// AYU_DB_TLS_TEST_URL=postgres://ayu@localhost:54329/ayu AYU_DB_TLS_TEST_CA=<dir>/ca.pem cargo test --test tls
/// ```
#[test]
fn postgres_with_tls_against_a_real_server() {
    let (Ok(url), Ok(ca)) = (
        std::env::var("AYU_DB_TLS_TEST_URL"),
        std::env::var("AYU_DB_TLS_TEST_CA"),
    ) else {
        eprintln!("skipped: AYU_DB_TLS_TEST_URL and AYU_DB_TLS_TEST_CA are not set");
        return;
    };
    let ca = std::fs::read_to_string(ca).unwrap();
    let with = |mode: &str| format!("{url}?sslmode={mode}");
    let src = format!(
        "import \"std/db\"\nimport \"std/json\"\n\
         pub struct Row derives Json {{ ssl: Bool }}\n\
         fn check(url: String, trust: String) -> String with Db {{\n  \
           let options = if trust == \"\" {{ db.pool(Secret.new(url)) }} else {{ db.pool(Secret.new(url)).trust(trust) }}\n  \
           match options.max_connections(1).open() {{\n    \
             Ok(pool) => {{\n      \
               let r: Result[Row, db.Error] = pool.one(t\"select ssl from pg_stat_ssl where pid = pg_backend_pid()\")\n      \
               let _ = pool.close()\n      \
               match r {{\n        Ok(row) => \"ssl ${{row.ssl}}\"\n        Err(e) => \"${{e}}\"\n      }}\n    }}\n    \
             Err(e) => \"${{e}}\"\n  }}\n}}\n\
         fn sleeper(pool: db.Pool[db.Main]) -> String with Db = match pool.run(t\"select pg_sleep(10)\") {{\n  \
           Ok(_) => \"slept\"\n  Err(e) => \"${{e}}\"\n}}\n\
         pub fn main() with Db, Stdio, Spawn, Clock {{\n  \
           print(check(\"{full}\", {ca}))\n  \
           print(check(\"{require}\", {ca}))\n  \
           print(check(\"{full}\", \"\"))\n  \
           print(check(\"{disable}\", \"\"))\n  \
           match db.pool(Secret.new(\"{full}\")).trust({ca}).open() {{\n    \
             Ok(pool) => {{\n      \
               let t = spawn sleeper(pool)\n      \
               let _ = sleep(Duration.ms(300))\n      \
               let start = Instant.now()\n      \
               t.cancel()\n      \
               print(t.join().unwrap_or(\"?\"))\n      \
               let ms = start.elapsed().as_ms()\n      \
               print(if ms < 3000 {{ \"promptly\" }} else {{ \"after ${{ms}} ms\" }})\n      \
               let _ = pool.close()\n    }}\n    \
             Err(e) => print(\"${{e}}\")\n  }}\n}}\n",
        full = with("verify-full"),
        require = with("require"),
        disable = with("disable"),
        ca = literal(&ca),
    );
    let out = run(&src);
    assert_eq!(out[..2], ["ssl true", "ssl true"], "{out:?}");
    assert!(out[2].contains("is not trusted"), "{out:?}");
    assert_eq!(out[3], "ssl false", "{out:?}");
    // A cancelled statement is stopped on the server, by a cancel request
    // sent inside TLS as the pool's connections are.
    assert!(out[4].contains("cancelled"), "{out:?}");
    assert_eq!(out[5], "promptly", "{out:?}");
}
