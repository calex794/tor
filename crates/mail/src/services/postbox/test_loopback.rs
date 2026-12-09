//! Compile-only, task-scoped, loopback-only SMTP acceptance fixture.
//! No environment/HTTP setting can select this endpoint; normal builds
//! contain neither the fixture nor the trust root.
use super::{ConfigurationError, PostboxTransport, TlsParameters, TlsVersion};
use base64::{engine::general_purpose::STANDARD, Engine};
use lettre::{
    transport::smtp::client::{Certificate, CertificateStore},
    Address,
};
use std::{future::Future, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufStream},
    net::TcpListener,
    task::JoinHandle,
};
use tokio_rustls::{
    rustls::{
        self,
        pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
        ServerConfig,
    },
    TlsAcceptor,
};

const CA: &[u8] = include_bytes!("fixtures/ca.pem");
const CERT: &[u8] = include_bytes!("fixtures/localhost.pem");
const KEY: &[u8] = include_bytes!("fixtures/localhost-test-key.pem");

tokio::task_local! {
    static ENDPOINT: SocketAddr;
}

pub(super) fn endpoint() -> Option<SocketAddr> {
    ENDPOINT.try_with(|address| *address).ok()
}

pub(super) fn transport(
    sender: Address,
    address: SocketAddr,
) -> Result<PostboxTransport, ConfigurationError> {
    if !address.ip().is_loopback() {
        return Err(ConfigurationError::TlsUnavailable);
    }
    let root = Certificate::from_pem(CA).map_err(|_| ConfigurationError::TlsUnavailable)?;
    let tls = TlsParameters::builder("localhost".to_owned())
        .certificate_store(CertificateStore::None)
        .add_root_certificate(root)
        .set_min_tls_version(TlsVersion::Tlsv12)
        .build_rustls()
        .map_err(|_| ConfigurationError::TlsUnavailable)?;
    Ok(PostboxTransport {
        sender,
        tls,
        fixture: Some(address),
    })
}

fn acceptor() -> TlsAcceptor {
    let key = PrivateKeyDer::from_pem_slice(KEY).unwrap();
    let cert = CertificateDer::from_pem_slice(CERT).unwrap();
    let config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap();
    TlsAcceptor::from(Arc::new(config))
}

async fn probe_once(listener: &TcpListener, acceptor: &TlsAcceptor) {
    let (socket, _) = listener.accept().await.unwrap();
    let socket = acceptor.accept(socket).await.unwrap();
    let mut probe = BufStream::new(socket);
    authenticate(&mut probe).await;
    assert_eq!(line(&mut probe).await, "NOOP\r\n");
    respond(&mut probe, b"250 2.0.0 OK\r\n").await;
}

async fn no_more_connections(listener: &TcpListener) {
    assert!(
        tokio::time::timeout(Duration::from_millis(250), listener.accept())
            .await
            .is_err()
    );
}

/// Captured from the actual SMTP DATA, not from PostgreSQL or the signer.
pub struct ReceivedTest {
    pub marker: String,
    pub delivery_code: String,
}

/// The fixture owns its randomly assigned loopback port and cannot be
/// constructed from an arbitrary address. Exactly one probe and one DATA.
pub struct Fixture {
    address: SocketAddr,
    server: JoinHandle<ReceivedTest>,
}

