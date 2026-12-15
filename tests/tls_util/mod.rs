//! TLS for the tests' own servers: a certificate authority made as the test
//! runs (rcgen), certificates it signs, and an HTTPS server on port 0 of
//! 127.0.0.1 (rustls). Nothing here reaches another machine, and nothing
//! is kept on disk: each run makes its own keys.

#![allow(dead_code)]

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A certificate authority of the test's own.
pub struct Ca {
    issuer: CertifiedIssuer<'static, KeyPair>,
}

/// A certificate and its key, as PEM.
pub struct Leaf {
    pub cert: String,
    pub key: String,
}

impl Ca {
    pub fn new(name: &str) -> Ca {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let issuer = CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap();
        Ca { issuer }
    }

    /// The authority's certificate, as a program trusts it.
    pub fn pem(&self) -> String {
        self.issuer.pem()
    }

    /// A server's certificate for `names` (host names or IP addresses).
    pub fn server(&self, names: &[&str]) -> Leaf {
        self.leaf(names, ExtendedKeyUsagePurpose::ServerAuth, false)
    }

    /// A server's certificate that expired in 2020.
    pub fn expired_server(&self, names: &[&str]) -> Leaf {
        self.leaf(names, ExtendedKeyUsagePurpose::ServerAuth, true)
    }

    /// A client's certificate, for mutual TLS.
    pub fn client(&self, name: &str) -> Leaf {
        self.leaf(&[name], ExtendedKeyUsagePurpose::ClientAuth, false)
    }

    fn leaf(&self, names: &[&str], usage: ExtendedKeyUsagePurpose, expired: bool) -> Leaf {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        let mut params = CertificateParams::new(names).unwrap();
        params.extended_key_usages = vec![usage];
        if expired {
            params.not_before = rcgen::date_time_ymd(2019, 1, 1);
            params.not_after = rcgen::date_time_ymd(2020, 1, 1);
        }
        let key = KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        Leaf {
            cert: cert.pem(),
            key: key.serialize_pem(),
        }
    }
}

/// `pem` as an Ayu string literal. A test puts it in a program in place of
/// a word such as `@KEY@`: `@` is not in base64, so a PEM text never holds
/// one, and the next word replaced is never found inside it (a bare `KEY`
/// was, now and then, in a random certificate).
pub fn literal(pem: &str) -> String {
    format!("\"{}\"", pem.replace('\n', "\\n"))
}

/// A server's TLS settings, for `leaf`; with `clients`, it asks for a
/// client certificate that authority issued.
pub fn server_config(leaf: &Leaf, clients: Option<&Ca>) -> Arc<rustls::ServerConfig> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap();
    let builder = match clients {
        Some(ca) => {
            let mut roots = rustls::RootCertStore::empty();
            roots
                .add(CertificateDer::from_pem_slice(ca.pem().as_bytes()).unwrap())
                .unwrap();
            let verifier =
                rustls::server::WebPkiClientVerifier::builder_with_provider(roots.into(), provider)
                    .build()
                    .unwrap();
            builder.with_client_cert_verifier(verifier)
        }
        None => builder.with_no_client_auth(),
    };
    let chain = vec![CertificateDer::from_pem_slice(leaf.cert.as_bytes()).unwrap()];
    let key = PrivateKeyDer::from_pem_slice(leaf.key.as_bytes()).unwrap();
    Arc::new(builder.with_single_cert(chain, key).unwrap())
}

/// What the server answers a request with (the request's head and body as
/// text): bytes to send, then the connection is closed with TLS's
/// `close_notify`.
type Answer = dyn Fn(&str) -> Vec<u8> + Send + Sync;

/// An HTTPS server on port 0 of 127.0.0.1, on threads of its own, which
/// stops when dropped.
pub struct TlsServer {
    pub port: u16,
    /// Each request as it came, inside TLS.
    got: Arc<Mutex<Vec<String>>>,
    /// Each handshake that failed, as the server saw it.
    refused: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    accepting: Option<std::thread::JoinHandle<()>>,
}

impl TlsServer {
    pub fn new(
        config: Arc<rustls::ServerConfig>,
        answer: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static,
    ) -> TlsServer {
        let answer: Arc<Answer> = Arc::new(answer);
        TlsServer::raw(move |conn, got, refused, stop| {
            serve(conn, &config, got, refused, stop, &*answer)
        })
    }

    /// A server that does what `handle` does with each connection.
    pub fn raw(
        handle: impl Fn(TcpStream, &Mutex<Vec<String>>, &Mutex<Vec<String>>, &AtomicBool)
        + Send
        + Sync
        + 'static,
    ) -> TlsServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = Arc::new(Mutex::new(Vec::new()));
        let refused = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = Arc::new(handle);
        let accepting = {
            let (got, refused, stop) = (got.clone(), refused.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut conns = Vec::new();
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((conn, _)) => {
                            let (got, refused, stop, handle) =
                                (got.clone(), refused.clone(), stop.clone(), handle.clone());
                            conns.push(std::thread::spawn(move || {
                                conn.set_nonblocking(false).unwrap();
                                handle(conn, &got, &refused, &stop)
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
        TlsServer {
            port,
            got,
            refused,
            stop,
            accepting: Some(accepting),
        }
    }

    /// `https://<host>:<port><path>`.
    pub fn url(&self, host: &str, path: &str) -> String {
        format!("https://{host}:{}{path}", self.port)
    }

    pub fn requests(&self) -> Vec<String> {
        self.got.lock().unwrap().clone()
    }

    pub fn refused(&self) -> Vec<String> {
        self.refused.lock().unwrap().clone()
    }
}

impl Drop for TlsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(a) = self.accepting.take() {
            let _ = a.join();
        }
    }
}

fn serve(
    conn: TcpStream,
    config: &Arc<rustls::ServerConfig>,
    got: &Mutex<Vec<String>>,
    refused: &Mutex<Vec<String>>,
    stop: &AtomicBool,
    answer: &Answer,
) {
    use std::io::ErrorKind;
    conn.set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let tls = rustls::ServerConnection::new(config.clone()).unwrap();
    let mut s = rustls::StreamOwned::new(tls, conn);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let request = loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match s.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => {
                refused.lock().unwrap().push(e.to_string());
                return;
            }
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
    let _ = s.write_all(&answer(&request));
    s.conn.send_close_notify();
    let _ = s.flush();
}

/// A response with `Content-Length`.
pub fn reply(status: &str, headers: &[&str], body: &str) -> Vec<u8> {
    let mut head = format!("HTTP/1.1 {status}\r\n");
    for h in headers {
        head.push_str(h);
        head.push_str("\r\n");
    }
    format!("{head}Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}
