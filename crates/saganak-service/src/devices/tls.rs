//! Who a device is and the TLS between two of them. Each device has an Ed25519 key that both ends of every connection
//! prove to hold (TLS 1.3 with raw public keys, RFC 7250); there are no certificates and no certificate authority.

use std::net::Ipv4Addr;
use std::sync::Arc;

use ring::rand::SystemRandom;
use ring::signature::Ed25519KeyPair;
use sha2::{Digest, Sha256};
use tokio_rustls::rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use tokio_rustls::rustls::client::{AlwaysResolvesClientRawPublicKeys, Resumption};
use tokio_rustls::rustls::crypto::ring::sign::any_eddsa_type;
use tokio_rustls::rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, verify_tls13_signature_with_raw_key};
use tokio_rustls::rustls::pki_types::{
    CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime,
};
use tokio_rustls::rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use tokio_rustls::rustls::server::{AlwaysResolvesServerRawPublicKeys, NoServerSessionStorage};
use tokio_rustls::rustls::sign::CertifiedKey;
use tokio_rustls::rustls::version::TLS13;
use tokio_rustls::rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, PeerIncompatible, ServerConfig,
    SignatureScheme,
};

use super::to_hex;

/// SHA-256 of a device's public key as TLS carries it, as 64 hex characters.
pub fn id_of(key: &[u8]) -> String {
    to_hex(&Sha256::digest(key))
}

/// Who is at the other end of a finished handshake.
pub fn peer_id(certs: Option<&[CertificateDer<'_>]>) -> Option<String> {
    match certs? {
        [key] => Some(id_of(key)),
        _ => None,
    }
}

/// How a connection names its server; no name is sent.
pub fn server_name(ip: Ipv4Addr) -> ServerName<'static> {
    ServerName::from(ip)
}

/// This device's key, ready to use. It has no `Debug`, so that the key can't end up in a log.
#[derive(Clone)]
pub struct Identity {
    key: Arc<CertifiedKey>,
    pub id: String,
}

impl Identity {
    /// A new key as PKCS#8.
    pub fn generate() -> Option<Vec<u8>> {
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).ok()?;
        Some(key.as_ref().to_vec())
    }

    pub fn load(pkcs8: &[u8]) -> Option<Self> {
        let key = any_eddsa_type(&PrivatePkcs8KeyDer::from(pkcs8)).ok()?;
        let public = key.public_key()?.as_ref().to_vec();
        Some(Self {
            id: id_of(&public),
            key: Arc::new(CertifiedKey::new(vec![CertificateDer::from(public)], key)),
        })
    }

    /// Takes any client that proves to hold its key; what it may do is decided from [`peer_id`].
    pub fn server(&self) -> Option<Arc<ServerConfig>> {
        let provider = provider();
        let mut config = ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&TLS13])
            .ok()?
            .with_client_cert_verifier(Arc::new(Keys::of(&provider, None)))
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::clone(&self.key))));
        // Every connection proves the keys anew.
        config.session_storage = Arc::new(NoServerSessionStorage {});
        config.send_tls13_tickets = 0;
        Some(Arc::new(config))
    }

    /// `expect` is the only device to talk to; `None` while pairing.
    pub fn client(&self, expect: Option<String>) -> Option<Arc<ClientConfig>> {
        let provider = provider();
        let mut config = ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&TLS13])
            .ok()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Keys::of(&provider, expect)))
            .with_client_cert_resolver(Arc::new(AlwaysResolvesClientRawPublicKeys::new(Arc::clone(&self.key))));
        config.resumption = Resumption::disabled();
        config.enable_sni = false;
        Some(Arc::new(config))
    }
}

fn provider() -> Arc<CryptoProvider> {
    #[allow(deprecated)]
    Arc::new(tokio_rustls::rustls::crypto::ring::default_provider())
}

