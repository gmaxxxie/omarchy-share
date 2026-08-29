//! TLS material for the control channel: self-signed identity certificates,
//! SHA-256 fingerprints, and a generic TLS stream wrapper.
//!
//! Security model: trust-on-first-use. The pairing/approval step is the
//! trust anchor; afterwards the pinned fingerprint is verified on every
//! connection at the app layer (`control`). The TLS layer itself accepts
//! self-signed certs (there is no CA to trust on first contact).

use std::fs;
use std::io::{self, Read, Write};
use std::ops::{Deref, DerefMut};
use std::time::Duration;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};
use tracing::{debug, warn};

use crate::error::{Error, Result};
use crate::paths;

pub fn tls_dir() -> PathBuf {
    paths::config_dir().join("tls")
}

pub fn cert_path() -> PathBuf {
    tls_dir().join("cert.pem")
}

pub fn key_path() -> PathBuf {
    tls_dir().join("key.pem")
}

/// SHA-256 fingerprint of a DER certificate, lowercase hex.
pub fn fingerprint_of(cert_der: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(cert_der);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Load (or generate and persist) the identity certificate + key.
pub fn load_or_generate_identity(
    name: &str,
) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>)> {
    if cert_path().exists() && key_path().exists() {
        if let Ok((c, k)) = load() {
            return Ok((c, k));
        }
        warn!("identity material unreadable; regenerating");
    }
    let (cert, key) = generate(name)?;
    paths::ensure(false)?;
    fs::create_dir_all(&tls_dir())?;
    paths::atomic_write(&cert_path(), encode_pem("CERTIFICATE", cert.as_ref()).as_bytes())?;
    let key_der = key_pem_bytes(&key)?;
    paths::atomic_write(&key_path(), &key_der)?;
    Ok((cert, key))
}

fn load() -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>)> {
    let cert_pem = fs::read_to_string(&cert_path())?;
    let key_pem = fs::read_to_string(&key_path())?;
    let cert = rustls_pemfile::certs(&mut cert_pem.as_bytes())
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| Error::Config(format!("parse cert: {e}")))?
        .into_iter()
        .next()
        .ok_or_else(|| Error::Config("empty certificate file".into()))?;
    let key = rustls_pemfile::private_key(&mut key_pem.as_bytes())
        .map_err(|e| Error::Config(format!("parse key: {e}")))?
        .ok_or_else(|| Error::Config("no private key found".into()))?;
    Ok((cert, key))
}

fn generate(name: &str) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>)> {
    let key = rcgen::KeyPair::generate().map_err(|e| Error::Config(format!("keygen: {e}")))?;
    let mut params = rcgen::CertificateParams::new(vec![])
        .map_err(|e| Error::Config(format!("cert params: {e}")))?;
    params.distinguished_name.push(rcgen::DnType::CommonName, name);
    let cert = params
        .self_signed(&key)
        .map_err(|e| Error::Config(format!("self-sign: {e}")))?;
    let key_der = PrivateKeyDer::Pkcs8(key.serialize_der().into());
    Ok((cert.der().clone(), key_der))
}

fn key_pem_bytes(key: &PrivateKeyDer<'_>) -> Result<Vec<u8>> {
    let der = match key {
        PrivateKeyDer::Pkcs8(d) => d.secret_pkcs8_der(),
        other => {
            return Err(Error::Config(format!(
                "unsupported key type: {other:?}"
            )))
        }
    };
    Ok(encode_pem("PRIVATE KEY", der).into_bytes())
}

/// Minimal PEM encoder (base64 with 64-char wrapping).
fn encode_pem(label: &str, der: &[u8]) -> String {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

/// Server TLS configuration (no client auth; pairing happens at app layer).
pub fn server_tls_config(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
) -> Result<Arc<rustls::ServerConfig>> {
    Ok(Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .map_err(|e| Error::Config(format!("server tls: {e}")))?,
    ))
}

/// Client TLS configuration accepting self-signed certs (TOFU; the app layer
/// enforces the pinned fingerprint).
pub fn client_tls_config() -> Result<Arc<rustls::ClientConfig>> {
    Ok(Arc::new(
        rustls::ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoVerify))
            .with_no_client_auth(),
    ))
}

#[derive(Default, Debug)]
struct NoVerify;

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> std::result::Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// A TLS stream over TCP with the peer certificate captured after the
/// handshake (used for fingerprint pinning).
pub struct TlsStream<C, S>
where
    C: DerefMut + Deref<Target = rustls::ConnectionCommon<S>>,
    S: rustls::SideData,
{
    inner: rustls::StreamOwned<C, TcpStream>,
    peer_cert: Option<CertificateDer<'static>>,
}

pub type ClientTls = TlsStream<rustls::ClientConnection, rustls::client::ClientConnectionData>;
pub type ServerTls = TlsStream<rustls::ServerConnection, rustls::server::ServerConnectionData>;

