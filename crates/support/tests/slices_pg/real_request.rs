use super::*;

#[tokio::test]
#[ignore = "isolated TEST_DATABASE_URL ending /tor_ci"]
async fn e_11_only_valid_messages_create_tickets_and_legacy_empty_rows_are_hidden() {
    let (pool, users) = fixture().await;
    let service = SupportService::new(PgSupport::new(pool.clone()));
    let hash = guest(users[0]);
    let g = Requester::Guest(hash);
    let u = Requester::User {
        id: users[0],
        guest: None,
    };
    for who in [&g, &u] {
        for _ in 0..3 {
            let page = service.messages(who, None, None, 100).await.unwrap();
            assert!(page.is_draft());
            assert!(page.messages.is_empty());
        }
        for body in [
            " ".repeat(100),
            "я".repeat(49),
            format!("a{}b", " ".repeat(100)),
        ] {
            assert_eq!(
                service.send(who, &body, None).await,
                Err(SupportError::Invalid)
            );
            assert_eq!(
                service.json_send(who, &body, &"Q".repeat(43)).await,
                Err(SupportError::Invalid)
            );
        }
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM support_conversations WHERE requester_user_id=$1 OR guest_identity_hash=$2",
    )
    .bind(users[0])
    .bind(hash.as_slice())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0);

    let legacy: i64 = sqlx::query_scalar(
        "INSERT INTO support_conversations(requester_user_id) VALUES($1) RETURNING id",
    )
    .bind(users[0])
    .fetch_one(&pool)
    .await
    .unwrap();
    let actor = admin(users[2], true);
    assert!(service
        .messages(&u, None, None, 100)
        .await
        .unwrap()
        .is_draft());
    assert!(!service
        .admin_chats(actor, None, 200)
        .await
        .unwrap()
        .iter()
        .any(|c| c.id == legacy));
    assert_eq!(
        service
            .admin_messages(actor, legacy, None, None, 100)
            .await
            .err(),
        Some(SupportError::NotFound)
    );
    assert_eq!(
        service
            .admin_set_closed(actor, legacy, true, 0, "empty-close")
            .await,
        Err(SupportError::NotFound)
    );
    assert_eq!(
        service
            .admin_send(actor, legacy, "No", None, "empty-reply")
            .await,
        Err(SupportError::NotFound)
    );
    let body = "я".repeat(50);
    let message = service.send(&u, &body, Some("first")).await.unwrap();
    let real = service.messages(&u, None, None, 100).await.unwrap();
    assert_eq!(real.chat.id, legacy);
    assert_eq!(real.messages, vec![message]);
    assert!(!real.is_draft());
    let tail = service
        .messages(&u, Some(real.messages[0].id), None, 100)
        .await
        .unwrap();
    assert!(tail.messages.is_empty());
    assert!(!tail.is_draft(), "empty cursor page is not an empty ticket");
    assert_eq!(
        service
            .admin_send(actor, legacy, "Да", Some("reply"), "reply")
            .await
            .unwrap()
            .body,
        "Да"
    );
    sqlx::query("DELETE FROM users WHERE id=ANY($1)")
        .bind(&users)
        .execute(&pool)
        .await
        .unwrap();
}