impl Fixture {
    pub async fn start(recipient: String) -> Self {
        assert!(super::mailbox(&recipient).is_some());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let acceptor = acceptor();
        let server = tokio::spawn(async move {
            probe_once(&listener, &acceptor).await;

            let (socket, _) = listener.accept().await.unwrap();
            let socket = acceptor.accept(socket).await.unwrap();
            let mut send = BufStream::new(socket);
            authenticate(&mut send).await;
            let data = receive_data(&mut send, &recipient).await;
            assert!(data.contains("Subject: TOR: test of system mail"));
            assert!(data.contains("Content-Transfer-Encoding: base64"));
            let marker = data
                .lines()
                .find_map(|line| line.strip_prefix("Message-ID: "))
                .unwrap()
                .to_owned();
            let marker_token = crate::domain::postbox::marker_token(&marker).unwrap();
            let (_, body) = data.split_once("\r\n\r\n").unwrap();
            let encoded: String = body.lines().collect();
            let decoded = String::from_utf8(STANDARD.decode(encoded).unwrap()).unwrap();
            let delivery_code = decoded
                .lines()
                .find_map(|line| line.strip_prefix("Delivery code: "))
                .unwrap()
                .to_owned();
            assert_eq!(delivery_code.len(), 64);
            assert!(delivery_code.bytes().all(|b| b.is_ascii_hexdigit()));
            assert_ne!(delivery_code, marker_token);
            respond(
                &mut send,
                b"250 2.6.0 OK: queued as ci-loopback-receipt\r\n",
            )
            .await;
            drop(send);
            // Any unexpected third connection (including replay) fails.
            no_more_connections(&listener).await;
            ReceivedTest {
                marker,
                delivery_code,
            }
        });
        Self { address, server }
    }

    /// The scoped future and its inline children alone see the test endpoint.
    pub async fn scope<T>(&self, future: impl Future<Output = T>) -> T {
        ENDPOINT.scope(self.address, future).await
    }

    pub async fn finish(self) -> String {
        self.finish_with_code().await.marker
    }

    pub async fn finish_with_code(mut self) -> ReceivedTest {
        tokio::time::timeout(Duration::from_secs(8), &mut self.server)
            .await
            .unwrap()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// A separate endpoint for the subsequent activation: AUTH/NOOP only,
/// never a DATA operation. All negative confirmation requests use its scope.
pub struct ProbeFixture {
    address: SocketAddr,
    server: JoinHandle<()>,
}

impl ProbeFixture {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let acceptor = acceptor();
        let server = tokio::spawn(async move {
            probe_once(&listener, &acceptor).await;
            no_more_connections(&listener).await;
        });
        Self { address, server }
    }

    pub async fn scope<T>(&self, future: impl Future<Output = T>) -> T {
        ENDPOINT.scope(self.address, future).await
    }

    pub async fn finish(mut self) {
        tokio::time::timeout(Duration::from_secs(8), &mut self.server)
            .await
            .unwrap()
            .unwrap();
    }
}

impl Drop for ProbeFixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn receive_data<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
    recipient: &str,
) -> String {
    assert!(line(stream)
        .await
        .starts_with("MAIL FROM:<sender@example.invalid>"));
    respond(stream, b"250 2.1.0 OK\r\n").await;
    let expected = format!("RCPT TO:<{recipient}>");
    assert!(line(stream).await.starts_with(&expected));
    respond(stream, b"250 2.1.5 OK\r\n").await;
    assert_eq!(line(stream).await, "DATA\r\n");
    respond(stream, b"354 End data with dot\r\n").await;
    let mut data = String::new();
    loop {
        let next = line(stream).await;
        assert!(!next.is_empty());
        if next == ".\r\n" {
            break;
        }
        data.push_str(&next);
        assert!(data.len() < 16384);
    }
    data
}

mod dispatch;
mod registration;
pub use dispatch::{SupportFixture, SupportReply};
pub use registration::RegistrationFixture;

async fn line<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
) -> String {
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    line
}

async fn respond<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
    bytes: &[u8],
) {
    stream.write_all(bytes).await.unwrap();
    stream.flush().await.unwrap();
}

async fn authenticate<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
) {
    authenticate_expected(stream, "AUTH PLAIN AGNpLXVzZXIAY2ktb25seQ==").await;
}

async fn authenticate_expected<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
    expected: &str,
) {
    respond(stream, b"220 localhost ESMTP\r\n").await;
    assert!(line(stream).await.starts_with("EHLO "));
    respond(stream, b"250-localhost\r\n250 AUTH PLAIN\r\n").await;
    let auth = line(stream).await;
    // Public, disposable fixture credentials only.
    assert_eq!(auth.trim_end(), expected);
    respond(stream, b"235 2.7.0 Authenticated\r\n").await;
}
