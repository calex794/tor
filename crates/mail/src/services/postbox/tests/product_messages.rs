//! Product MIME as actually received over the existing authenticated SMTPS fixture.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};

fn subject_header(wire: &str) -> String {
    let (headers, _) = wire.split_once("\r\n\r\n").unwrap();
    let mut subject = String::new();
    let mut collecting = false;
    for line in headers.lines() {
        if let Some(value) = line.strip_prefix("Subject:") {
            assert!(subject.is_empty(), "duplicate subject");
            subject.push_str(value.trim());
            collecting = true;
        } else if collecting && (line.starts_with(' ') || line.starts_with('\t')) {
            subject.push(' ');
            subject.push_str(line.trim());
        } else {
            collecting = false;
        }
    }
    assert!(!subject.is_empty());
    subject
}

fn decoded_body(wire: &str) -> String {
    let (headers, encoded) = wire.split_once("\r\n\r\n").unwrap();
    assert!(headers
        .to_ascii_lowercase()
        .contains("content-type: text/plain"));
    assert!(headers.contains("Content-Transfer-Encoding: base64"));
    assert_eq!(
        headers
            .lines()
            .filter(|line| line.starts_with("Message-ID:"))
            .count(),
        1
    );
    assert!(!headers.lines().any(|line| line.starts_with("Bcc:")));
    let joined: String = encoded.split_ascii_whitespace().collect();
    String::from_utf8(STANDARD.decode(joined).unwrap())
        .unwrap()
        .replace("\r\n", "\n")
}

async fn submit_product(
    transport: &PostboxTransport,
    message: PreparedPostboxMessage,
    subject: &str,
    reply: Reply,
    check_body: impl FnOnce(&str) + Send + 'static,
) -> (Submission, bool) {
    // Pin the product's human-readable subject independently of its template.
    // The common MIME encoder may fold or encode non-ASCII header words.
    let reference = transport
        .prepare("reader@example.com", subject, "unused", &marker())
        .unwrap();
    let reference = String::from_utf8(reference.message.formatted()).unwrap();
    let expected_subject = subject_header(&reference);
    let (address, server) = loopback(reply, move |wire| {
        assert_eq!(subject_header(wire), expected_subject);
        check_body(&decoded_body(wire));
    })
    .await;
    let connection = transport
        .connect_at(address, &credentials(), Duration::from_secs(3))
        .await
        .unwrap();
    let limit = if matches!(reply, Reply::Stall) {
        Duration::from_millis(150)
    } else {
        Duration::from_secs(3)
    };
    let result = connection.submit_with_limit(message, limit).await;
    let reached_data = timeout(Duration::from_secs(4), server)
        .await
        .unwrap()
        .unwrap();
    (result, reached_data)
}

#[tokio::test]
async fn support_notification_mime_and_terminal_smtp_outcomes() {
    let transport = transport("localhost");
    let origin = ResetOrigin::new("https://books.example:443").unwrap();
    let cases = [
        (
            Reply::Accept,
            Submission::Accepted {
                provider_message_id: Some("receipt-123".to_owned()),
            },
            true,
        ),
        (
            Reply::AcceptWithoutId,
            Submission::Accepted {
                provider_message_id: None,
            },
            true,
        ),
        (
            Reply::TemporaryRecipient,
            Submission::TemporaryRejected,
            false,
        ),
        (Reply::PermanentData, Submission::PermanentRejected, true),
        (Reply::LostAck, Submission::Uncertain, true),
        (Reply::Stall, Submission::Uncertain, true),
    ];
    for (reply, expected, reaches_data) in cases {
        let message = transport
            .prepare_support_reply_message(&origin, "reader@example.com", &marker())
            .unwrap();
        let (actual, received) = submit_product(
            &transport,
            message,
            "NEwBOO — ответ службы поддержки",
            reply,
            |body| {
                assert_eq!(
                    body.trim_end_matches('\n'),
                    "Служба поддержки NEwBOO ответила на ваше обращение.\n\n\
                     Чтобы прочитать ответ, откройте страницу поддержки и войдите в свою учётную запись:\n\n\
                     https://books.example:443/support\n\n\
                     Текст обращения и ответа доступен только на сайте."
                );
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(received, reaches_data);
    }
}

#[tokio::test]
async fn registration_and_reset_keep_distinct_product_mime_on_same_transport() {
    let transport = transport("localhost");
    let origin = ResetOrigin::new("https://books.example").unwrap();
    let token = "A".repeat(43);
    let cases = [
        (
            transport
                .prepare_reset_message(&origin, "reader@example.com", &token, &marker())
                .unwrap(),
            "NEwBOO — восстановление пароля",
            "/reset-password#",
            "/confirm-email",
            1,
        ),
        (
            transport
                .prepare_registration_message(&origin, "reader@example.com", &token, &marker())
                .unwrap(),
            "NEwBOO — подтверждение электронной почты",
            "/confirm-email#",
            "/reset-password",
            2,
        ),
    ];
    for (message, subject, path, forbidden, proof_count) in cases {
        let proof = token.clone();
        let expected = format!("https://books.example{path}{proof}");
        let (result, received) =
            submit_product(&transport, message, subject, Reply::Accept, move |body| {
                assert!(body.contains(&expected));
                assert_eq!(body.matches(&proof).count(), proof_count);
                assert_eq!(body.matches("https://").count(), 1);
                assert!(!body.contains(forbidden));
                assert!(!body.contains("/support"));
            })
            .await;
        assert!(received);
        assert_eq!(result.terminal_outcome(), MailOutcome::Accepted);
        assert_eq!(result.accepted_id(), Some("receipt-123"));
    }
}
