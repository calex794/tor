//! One real registration DATA exchange, scoped to synthetic mail only.
use super::*;
use zeroize::Zeroizing;

pub struct RegistrationFixture {
    address: SocketAddr,
    server: JoinHandle<Zeroizing<String>>,
}

impl RegistrationFixture {
    pub async fn start(recipient: String) -> Self {
        assert!(super::super::mailbox(&recipient).is_some());
        assert!(recipient.ends_with("@example.invalid"));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let acceptor = acceptor();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(socket).await.unwrap();
            let mut stream = BufStream::new(tls);
            let auth = format!("AUTH PLAIN {}", STANDARD.encode(b"\0ci-user\0ci-only"));
            authenticate_expected(&mut stream, &auth).await;
            let data = Zeroizing::new(receive_data(&mut stream, &recipient).await);
            let (headers, encoded) = data.split_once("\r\n\r\n").unwrap();
            assert!(headers.contains("Content-Transfer-Encoding: base64"));
            let encoded: Zeroizing<String> = Zeroizing::new(encoded.lines().collect());
            let bytes = STANDARD
                .decode(encoded.as_bytes())
                .expect("valid SMTP encoding");
            let body = Zeroizing::new(String::from_utf8(bytes).expect("valid SMTP text"));
            let mut links = body
                .lines()
                .filter_map(|line| line.strip_prefix("https://books.example/confirm-email#"));
            let proof = links.next().expect("registration fragment");
            assert!(links.next().is_none());
            assert!(
                proof.len() == 43
                    && proof
                        .bytes()
                        .all(|b| { b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') })
            );
            assert!(!body.contains("reset-password"));
            let proof = Zeroizing::new(proof.to_owned());
            respond(
                &mut stream,
                b"250 2.6.0 OK: queued as ci-registration-resend\r\n",
            )
            .await;
            drop(stream);
            no_more_connections(&listener).await;
            proof
        });
        Self { address, server }
    }

    pub async fn scope<T>(&self, future: impl Future<Output = T>) -> T {
        ENDPOINT.scope(self.address, future).await
    }

    pub async fn finish(mut self) -> Zeroizing<String> {
        tokio::time::timeout(Duration::from_secs(8), &mut self.server)
            .await
            .unwrap()
            .unwrap()
    }
}

impl Drop for RegistrationFixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}
