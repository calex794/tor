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
    pg(
        url,
        &format!(
            "INSERT INTO book_members(book_id,user_id,role,is_active,share_percent)
             VALUES({book},{to},'translator',TRUE,0),({book},{third},'translator',TRUE,0)"
        ),
    );
    let initial = [(from, 60), (to, 15), (third, 25)].map(|(user_id, share_percent)| {
        ShareAssignment {
            user_id,
            share_percent,
        }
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
    assert_eq!(pg(url, &count), "5", "three edits and two transfer notices");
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
            &format!("{count} AND n.recipient_user_id={to} AND n.body LIKE '%15%75%'")
        ),
        "1"
    );
}