/// Checks the other end's key instead of a certificate.
#[derive(Debug)]
struct Keys {
    expect: Option<String>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl Keys {
    fn of(provider: &CryptoProvider, expect: Option<String>) -> Self {
        Self {
            expect,
            algorithms: provider.signature_verification_algorithms,
        }
    }

    fn check(&self, key: &CertificateDer<'_>, more: &[CertificateDer<'_>]) -> Result<(), Error> {
        let known = more.is_empty() && self.expect.as_ref().is_none_or(|e| *e == id_of(key));
        known
            .then_some(())
            .ok_or_else(|| CertificateError::ApplicationVerificationFailure.into())
    }

    fn signed(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        if signature.scheme != SignatureScheme::ED25519 {
            return Err(CertificateError::BadSignature.into());
        }
        let key = SubjectPublicKeyInfoDer::from(key.as_ref());
        verify_tls13_signature_with_raw_key(message, &key, signature, &self.algorithms)
    }
}

fn no_tls12() -> Error {
    PeerIncompatible::Tls12NotOffered.into()
}

impl ServerCertVerifier for Keys {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check(end_entity, intermediates)
            .map(|()| ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(no_tls12())
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

impl ClientCertVerifier for Keys {
    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.check(end_entity, intermediates)
            .map(|()| ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(no_tls12())
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.signed(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::{TlsAcceptor, TlsConnector};

    use super::*;

    fn device() -> Identity {
        Identity::load(&Identity::generate().unwrap()).unwrap()
    }

    /// Connects the two and sends a byte each way; what each end learnt of the other.
    async fn meet(server: Arc<ServerConfig>, client: Arc<ClientConfig>) -> (io::Result<String>, io::Result<String>) {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let accept = async move {
            let mut tls = TlsAcceptor::from(server).accept(a).await?;
            let id = peer_id(tls.get_ref().1.peer_certificates()).unwrap_or_default();
            tls.write_all(b"x").await?;
            tls.flush().await?;
            let _ = tls.read_u8().await;
            io::Result::Ok(id)
        };
        let connect = async move {
            let mut tls = TlsConnector::from(client)
                .connect(server_name(Ipv4Addr::LOCALHOST), b)
                .await?;
            tls.read_u8().await?;
            let id = peer_id(tls.get_ref().1.peer_certificates()).unwrap_or_default();
            tls.shutdown().await?;
            io::Result::Ok(id)
        };
        tokio::time::timeout(Duration::from_secs(10), async { tokio::join!(accept, connect) })
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn both_ends_learn_who_the_other_is() {
        let (a, b) = (device(), device());
        assert_ne!(a.id, b.id);
        assert_eq!(a.id.len(), 64);
        for expect in [None, Some(a.id.clone())] {
            let (at_a, at_b) = meet(a.server().unwrap(), b.client(expect).unwrap()).await;
            assert_eq!((at_a.unwrap(), at_b.unwrap()), (b.id.clone(), a.id.clone()));
        }
    }

    #[tokio::test]
    async fn another_devices_key_ends_the_connection() {
        let (a, b, other) = (device(), device(), device());
        let (at_a, at_b) = meet(a.server().unwrap(), b.client(Some(other.id)).unwrap()).await;
        assert!(at_a.is_err() && at_b.is_err());
    }

    #[tokio::test]
    async fn a_client_has_to_show_and_prove_its_key() {
        let (a, b, other) = (device(), device(), device());
        let without = {
            let provider = provider();
            ClientConfig::builder_with_provider(Arc::clone(&provider))
                .with_protocol_versions(&[&TLS13])
                .unwrap()
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(Keys::of(&provider, None)))
                .with_no_client_auth()
        };
        let (at_a, at_b) = meet(a.server().unwrap(), Arc::new(without)).await;
        assert!(at_a.is_err() && at_b.is_err());

        let public = b.key.cert.clone();
        let stolen = Identity {
            id: b.id.clone(),
            key: Arc::new(CertifiedKey::new(public, Arc::clone(&other.key.key))),
        };
        let (at_a, at_b) = meet(a.server().unwrap(), stolen.client(None).unwrap()).await;
        assert!(at_a.is_err() && at_b.is_err());
        let (at_b, at_other) = meet(stolen.server().unwrap(), other.client(Some(b.id)).unwrap()).await;
        assert!(at_b.is_err() && at_other.is_err());
    }
}
