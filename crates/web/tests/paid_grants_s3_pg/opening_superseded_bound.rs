//! A genuine author edit invalidates one bound occurrence without opening another.
use super::*;
use tor_books::{
    repositories::postgres::{PaidOpeningCadence, PaidOpeningWrite},
    services::authoring::{save_chapter, AuthorError, SaveChapterRequest},
};
use tor_web::{paid_author_publish::BoundPaidOpeningStep, PgPaidAuthorPublisher};

pub(super) async fn verify(
    url: &str,
    (app, buyer, session, csrf): (&Router, i64, &str, &str),
    (owner, owner_session): (i64, &str),
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    free: &PgFreeAuthorPublisher<S3FreeChapterStore>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let paid = PgPaidAuthorPublisher::new(
        catalog,
        store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:opening-superseded-bound','ru','Revised reserved chapter','public',{owner},'basic') RETURNING id"
        ),
    );
    let entry = |chapter, revision, body| {
        save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: chapter,
            number: 1,
            expected_revision: revision,
            title: "Chapter revised while waiting",
            body,
            access: "paid",
            price_amount: 175,
            command_key: &generate_session_token(),
        })
        .unwrap()
    };
    paid.publish_bodyless(owner, &entry(None, 0, "Original paid text"))
        .await
        .unwrap();
    let chapter = scalar(
        url,
        &format!("SELECT id FROM chapters WHERE book_id={book} AND chapter_no=1"),
    );
    let current = || {
        scalar(
            url,
            &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
        )
    };
    let v1 = current();
    let purchase = buy_v1(app, url, (chapter, buyer, v1), (session, csrf)).await;
    let money = money_snapshot(url, buyer);
    let now = scalar(
        url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let target = now / 60 * 60 - 60;
    let schedule = PgAuthoring::new(pool.clone());
    let digest = session_token_digest(owner_session);
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 1,
        interval_days: 1,
        moscow_minute: i32::try_from((target / 60 + 180).rem_euclid(1440)).unwrap(),
        configured_cap: 1,
    };
    schedule
        .save_paid_opening_book_settings(&digest, book, (1, 0), PaidOpeningWrite::Override(cadence))
        .await
        .unwrap();
    let configured = schedule
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    let first = PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, configured, target)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    let claim = schedule
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((claim.book_id, claim.target_unix), (book, target));
    let original = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(v1).unwrap(),
    };
    let mut tx = pool.begin().await.unwrap();
    let (_, reserved) =
        PgPaidStorage::reserve_bound_paid_opening_free_version(&mut tx, &claim, original)
            .await
            .unwrap();
    tx.commit().await.unwrap();

    let revision = scalar(
        url,
        &format!("SELECT edit_revision FROM chapters WHERE id={chapter}"),
    );
    paid.publish_edit_bodyless(
        owner,
        &entry(
            Some(chapter as u64),
            revision,
            "Real author revision after reservation",
        ),
    )
    .await
    .unwrap();
    let v2 = current();
    assert_ne!(v2, v1);
    assert_eq!(
        paid.resume_or_close_bound_paid_opening_one(free, &claim)
            .await,
        Ok(BoundPaidOpeningStep::SupersededAfterEdit)
    );
    assert_eq!(
        paid.resume_or_close_bound_paid_opening_one(free, &claim)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(current(), v2);
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT cap.remaining_openings,s.verified_chapters,
                        p.superseded_at=s.policy_invalidated_at,p.superseded_by_paid_version_id,
                        (SELECT count(*) FROM book_paid_opening_transition_receipts r
                         WHERE r.chapter_id={chapter}),
                        (SELECT count(*) FROM free_chapter_storage_objects WHERE version_id={})
                 FROM book_paid_opening_preparations p
                 JOIN book_paid_free_opening_slots s USING(book_id,policy_revision,target_at)
                 JOIN book_paid_opening_execution_caps cap USING(book_id,policy_revision)
                 WHERE p.book_id={book}",
                reserved.get()
            ),
        ),
        format!("1|0|t|{v2}|0|0")
    );
    let payload = json!({"purchase_id": purchase.to_string()}).to_string();
    let grant = post_grant(app, chapter, Some(session), Some(csrf), ORIGIN, &payload).await;
    assert_eq!(grant.status(), StatusCode::OK);
    assert_eq!(decode(grant).await["version_id"], v1.to_string());
    assert_eq!(money_snapshot(url, buyer), money);

    let mut tx = pool.begin().await.unwrap();
    let next = PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, configured, now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.policy_revision, first.policy_revision);
    assert_eq!(next.target_unix, target + 86_400);
    tx.commit().await.unwrap();
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_BOUND_EDIT_RETIRES_SLOT_AND_PRESERVES_PURCHASE_OK"
    )
    .unwrap();
}
