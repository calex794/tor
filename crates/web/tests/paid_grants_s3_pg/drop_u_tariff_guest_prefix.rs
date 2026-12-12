//! Real same-edition guest derivative after a terminal preparation event.
use super::*;
use crate::opening_retains_purchase::drop_u_current_encrypted::fixture_policy_fence;
use tor_books::repositories::{guest_prefix::PgGuestPrefix, paid_storage::ManualTariffChange};
use tor_contracts::guest_prefix::GuestPrefix;
use tor_reading::repositories::PgReader;
use tor_web::paid_author_publish::switch_verified_manual_tariff;

fn snapshot(url: &str, chapter: i64, version: i64) -> String {
    pg(
        url,
        &format!(
            "SELECT row_to_json(g)::text FROM chapter_version_guest_prefixes g
             WHERE chapter_id={chapter} AND version_id={version}"
        ),
    )
}

fn events(url: &str, chapter: i64) -> String {
    pg(
        url,
        &format!(
            "SELECT COALESCE(jsonb_agg(to_jsonb(e) ORDER BY e.dedupe_key),'[]'::jsonb)::text
             FROM outbox_events e WHERE event_type='GuestPrefixPrepare' AND aggregate_id={chapter}"
        ),
    )
}

pub(super) async fn verify(
    url: &str,
    member: &EncryptedPackMember,
    source: &PgSelectedChapterSource<S3PrivateStore>,
    first: bool,
) {
    let chapter = member.pinned.chapter_id.get();
    let version = member.pinned.version_id.get();
    let book = scalar(
        url,
        &format!("SELECT book_id FROM chapters WHERE id={chapter}"),
    );
    let owner = scalar(
        url,
        &format!("SELECT owner_user_id FROM books WHERE id={book}"),
    );
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let books = PgPaidStorage::new(pool.clone());
    let reader = PgReader::new(pool.clone());
    let prefix = PgGuestPrefix::new(pool);
    fixture_policy_fence(Some(book));
    pg(
        url,
        &format!(
            "UPDATE books SET guest_read_mode='login_preview',guest_preview_percent=50,
             guest_open_through_chapter_no=0,guest_policy_revision=guest_policy_revision+1
             WHERE id={book}"
        ),
    );
    let revision = scalar(
        url,
        &format!("SELECT guest_policy_revision FROM books WHERE id={book}"),
    );
    let body = "PACK catalog member 1 😀";
    let projection = GuestPrefix::from_source(body).unwrap();
    let expected = projection.excerpt(50).unwrap();
    assert!(!expected.is_empty());
    assert_ne!(expected, body);
    let excerpt = || reader.guest_chapter_excerpt(u64::try_from(chapter).unwrap(), None);
    let old_prefix = snapshot(url, chapter, version);
    if first {
        assert!(old_prefix.is_empty());
        assert!(excerpt().await.unwrap().unwrap().text.is_empty());
        assert_eq!(
            prefix
                .enqueue_missing_page(book, revision, 0, 64)
                .await
                .unwrap()
                .enqueued,
            1
        );
    } else {
        assert!(!old_prefix.is_empty());
        assert_eq!(excerpt().await.unwrap().unwrap().text, expected);
    }
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let initial = load().await.unwrap().unwrap();
    assert_eq!(initial.price_amount, 0);
    let paid_key = generate_session_token();
    let close = ManualTariffChange {
        actor: owner,
        book,
        expected: &initial,
        new_price: 175,
        command_key: &paid_key,
    };
    switch_verified_manual_tariff(&books, source, close)
        .await
        .unwrap();
    assert!(excerpt().await.unwrap().is_none());
    assert_eq!(snapshot(url, chapter, version), old_prefix);
    if first {
        // Model the exhausted attempt while the same version is paid. No
        // change to the event identity or an existing delivery receipt.
        pg(
            url,
            &format!(
                "UPDATE outbox_events SET attempts=12,dead_at=clock_timestamp()
                 WHERE event_type='GuestPrefixPrepare' AND aggregate_id={chapter}
                   AND delivered_at IS NULL AND dead_at IS NULL"
            ),
        );
        assert_eq!(
            scalar(
                url,
                &format!(
                    "SELECT count(*) FROM outbox_events WHERE event_type='GuestPrefixPrepare'
                     AND aggregate_id={chapter} AND attempts=12 AND dead_at IS NOT NULL"
                ),
            ),
            1
        );
    }
    let old_events = events(url, chapter);
    let paid = load().await.unwrap().unwrap();
    let free_key = generate_session_token();
    let open = ManualTariffChange {
        expected: &paid,
        new_price: 0,
        command_key: &free_key,
        ..close
    };
    let receipt = switch_verified_manual_tariff(&books, source, open)
        .await
        .unwrap();
    let ready = excerpt().await.unwrap().unwrap();
    assert_eq!(ready.version_id, u64::try_from(version).unwrap());
    assert_eq!(ready.text, expected);
    let stored = snapshot(url, chapter, version);
    assert!(!stored.is_empty());
    if !first {
        assert_eq!(stored, old_prefix);
    }
    assert_eq!(
        switch_verified_manual_tariff(&books, source, open)
            .await
            .unwrap(),
        receipt
    );
    assert_eq!(snapshot(url, chapter, version), stored);
    assert_eq!(events(url, chapter), old_events);
    let current = load().await.unwrap().unwrap();
    let mut same = initial;
    same.chapter_revision += 2;
    assert_eq!(current, same);
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}"),
        ),
        1
    );
    pg(
        url,
        &format!(
            "UPDATE books SET guest_read_mode='open',guest_policy_revision=guest_policy_revision+1
             WHERE id={book}"
        ),
    );
    fixture_policy_fence(None);
}
