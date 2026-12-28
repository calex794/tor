//! Actual support DATA from the common dispatcher, no operator probe.
use super::*;
use tokio::sync::watch;

#[derive(Clone, Copy)]
pub enum SupportReply {
    Accepted,
    LostAcknowledgement,
    NoData,
    HoldAcknowledgement,
}

pub struct SupportFixture {
    address: SocketAddr,
    server: JoinHandle<String>,
    observed: watch::Receiver<Option<String>>,
}

impl SupportFixture {
    pub async fn start(recipient: String, reply: SupportReply) -> Self {
        Self::start_with_credentials(recipient, reply, b"\0ci-profile-access\0ci-profile-secret")
            .await
    }

    /// The existing managed HTTP activation fixture uses public ci-user/ci-only.
    pub async fn start_managed(recipient: String, reply: SupportReply) -> Self {
        Self::start_with_credentials(recipient, reply, b"\0ci-user\0ci-only").await
    }

    async fn start_with_credentials(
        recipient: String,
        reply: SupportReply,
        credentials: &'static [u8],
    ) -> Self {
        assert!(super::super::mailbox(&recipient).is_some());
        assert!(recipient.ends_with("@example.invalid"));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let acceptor = acceptor();
        let (seen, observed) = watch::channel(None);
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let socket = acceptor.accept(socket).await.unwrap();
            let mut stream = BufStream::new(socket);
            let expected = format!("AUTH PLAIN {}", STANDARD.encode(credentials));
            authenticate_expected(&mut stream, &expected).await;
            if matches!(reply, SupportReply::NoData) {
                expect_close(&mut stream).await;
                drop(stream);
                no_more_connections(&listener).await;
                return String::new();
            }
            let data = receive_data(&mut stream, &recipient).await;
            let marker = data
                .lines()
                .find_map(|line| line.strip_prefix("Message-ID: "))
                .unwrap()
                .to_owned();
            assert!(crate::domain::postbox::marker_token(&marker).is_some());
            let (headers, encoded) = data.split_once("\r\n\r\n").unwrap();
            assert!(headers.contains("Content-Transfer-Encoding: base64"));
            let encoded: String = encoded.split_ascii_whitespace().collect();
            let body = String::from_utf8(STANDARD.decode(encoded).unwrap()).unwrap();
            assert_eq!(body.matches("https://").count(), 1);
            assert!(body.contains("https://books.example/support"));
            assert!(!body.contains("PRIVATE SUPPORT FIXTURE"));
            assert!(!body.contains("reset-password"));
            assert!(!body.contains("confirm-email"));
            seen.send_replace(Some(marker.clone()));
            if matches!(reply, SupportReply::HoldAcknowledgement) {
                // Keep DATA unacknowledged until the worker future is dropped.
                expect_close(&mut stream).await;
            }
            if matches!(reply, SupportReply::Accepted) {
                respond(
                    &mut stream,
                    b"250 2.6.0 OK: queued as ci-support-worker\r\n",
                )
                .await;
            }
            // In LostAcknowledgement, all DATA was received, but the
            // client sees no final SMTP status. Never return a false 250.
            drop(stream);
            no_more_connections(&listener).await;
            marker
        });
        Self {
            address,
            server,
            observed,
        }
    }

    pub async fn scope<T>(&self, future: impl Future<Output = T>) -> T {
        ENDPOINT.scope(self.address, future).await
    }

    pub async fn wait_data(&self) -> String {
        let mut observed = self.observed.clone();
        tokio::time::timeout(Duration::from_secs(8), async move {
            loop {
                if let Some(marker) = observed.borrow_and_update().clone() {
                    return marker;
                }
                observed.changed().await.unwrap();
            }
        })
        .await
        .unwrap()
    }

    pub async fn finish(mut self) -> String {
        tokio::time::timeout(Duration::from_secs(8), &mut self.server)
            .await
            .unwrap()
            .unwrap()
    }
}

impl Drop for SupportFixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn expect_close<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut BufStream<S>,
) {
    let mut command = String::new();
    let result = tokio::time::timeout(Duration::from_secs(8), stream.read_line(&mut command))
        .await
        .unwrap();
    match result {
        Ok(0) => {}
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
            ) =>
        {
            assert!(command.is_empty());
        }
        Ok(_) if command == "QUIT\r\n" => {
            respond(stream, b"221 Bye\r\n").await;
        }
        _ => panic!("unexpected SMTP operation after cancellation"),
    }
}
