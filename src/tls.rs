//! TLS for the host's outgoing connections: the HTTP client's `https://`
//! (SPEC §13.6, "TLS") and Postgres (SPEC §6.1, `sslmode`); and for the
//! connections a listener accepts inside it (`listener.accept_tls`).
//!
//! rustls on aws-lc-rs, with Mozilla's roots built in (webpki-roots): no
//! cryptography of Ayu's own. TLS 1.2 and 1.3 only; the server's certificate
//! is always verified, against its host name (SNI is sent for a name).
//! Nothing turns that off: a private service's authority is trusted instead
//! of the public ones (`trust`), which also covers tests.

use rustls::client::ClientConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{AlertDescription, CertificateError, PeerIncompatible, RootCertStore};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// What a connection's TLS trusts and shows: PEM text, as the program gave
/// it. Empty `trust` is the public roots; `client` is the client's own
/// certificate and key when it was given them (an empty one is an error).
#[derive(Clone, Copy, Default)]
pub struct Settings<'a> {
    /// The certificates of the authorities trusted instead of the public
    /// ones.
    pub trust: &'a str,
    /// The client's own certificate chain, for mutual TLS, and its key.
    pub client: Option<(&'a str, &'a str)>,
}

/// The ALPN protocol a connection asks for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Alpn {
    Http1,
    Postgres,
}

/// aws-lc-rs, with rustls's defaults: X25519MLKEM768 (post-quantum, with
/// X25519) first among the key exchanges, and AES-GCM and ChaCha20-Poly1305.
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Configurations already made, by a hash of what made them: one is
/// reused, with its sessions to resume, by every call with the same
/// settings. The key is hashed, never kept here as it was given.
static CONFIGS: LazyLock<Mutex<HashMap<[u8; 32], Arc<ClientConfig>>>> =
    LazyLock::new(Mutex::default);

/// At most this many configurations are kept; then they are made again.
const KEPT: usize = 64;

/// A short name of `pem` for recordings: the first 16 hex digits of its
/// SHA-256 (a certificate is public; this keeps a recording small).
pub fn short_hash(pem: &str) -> String {
    Sha256::digest(pem.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The configuration for `settings`, or why it cannot be made (a PEM that
/// does not read as one): the error names no certificate's contents.
pub fn config(settings: Settings, alpn: Alpn) -> Result<Arc<ClientConfig>, String> {
    let mut h = Sha256::new();
    let (given, cert, key) = match settings.client {
        Some((c, k)) => ("1", c, k),
        None => ("0", "", ""),
    };
    for part in [settings.trust, given, cert, key] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.update([alpn as u8]);
    let key: [u8; 32] = h.finalize().into();
    if let Some(c) = CONFIGS.lock().unwrap().get(&key) {
        return Ok(c.clone());
    }
    let made = Arc::new(make(settings, alpn)?);
    let mut configs = CONFIGS.lock().unwrap();
    if configs.len() >= KEPT {
        configs.clear();
    }
    configs.insert(key, made.clone());
    Ok(made)
}

fn make(settings: Settings, alpn: Alpn) -> Result<ClientConfig, String> {
    let roots = if settings.trust.is_empty() {
        RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        }
    } else {
        let mut roots = RootCertStore::empty();
        for cert in certificates(settings.trust, "trust")? {
            roots.add(cert).map_err(|_| {
                "a certificate given to trust cannot be an authority (it does not read as X.509)"
                    .to_string()
            })?;
        }
        roots
    };
    let builder = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .map_err(|e| format!("TLS cannot be set up: {e}"))?
        .with_root_certificates(roots);
    let mut config = if let Some((cert, key)) = settings.client {
        let chain = certificates(cert, "client_cert")?;
        // The key's text is never in an error.
        let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| {
            "the key given to client_cert is not a private key in PEM (PKCS #8, PKCS #1 or SEC 1)"
                .to_string()
        })?;
        builder
            .with_client_auth_cert(chain, key)
            .map_err(|_| "the key given to client_cert does not fit its certificate".to_string())?
    } else {
        builder.with_no_client_auth()
    };
    config.alpn_protocols = vec![match alpn {
        Alpn::Http1 => b"http/1.1".to_vec(),
        Alpn::Postgres => b"postgresql".to_vec(),
    }];
    Ok(config)
}

/// Server configurations already made, by a hash of the chain and key.
static SERVER_CONFIGS: LazyLock<Mutex<HashMap<[u8; 32], Arc<rustls::ServerConfig>>>> =
    LazyLock::new(Mutex::default);

/// The configuration of a server that shows the certificate chain `chain`
/// (PEM, the server's own certificate first) and holds `key` (PEM), or why
/// it cannot be made: the error never quotes the key. TLS 1.2 and 1.3, no
/// client certificate asked for, ALPN `http/1.1` offered.
pub fn server_config(chain: &str, key: &str) -> Result<Arc<rustls::ServerConfig>, String> {
    let mut h = Sha256::new();
    for part in [chain, key] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    let id: [u8; 32] = h.finalize().into();
    if let Some(c) = SERVER_CONFIGS.lock().unwrap().get(&id) {
        return Ok(c.clone());
    }
    let certs = certificates(chain, "accept_tls")?;
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| {
        "the key given to accept_tls is not a private key in PEM (PKCS #8, PKCS #1 or SEC 1)"
            .to_string()
    })?;
    let mut config = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .map_err(|e| format!("TLS cannot be set up: {e}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|_| {
            "the key given to accept_tls does not fit its certificate (or the certificate is not X.509 v3, or the key names its curve by parameters, not by name)".to_string()
        })?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let made = Arc::new(config);
    let mut configs = SERVER_CONFIGS.lock().unwrap();
    if configs.len() >= KEPT {
        configs.clear();
    }
    configs.insert(id, made.clone());
    Ok(made)
}

