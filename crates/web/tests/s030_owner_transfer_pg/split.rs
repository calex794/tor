use super::*;
use tor_social::repositories::notifications::PgNotifications;

pub(super) async fn prepare(
    accounts: &PgAccounts,
    from_session: &str,
    url: &str,
    book: i64,
    from: i64,
    to: i64,
) {
    let unique = stamp();
    let hash = hash_password(PASSWORD).unwrap();
    // A recipient already participating keeps their own share. Other
    // translators must retain their original percentage after the transfer.
    let (third, _) = user(
        accounts,
        &format!("s030-third-{unique}@example.invalid"),
        &format!("S030Third{unique}"),
        &hash,
    )
    .await;
    let (zero, _) = user(
        accounts,
        &format!("s030-zero-{unique}@example.invalid"),
        &format!("S030Zero{unique}"),
        &hash,
    )
    .await;
    pg(
        url,
        &format!(
            "INSERT INTO book_members(book_id,user_id,role,is_active,share_percent)
             VALUES({book},{to},'translator',TRUE,0),({book},{third},'translator',TRUE,0),
                   ({book},{zero},'translator',TRUE,0)"
        ),
    );
    let initial =
        [(from, 60), (to, 15), (third, 25)].map(|(user_id, share_percent)| ShareAssignment {
            user_id,
            share_percent,
        });
    let store = PgRevenueShares::new(accounts.pool().clone());
    assert!(store
        .replace_schedule_in_session(from, book, 1, &initial, "setup", &[0; 32])
        .await
        .is_err());
    let session = session_token_digest(from_session);
    assert_eq!(
        store
            .replace_schedule_in_session(from, book, 1, &initial, "setup", &session)
            .await
            .unwrap(),
        2
    );
}

pub(super) async fn assert_receipts(
    accounts: &PgAccounts,
    url: &str,
    book: i64,
    from: i64,
    to: i64,
) {
    let notices = PgNotifications::new(accounts.pool().clone());
    let count = format!(
        "SELECT count(*) FROM user_notifications n
         JOIN outbox_events e ON e.id=n.source_event_id
         WHERE e.aggregate_id={book} AND n.kind='book_finance'"
    );
    for _ in 0..20 {
        if notices.deliver_pending(100).await.unwrap() == 0 {
            break;
        }
    }
    assert_eq!(
        pg(url, &count),
        "7",
        "three edits and four transfer notices"
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "{count} AND e.event_type='book.owner.transferred'
                 AND n.recipient_user_id IN ({from},{to})"
            )
        ),
        "2"
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "{count} AND e.event_type='book.owner.transferred'
                 AND n.recipient_user_id NOT IN ({from},{to})
                 AND n.title='Изменился владелец книги'"
            )
        ),
        "2",
        "unchanged-share and zero-share participants also receive a transfer notice"
    );
    assert_eq!(
        pg(
            url,
            &format!("{count} AND n.recipient_user_id={to} AND n.body LIKE '%15%75%'")
        ),
        "1"
    );
}

pub(super) async fn assert_blocked_finance(
    accounts: &PgAccounts,
    url: &str,
    book: i64,
    from: i64,
    credentials: (&str, &str, &str),
) {
    let (recipient_name, from_session, token) = credentials;
    let pool = accounts.pool();
    let owner_service = PgOwnerTransfer::new(pool.clone());
    pg(
        url,
        &format!("UPDATE books SET visibility_status='blocked' WHERE id={book}"),
    );
    assert!(owner_service.settings(from, book).await.unwrap().is_none());
    assert_eq!(
        owner_service
            .transfer(
                from,
                book,
                expected_owner(from, book),
                recipient_name,
                &session_token_digest(from_session),
                token,
            )
            .await,
        Err(AuthorError::Forbidden)
    );
    let blocked_shares = [ShareAssignment {
        user_id: from,
        share_percent: 100,
    }];
    assert_eq!(
        PgRevenueShares::new(pool.clone())
            .replace_schedule_in_session(
                from,
                book,
                2,
                &blocked_shares,
                "blocked",
                &session_token_digest(from_session),
            )
            .await,
        Err(tor_books::domain::shares::RevenueShareError::Forbidden)
    );
    assert_eq!(
        pg(
            url,
            &format!("SELECT current_revision FROM revenue_share_states WHERE book_id={book}")
        ),
        "2"
    );
    pg(
        url,
        &format!("UPDATE books SET visibility_status='hidden' WHERE id={book}"),
    );
    assert!(owner_service.settings(from, book).await.unwrap().is_some());
}
