//! Actual support DATA from the common dispatcher, no operator probe.
use super::*;

#[derive(Clone, Copy)]
pub enum SupportReply {
    Accepted,
    LostAcknowledgement,
}

pub struct SupportFixture {
    address: SocketAddr,
    server: JoinHandle<String>,
}

impl SupportFixture {
    pub async fn start(recipient: String, reply: SupportReply) -> Self {
        assert!(super::super::mailbox(&recipient).is_some());
        assert!(recipient.ends_with("@example.invalid"));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let acceptor = acceptor();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let socket = acceptor.accept(socket).await.unwrap();
            let mut stream = BufStream::new(socket);
            // The disposable PostgreSQL profile fixture uses these credentials.
            let expected = format!(
                "AUTH PLAIN {}",
                STANDARD.encode(b"\0ci-profile-access\0ci-profile-secret")
            );
            authenticate_expected(&mut stream, &expected).await;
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
        Self { address, server }
    }

    pub async fn scope<T>(&self, future: impl Future<Output = T>) -> T {
        ENDPOINT.scope(self.address, future).await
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