/// The certificates in `pem`, at least one.
fn certificates(pem: &str, given_to: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("what was given to {given_to} is not PEM certificates"))?;
    if certs.is_empty() {
        return Err(format!(
            "what was given to {given_to} has no certificate (-----BEGIN CERTIFICATE-----)"
        ));
    }
    Ok(certs)
}

/// The name a certificate must be for: a host name (sent as SNI too), or
/// an IP address.
pub fn server_name(host: &str) -> Result<ServerName<'static>, String> {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Ok(ServerName::IpAddress(ip.into()));
    }
    ServerName::try_from(host.to_string())
        .map_err(|_| format!("{host} is not a name a certificate can be checked against"))
}

/// What went wrong in a handshake with `host`, as an error says it: why the
/// certificate was refused, or what the server would not do. It names the
/// host, never a certificate's subject or contents.
pub fn describe(e: &rustls::Error, host: &str) -> String {
    use rustls::Error as E;
    match e {
        E::InvalidCertificate(c) => {
            let why = match c {
                CertificateError::UnknownIssuer => {
                    "is not trusted: no authority the client trusts issued it"
                }
                CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                    "has expired"
                }
                CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                    "is not valid yet"
                }
                CertificateError::NotValidForName
                | CertificateError::NotValidForNameContext { .. } => "is for another name",
                CertificateError::InvalidPurpose
                | CertificateError::InvalidPurposeContext { .. } => "is not one for a server",
                CertificateError::BadSignature => "has a signature that does not verify",
                CertificateError::Revoked => "is revoked",
                _ => "is not accepted",
            };
            format!("the certificate of {host} {why}")
        }
        E::AlertReceived(AlertDescription::ProtocolVersion)
        | E::PeerIncompatible(PeerIncompatible::ServerDoesNotSupportTls12Or13)
        | E::PeerIncompatible(PeerIncompatible::ServerTlsVersionIsDisabledByOurConfig) => {
            format!("{host} does not speak TLS 1.2 or 1.3, the versions the client speaks")
        }
        E::AlertReceived(AlertDescription::CertificateRequired) => {
            format!("{host} asks for a client certificate (client_cert)")
        }
        E::AlertReceived(
            AlertDescription::BadCertificate
            | AlertDescription::UnknownCA
            | AlertDescription::CertificateUnknown
            | AlertDescription::UnsupportedCertificate
            | AlertDescription::CertificateExpired,
        ) => format!("{host} did not accept the client's certificate"),
        E::AlertReceived(a) => format!("the TLS handshake with {host} failed: it sent {a:?}"),
        e => format!("the TLS handshake with {host} failed: {e}"),
    }
}

