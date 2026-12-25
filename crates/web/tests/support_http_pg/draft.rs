use super::*;

pub(super) async fn assert_no_empty_ticket(
    app: &Router,
    url: &str,
    guest: &str,
    csrf: &str,
) {
    let capability = guest
        .split("; ")
        .find_map(|c| c.strip_prefix("tor-dev-support="))
        .unwrap();
    let guest_hash = session_token_digest(&format!("tor-support:{capability}"));
    for path in [
        "/support",
        "/support/widget",
        "/support/messages?after_id=0",
        "/api/v1/support/tickets",
    ] {
        assert_eq!(
            call(app, "GET", path, guest, "", ORIGIN).await.status(),
            StatusCode::OK
        );
    }
    for body in [
        "",
        "%20%20%20",
        "short",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    ] {
        let invalid = format!("csrf_token={csrf}&body={body}");
        assert_eq!(
            call(app, "POST", "/support/messages", guest, &invalid, ORIGIN)
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        json_call(app, guest, csrf, &"Q".repeat(43), r#"{"message":"short"}"#)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let empty = pg(
        url,
        format!(
            "SELECT count(*) FROM support_conversations WHERE guest_identity_hash=decode('{}','hex')",
            hex::encode(guest_hash)
        ),
    )
    .await;
    assert_eq!(
        empty, "0",
        "GET and rejected sends must not create support tickets"
    );
}
