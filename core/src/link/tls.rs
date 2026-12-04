//! TLS 1.3 with certificate pinning. Each desktop has a self-signed identity
//! (ECDSA P-256) stored in its data dir; phones are trusted by the SHA-256 of
//! their certificate, recorded at pairing time.

use crate::error::{CoreError, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

/// Short, human-checkable form: first 8 bytes as AB:CD:…
pub fn short_fingerprint(fp: &str) -> String {
    fp.as_bytes()
        .chunks(2)
        .take(8)
        .map(|c| String::from_utf8_lossy(c).to_uppercase())
        .collect::<Vec<_>>()
        .join(":")
}

#[derive(Clone)]
pub struct Identity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

impl Identity {
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.cert_der)
    }

    pub fn generate(common_name: &str) -> Result<Self> {
        let key = rcgen::KeyPair::generate().map_err(CoreError::link)?;
        let mut params = rcgen::CertificateParams::new(vec!["droiddeck.local".to_string()]).map_err(CoreError::link)?;
        params.distinguished_name.push(rcgen::DnType::CommonName, common_name);
        params.distinguished_name.push(rcgen::DnType::OrganizationName, "DroidDeck");
        let cert = params.self_signed(&key).map_err(CoreError::link)?;
        Ok(Self { cert_der: cert.der().to_vec(), key_der: key.serialize_der() })
    }

    /// Load from `dir/identity.{crt,key}.der`, creating it on first run.
    pub fn load_or_create(dir: &Path, common_name: &str) -> Result<Self> {
        let c = dir.join("identity.crt.der");
        let k = dir.join("identity.key.der");
        // L9: a new identity breaks every pairing, so only make one when neither file
        // exists; any other read problem is an error, not a reason to start over.
        if c.exists() || k.exists() {
            let cert_der = std::fs::read(&c).map_err(|e| CoreError::link(format!("can't read {}: {e}", c.display())))?;
            let key_der = std::fs::read(&k).map_err(|e| CoreError::link(format!("can't read {}: {e}", k.display())))?;
            return Ok(Self { cert_der, key_der });
        }
        std::fs::create_dir_all(dir)?;
        let id = Self::generate(common_name)?;
        write_private(&k, &id.key_der)?;
        write_private(&c, &id.cert_der)?;
        Ok(id)
    }

    fn chain(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.cert_der.clone())]
    }

    fn key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_der.clone()))
    }
}

/// Accepts the server only if its leaf certificate hash is in the pinned set.
/// An empty pin set accepts anything but records the fingerprint (TOFU, used
/// only in tests).
#[derive(Debug)]
pub struct PinnedServerVerifier {
    pins: Vec<String>,
    algs: WebPkiSupportedAlgorithms,
    pub seen: Mutex<Option<String>>,
}

impl PinnedServerVerifier {
    pub fn new(pins: Vec<String>) -> Arc<Self> {
        Arc::new(Self { pins: pins.into_iter().map(|p| p.to_lowercase()).collect(), algs: provider().signature_verification_algorithms, seen: Mutex::new(None) })
    }
}

impl ServerCertVerifier for PinnedServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let fp = fingerprint(end_entity.as_ref());
        *self.seen.lock().unwrap() = Some(fp.clone());
        if self.pins.is_empty() || self.pins.iter().any(|p| p == &fp) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(format!("certificate {} is not paired", short_fingerprint(&fp))))
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

/// Server-side: require a client certificate but accept any (pairing records
/// it; the link server on the phone does its own pin check).
#[derive(Debug)]
pub struct AnyClientVerifier {
    algs: WebPkiSupportedAlgorithms,
}

impl AnyClientVerifier {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { algs: provider().signature_verification_algorithms })
    }
}

impl ClientCertVerifier for AnyClientVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, _end_entity: &CertificateDer<'_>, _intermediates: &[CertificateDer<'_>], _now: UnixTime) -> std::result::Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algs)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algs)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

pub fn client_config(id: &Identity, pins: Vec<String>) -> Result<(Arc<rustls::ClientConfig>, Arc<PinnedServerVerifier>)> {
    let verifier = PinnedServerVerifier::new(pins);
    let cfg = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_client_auth_cert(id.chain(), id.key())?;
    Ok((Arc::new(cfg), verifier))
}

pub fn server_config(id: &Identity) -> Result<Arc<rustls::ServerConfig>> {
    let cfg = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(AnyClientVerifier::new())
        .with_single_cert(id.chain(), id.key())?;
    Ok(Arc::new(cfg))
}

pub fn server_name() -> ServerName<'static> {
    ServerName::try_from("droiddeck.local").expect("valid name")
}

pub fn peer_fingerprint(conn: &rustls::CommonState) -> Option<String> {
    conn.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c.as_ref()))
}

/// Write through a temp file created 0600, then rename (L9).
fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