// ------------------------------------------------------------ Postgres

/// tokio-postgres's TLS (`sslmode`, SPEC §6.1), on rustls with the same
/// configurations.
pub mod postgres {
    use super::{Alpn, Settings};
    use postgres::Socket;
    use postgres::tls::{ChannelBinding, MakeTlsConnect, TlsConnect, TlsStream};
    use rustls::client::ClientConfig;
    use rustls::pki_types::ServerName;
    use std::future::Future;
    use std::io;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

    /// Makes a TLS connection to each host the pool connects to.
    #[derive(Clone)]
    pub struct MakeTls(Arc<ClientConfig>);

    impl MakeTls {
        pub fn new(trust: &str) -> Result<MakeTls, String> {
            let settings = Settings {
                trust,
                ..Settings::default()
            };
            super::config(settings, Alpn::Postgres).map(MakeTls)
        }
    }

    /// Why a TLS connection to the database was not made.
    #[derive(Debug)]
    pub struct Error(String);

    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for Error {}

    impl MakeTlsConnect<Socket> for MakeTls {
        type Stream = Stream;
        type TlsConnect = Connect;
        type Error = Error;

        fn make_tls_connect(&mut self, host: &str) -> Result<Connect, Error> {
            Ok(Connect {
                config: self.0.clone(),
                name: super::server_name(host).map_err(Error)?,
                host: host.to_string(),
            })
        }
    }

    pub struct Connect {
        config: Arc<ClientConfig>,
        name: ServerName<'static>,
        host: String,
    }

    impl TlsConnect<Socket> for Connect {
        type Stream = Stream;
        type Error = Error;
        type Future = Pin<Box<dyn Future<Output = Result<Stream, Error>> + Send>>;

        fn connect(self, socket: Socket) -> Self::Future {
            Box::pin(async move {
                let connector = tokio_rustls::TlsConnector::from(self.config);
                match connector.connect(self.name, socket).await {
                    Ok(s) => Ok(Stream(Box::new(s))),
                    Err(e) => Err(Error(describe_io(&e, &self.host))),
                }
            })
        }
    }

    fn describe_io(e: &io::Error, host: &str) -> String {
        match e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()) {
            Some(tls) => super::describe(tls, host),
            None => format!("the TLS handshake with {host} failed: {e}"),
        }
    }

    /// A TLS connection to the database.
    pub struct Stream(Box<tokio_rustls::client::TlsStream<Socket>>);

    impl AsyncRead for Stream {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Pin::new(&mut *self.0).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for Stream {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Pin::new(&mut *self.0).poll_write(cx, buf)
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut *self.0).poll_flush(cx)
        }

        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut *self.0).poll_shutdown(cx)
        }
    }

    impl TlsStream for Stream {
        /// None: SCRAM is used without channel binding (`tls-server-end-point`
        /// would need the certificate's signature algorithm read).
        fn channel_binding(&self) -> ChannelBinding {
            ChannelBinding::none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pem_that_is_not_one_is_refused_without_its_text() {
        let bad = Settings {
            trust: "not a certificate",
            ..Settings::default()
        };
        let e = config(bad, Alpn::Http1).unwrap_err();
        assert!(e.contains("has no certificate"), "{e}");
        let garbled = Settings {
            trust: "-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n",
            ..Settings::default()
        };
        assert!(config(garbled, Alpn::Http1).is_err());
    }

    #[test]
    fn the_public_roots_are_built_in() {
        let c = config(Settings::default(), Alpn::Http1).unwrap();
        assert_eq!(c.alpn_protocols, [b"http/1.1".to_vec()]);
        // The same settings give the same configuration, whose sessions
        // resume.
        assert!(Arc::ptr_eq(
            &c,
            &config(Settings::default(), Alpn::Http1).unwrap()
        ));
        assert!(!webpki_roots::TLS_SERVER_ROOTS.is_empty());
    }

    #[test]
    fn names_and_addresses() {
        assert!(matches!(
            server_name("127.0.0.1"),
            Ok(ServerName::IpAddress(_))
        ));
        assert!(matches!(server_name("::1"), Ok(ServerName::IpAddress(_))));
        assert!(matches!(
            server_name("api.example.com"),
            Ok(ServerName::DnsName(_))
        ));
    }
}