impl<C, S> TlsStream<C, S>
where
    C: DerefMut + Deref<Target = rustls::ConnectionCommon<S>>,
    S: rustls::SideData,
{
    pub fn peer_certificate(&self) -> Option<&CertificateDer<'static>> {
        self.peer_cert.as_ref()
    }

    pub fn peer_fingerprint(&self) -> Option<String> {
        self.peer_cert.as_ref().map(|c| fingerprint_of(c.as_ref()))
    }

    /// Adjust the underlying socket timeout (idle sessions vs pairing
    /// waiters need different budgets).
    pub fn set_socket_timeout(&mut self, dur: Duration) -> io::Result<()> {
        self.inner.get_mut().set_read_timeout(Some(dur))?;
        self.inner.get_mut().set_write_timeout(Some(dur))
    }

    pub fn write_line(&mut self, line: &str) -> io::Result<()> {
        self.inner.write_all(line.as_bytes())?;
        self.inner.write_all(b"\n")?;
        self.inner.flush()
    }

    pub fn read_line(&mut self) -> io::Result<Option<String>> {
        let mut out = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match self.inner.read(&mut byte) {
                Ok(0) => return Ok(None),
                Ok(_) => {
                    if byte[0] == b'\n' {
                        return Ok(Some(String::from_utf8_lossy(&out).into_owned()));
                    }
                    out.push(byte[0]);
                    if out.len() > 1 << 20 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "line too long",
                        ));
                    }
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "read timed out"));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// Drive the handshake to completion so peer certificates are available.
fn drive_handshake<Side>(
    conn: &mut rustls::ConnectionCommon<Side>,
    tcp: &mut TcpStream,
) -> io::Result<()> {
    while conn.is_handshaking() {
        conn.complete_io(tcp)?;
    }
    Ok(())
}

fn capture_peer<Side>(
    conn: &rustls::ConnectionCommon<Side>,
) -> Option<CertificateDer<'static>> {
    conn.peer_certificates().and_then(|cs| cs.first()).cloned()
}

/// Connect a TLS client to `addr:port` and handshake.
pub fn client_connect(
    addr: &str,
    port: u16,
    timeout: std::time::Duration,
) -> Result<ClientTls> {
    let tcp = TcpStream::connect((addr, port))
        .map_err(|e| Error::Ipc(format!("tcp connect {addr}:{port}: {e}")))?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let ip: std::net::IpAddr = addr
        .parse()
        .map_err(|_| Error::Ipc(format!("{addr} is not an IP address")))?;
    let server_name =
        rustls::pki_types::ServerName::try_from(ip)
            .map_err(|e| Error::Ipc(format!("bad server name: {e}")))?;
    let mut conn =
        rustls::ClientConnection::new(client_tls_config()?, server_name)
            .map_err(|e| Error::Ipc(format!("tls client: {e}")))?;
    let mut tcp = tcp;
    drive_handshake(&mut conn, &mut tcp)?;
    let peer_cert = capture_peer(&mut conn);
    debug!(addr, port, "tls client session up");
    Ok(TlsStream {
        inner: rustls::StreamOwned::new(conn, tcp),
        peer_cert,
    })
}

/// Accept one TLS client and handshake.
pub fn server_accept(
    tcp: TcpStream,
    config: &Arc<rustls::ServerConfig>,
    timeout: std::time::Duration,
) -> Result<ServerTls> {
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let mut tcp = tcp;
    let mut conn =
        rustls::ServerConnection::new(config.clone())
            .map_err(|e| Error::Ipc(format!("tls server: {e}")))?;
    drive_handshake(&mut conn, &mut tcp)?;
    let peer_cert = capture_peer(&mut conn);
    Ok(TlsStream {
        inner: rustls::StreamOwned::new(conn, tcp),
        peer_cert,
    })
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_stable_and_hex() {
        let (cert, _key) = generate("test-host").unwrap();
        let f1 = fingerprint_of(cert.as_ref());
        let f2 = fingerprint_of(cert.as_ref());
        assert_eq!(f1, f2);
        assert_eq!(f1.len(), 64);
        assert!(f1.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn identity_generation_persists() {
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var("HOME").ok();
        unsafe { std::env::set_var("HOME", tmp.path().to_str().unwrap()); }
        let (cert, _) = load_or_generate_identity("omarchy-a").unwrap();
        let f1 = fingerprint_of(cert.as_ref());
        let (cert2, _) = load_or_generate_identity("omarchy-a").unwrap();
        assert_eq!(f1, fingerprint_of(cert2.as_ref())); // loaded, not regenerated
        // persist round trip through PEM files
        let (c3, k3) = load().unwrap();
        let _ = (c3, k3);
        match prev {
            Some(p) => unsafe { std::env::set_var("HOME", p); },
            None => unsafe { std::env::remove_var("HOME"); },
        }
    }

    #[test]
    fn tls_handshake_exchanges_and_peer_cert() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (cert, key) = generate("omarchy-server").unwrap();
        let srv = server_tls_config(cert, key).unwrap();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv_cfg = srv.clone();
        let handle = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut stream = server_accept(tcp, &srv_cfg, std::time::Duration::from_secs(5)).unwrap();
            stream.write_line("hello-from-server").unwrap();
            let line = stream.read_line().unwrap();
            line // client did not present a TLS cert (pairing fingerprint
                // travels in the application Hello instead) — match on ping
        });

        let mut stream = client_connect("127.0.0.1", port, std::time::Duration::from_secs(5)).unwrap();
        stream.write_line("ping").unwrap();
        let line = stream.read_line().unwrap();
        assert_eq!(line.as_deref(), Some("hello-from-server"));
        let server_fp = stream.peer_fingerprint().expect("peer cert present");
        assert_eq!(server_fp.len(), 64);
        assert_eq!(handle.join().unwrap().as_deref(), Some("ping"));
    }
}