//! C-08 exact retained FREE rights across actual B/G tariff transactions.
use super::*;
use tor_books::repositories::paid_storage::ManualTariffChange;
use tor_reading::{
    repositories::{free_open_capture::PgFreeOpenCapture, PgLibrary},
    services::paid_delivery::read_saved_encrypted_free_asset_body,
};
use tor_web::paid_author_publish::switch_verified_manual_tariff;

pub(super) async fn verify(
    url: &str,
    member: &EncryptedPackMember,
    source: &PgSelectedChapterSource<S3PrivateStore>,
    failed: &PgSelectedChapterSource<S3PrivateStore>,
    placement: &str,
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
    let accounts = PgAccounts::from_pool(pool.clone());
    let library = PgLibrary::new(pool.clone());
    let capture = PgFreeOpenCapture::new(pool.clone());
    let books = PgPaidStorage::new(pool.clone());
    let authority = PgFreeS3Ref::new(pool);
    let (reader, token) = user(
        &accounts,
        &format!("drop-u-c08-{placement}-reader@tor-ci.example"),
    )
    .await;
    let (late, late_token) = user(
        &accounts,
        &format!("drop-u-c08-{placement}-late@tor-ci.example"),
    )
    .await;
    let digest = session_token_digest(&token);
    let late_digest = session_token_digest(&late_token);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let before = load().await.unwrap().unwrap();
    assert_eq!(before.price_amount, 0);
    assert_eq!(before.pack_id.is_some(), placement == "pack");
    let hash = hex::encode(before.plaintext_sha256);
    let expected = "PACK catalog member 1 😀";
    let pin_count = |actor| {
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM reader_saved_free_chapters
                 WHERE user_id={actor} AND chapter_id={chapter}"
            ),
        )
    };
    let pin_version = || {
        scalar(
            url,
            &format!(
                "SELECT version_id FROM reader_saved_free_chapters
                 WHERE user_id={reader} AND chapter_id={chapter}"
            ),
        )
    };
    let saved = |digest| {
        read_saved_encrypted_free_asset_body(&authority, source, member.pinned, digest)
    };
    library.add_book(reader, book).await.unwrap();
    library.add_book(late, book).await.unwrap();
    assert_eq!(pin_count(reader), 0);
    assert_eq!(pin_count(late), 0);
    assert!(saved(&digest).await.unwrap().is_none());

    // Trusted current C/G delivery precedes issuance. An intent is not a
    // retained right; the exact actor/session confirmation creates the pin.
    for (actor, session) in [(reader, &digest), (late, &late_digest)] {
        let body =
            read_current_encrypted_free_source(&authority, source, member.pinned, Some(session))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(body, expected);
        capture
            .issue_intent(actor, chapter, version, before.plaintext_sha256)
            .await
            .unwrap();
    }
    assert_eq!(pin_count(reader), 0);
    assert!(
        capture
            .record_confirmed_for_session(reader, chapter, version, &hash, Some(&digest))
            .await
            .unwrap()
    );
    assert_eq!(pin_version(), version);
    let retained = saved(&digest).await.unwrap().unwrap();
    assert_eq!(retained.0, expected);
    assert_eq!(retained.1, before.plaintext_sha256);

    let close_key = generate_session_token();
    let close = ManualTariffChange {
        actor: owner,
        book,
        expected: &before,
        new_price: 175,
        command_key: &close_key,
    };
    switch_verified_manual_tariff(&books, source, close)
        .await
        .unwrap();
    assert!(
        read_current_encrypted_free_source(&authority, source, member.pinned, Some(&digest))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(saved(&digest).await.unwrap().unwrap(), retained);
    assert_eq!(pin_version(), version);
    assert!(
        !capture
            .record_confirmed_for_session(late, chapter, version, &hash, Some(&late_digest))
            .await
            .unwrap()
    );
    library.add_book(late, book).await.unwrap();
    assert_eq!(pin_count(late), 0);
    assert!(saved(&late_digest).await.unwrap().is_none());
    let wrong = ChapterVersionRef {
        version_id: PositiveId::new(version.checked_add(1).unwrap()).unwrap(),
        ..member.pinned
    };
    assert!(
        read_saved_encrypted_free_asset_body(&authority, source, wrong, &digest)
            .await
            .unwrap()
            .is_none()
    );
    let failure =
        read_saved_encrypted_free_asset_body(&authority, failed, member.pinned, &digest).await;
    if placement == "pack" {
        assert_eq!(failure, Err(DeliveryError::Unavailable));
    } else {
        assert_eq!(failure.unwrap().unwrap(), retained);
    }
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert!(saved(&digest).await.unwrap().is_none());
    assert_eq!(pin_version(), version);
    pg(
        url,
        &format!("UPDATE books SET admin_hold=false WHERE id={book}"),
    );
    assert_eq!(saved(&digest).await.unwrap().unwrap(), retained);

    let paid = load().await.unwrap().unwrap();
    let open_key = generate_session_token();
    let open = ManualTariffChange {
        expected: &paid,
        new_price: 0,
        command_key: &open_key,
        ..close
    };
    let receipt = switch_verified_manual_tariff(&books, source, open)
        .await
        .unwrap();
    assert_eq!(
        switch_verified_manual_tariff(&books, source, open)
            .await
            .unwrap(),
        receipt
    );
    let mut same = before;
    same.chapter_revision += 2;
    assert_eq!(load().await.unwrap().unwrap(), same);
    assert_eq!(pin_version(), version);
    assert_eq!(saved(&digest).await.unwrap().unwrap(), retained);
    assert_eq!(pin_count(late), 0);
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_purchase_facts WHERE user_id IN ({reader},{late})"
            ),
        ),
        0
    );
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}"),
        ),
        1
    );
    pg(
        url,
        &format!("UPDATE sessions SET revoked_at=now() WHERE user_id={reader}"),
    );
    assert!(saved(&digest).await.unwrap().is_none());
    assert_eq!(pin_version(), version);
    library.remove_book(reader, book).await.unwrap();
    assert_eq!(pin_count(reader), 0);
    assert!(saved(&digest).await.unwrap().is_none());
    library.remove_book(late, book).await.unwrap();
}
