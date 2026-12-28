//! Copy only authenticated bodyless PAID bytes into the private future FREE source.
use super::*;
use tor_books::{
    repositories::postgres::{PaidOpeningCadence, PaidOpeningWrite},
    services::authoring::{save_chapter, AuthorError, SaveChapterRequest},
};
use tor_web::PgPaidAuthorPublisher;

pub(super) async fn verify_exact_source(
    url: &str,
    (owner, foreign, session): (i64, i64, &str),
    (paid_store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    free: &PgFreeAuthorPublisher<S3FreeChapterStore>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let paid = PgPaidAuthorPublisher::new(
        catalog,
        paid_store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:opening-trusted-source','ru','Trusted source','public',{owner},'basic') RETURNING id"
        ),
    );
    let entry = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Bodyless opening source",
        body: TEXT_V2,
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    paid.publish_bodyless(owner, &entry).await.unwrap();
    let chapter = scalar(
        url,
        &format!("SELECT id FROM chapters WHERE book_id={book}"),
    );
    let old = scalar(
        url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    let current = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(old).unwrap(),
    };
    let now = scalar(
        url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let unbound = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:opening-unbound-earlier','ru','Unbound witness','public',{owner},'basic') RETURNING id"
        ),
    );
    let earlier_at = now / 60 * 60 - 180;
    let first_at = earlier_at + 60;
    let later_at = first_at + 60;
    let moscow_minute = |at: i64| i32::try_from((at / 60 + 180).rem_euclid(1440)).unwrap();
    pg(
        url,
        &format!(
            "INSERT INTO book_paid_opening_execution_caps(book_id,policy_revision,enabled,remaining_openings)
             VALUES({unbound},1,true,1);
             INSERT INTO book_paid_free_opening_slots(book_id,policy_revision,target_at,planned_chapters)
             VALUES({unbound},1,to_timestamp({earlier_at}),1)"
        ),
    );
    let digest = session_token_digest(session);
    let schedule = PgAuthoring::new(pool.clone());
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 1,
        interval_days: 1,
        moscow_minute: moscow_minute(first_at),
        configured_cap: 1,
    };
    assert_eq!(
        schedule
            .save_paid_opening_account_default(&digest, 0, cadence)
            .await,
        Ok(1)
    );
    assert_eq!(
        schedule
            .save_paid_opening_book_settings(&digest, book, (1, 0), PaidOpeningWrite::Inherit)
            .await,
        Ok(1)
    );
    let initial = schedule
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    let policy = PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, initial, first_at)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((policy.target_unix, policy.planned_chapters), (first_at, 1));
    tx.commit().await.unwrap();
    let claim = schedule
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.book_id, book);
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT s.claim_epoch,cap.remaining_openings
                 FROM book_paid_free_opening_slots s
                 JOIN book_paid_opening_execution_caps cap USING(book_id,policy_revision)
                 WHERE s.book_id={unbound}"
            ),
        ),
        "0|1"
    );
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        PgPaidStorage::pending_bound_paid_opening_reservation(&mut tx, &claim).await,
        Ok(None)
    );
    let (_, reserved) =
        PgPaidStorage::reserve_bound_paid_opening_free_version(&mut tx, &claim, current)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    let mut resumed_tx = pool.begin().await.unwrap();
    let resumed = PgPaidStorage::pending_bound_paid_opening_reservation(&mut resumed_tx, &claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed, current);
    let (_, same) =
        PgPaidStorage::reserve_bound_paid_opening_free_version(&mut resumed_tx, &claim, resumed)
            .await
            .unwrap();
    assert_eq!(same, reserved);
    resumed_tx.commit().await.unwrap();
    let mut stale_tx = pool.begin().await.unwrap();
    let wrong_epoch = tor_books::repositories::postgres::PaidOpeningSlotClaim {
        claim_epoch: claim.claim_epoch + 1,
        ..claim.clone()
    };
    assert_eq!(
        PgPaidStorage::pending_bound_paid_opening_reservation(&mut stale_tx, &wrong_epoch).await,
        Err(AuthorError::Conflict)
    );
    stale_tx.rollback().await.unwrap();
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_RECOVERS_EXACT_RESERVATION_WITHOUT_NEW_WORK_OK"
    )
    .unwrap();
    // Advance only this disposable lease to just before the DB read, then
    // use the actual bound claimer with the exact persisted identity.
    pg(
        url,
        &format!(
            "DO $lease$
             DECLARE affected integer;
             BEGIN
               PERFORM 1 FROM books WHERE id={book} FOR UPDATE;
               UPDATE book_paid_free_opening_slots SET lease_expires_at=to_timestamp({expiry})
               WHERE book_id={book} AND policy_revision={policy} AND claim_epoch={epoch}
                 AND closed_at IS NULL AND target_at=to_timestamp({target})
                 AND target_at<to_timestamp({expiry});
               GET DIAGNOSTICS affected = ROW_COUNT;
               IF affected<>1 THEN RAISE EXCEPTION 'expected one exact fixture lease'; END IF;
             END
             $lease$",
            expiry = now - 1,
            policy = claim.policy_revision,
            epoch = claim.claim_epoch,
            target = claim.target_unix
        ),
    );
    let new_worker = PgAuthoring::new(pool.clone());
    let replacement = new_worker
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replacement.target_unix, claim.target_unix);
    assert_eq!(replacement.policy_revision, claim.policy_revision);
    assert_eq!(replacement.claim_epoch, claim.claim_epoch + 1);
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        PgPaidStorage::pending_bound_paid_opening_reservation(&mut tx, &claim).await,
        Err(AuthorError::Conflict)
    );
    tx.rollback().await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    let resumed = PgPaidStorage::pending_bound_paid_opening_reservation(&mut tx, &replacement)
        .await
        .unwrap()
        .unwrap();
    let (_, resumed_free) =
        PgPaidStorage::reserve_bound_paid_opening_free_version(&mut tx, &replacement, resumed)
            .await
            .unwrap();
    assert_eq!(resumed, current);
    assert_eq!(resumed_free, reserved);
    tx.commit().await.unwrap();
    let claim = replacement;
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_REPLACEMENT_LEASE_REUSES_EXACT_RESERVATION_OK"
    )
    .unwrap();
    let next = reserved.get();
    assert_eq!(
        paid.stage_owned_paid_opening_single(free, foreign, &claim, current, reserved)
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM book_paid_opening_verified_single_sources
                 WHERE reserved_free_version_id={next}"
            )
        ),
        0
    );
    paid.stage_owned_paid_opening_single(free, owner, &claim, current, reserved)
        .await
        .unwrap();
    let (tx, exact) = free
        .lock_fresh_paid_opening_single_source(&claim, current, reserved)
        .await
        .unwrap();
    assert_eq!(exact.version_id, next);
    assert_eq!(exact.size_bytes, TEXT_V2.len() as u64);
    tx.rollback().await.unwrap();
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT c.access_level,c.price_amount,p.version_id,v.body_markdown IS NULL,
                        cap.remaining_openings,
                        (SELECT count(*) FROM chapter_versions WHERE id={next}),
                        (SELECT count(*) FROM book_paid_opening_transition_receipts
                         WHERE free_version_id={next})
                 FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
                 JOIN chapter_versions v ON v.id=p.version_id
                 JOIN book_paid_opening_execution_caps cap ON cap.book_id=c.book_id
                 WHERE c.id={chapter}"
            ),
        ),
        format!("paid|175|{old}|t|1|0|0")
    );
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_VERIFIED_BODYLESS_OWNER_SOURCE_WITH_NO_RELEASE_OK"
    )
    .unwrap();

    // A real account change commits after private bytes were prepared. The
    // old authorization cannot change the paid pointer or spend a budget.
    assert_eq!(
        schedule
            .save_paid_opening_account_default(
                &digest,
                1,
                PaidOpeningCadence {
                    enabled: false,
                    ..cadence
                },
            )
            .await,
        Ok(2)
    );
    assert_eq!(
        paid.execute_bound_paid_opening_single(free, &claim, current)
            .await,
        Err(AuthorError::Conflict)
    );
    assert!(schedule
        .claim_bound_paid_opening_slot_at(now + 130)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        free.promote_bound_paid_opening_single(&claim, current, reserved)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT p.version_id,cap.remaining_openings,
                      (SELECT count(*) FROM book_paid_opening_transition_receipts
                       WHERE chapter_id={chapter})
                 FROM chapter_publications p JOIN chapters c ON c.id=p.chapter_id
                 JOIN book_paid_opening_execution_caps cap ON cap.book_id=c.book_id
                 WHERE p.chapter_id={chapter}"
            ),
        ),
        format!("{old}|1|0")
    );
    assert_eq!(
        schedule
            .save_paid_opening_account_default(
                &digest,
                2,
                PaidOpeningCadence {
                    configured_cap: 3,
                    moscow_minute: moscow_minute(later_at),
                    ..cadence
                },
            )
            .await,
        Ok(3)
    );
    let configured = schedule
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    let planned = PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, configured, later_at)
        .await
        .unwrap()
        .unwrap();
    let resumed = PgAuthoring::prepare_paid_opening_execution(&mut tx, configured)
        .await
        .unwrap();
    assert_eq!(
        (planned.target_unix, planned.planned_chapters),
        (later_at, 1)
    );
    assert_eq!(planned.policy_revision, resumed.authorization.id);
    assert_ne!(resumed.authorization.id, policy.policy_revision);
    assert_eq!(
        resumed.remaining, 1,
        "an account update cannot refill a book cap"
    );
    let policy_id = resumed.authorization.id;
    tx.commit().await.unwrap();
    let later = schedule
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(later.policy_revision, policy_id);
    assert_eq!(later.target_unix, later_at);
    assert_eq!(claim.target_unix, first_at);
    let open = paid
        .execute_bound_paid_opening_single(free, &later, current)
        .await
        .unwrap();
    assert_ne!(open, reserved.get());
    assert_eq!(
        paid.execute_bound_paid_opening_single(free, &later, current)
            .await,
        Ok(open)
    );
    let mut tx = pool.begin().await.unwrap();
    let exhausted = PgAuthoring::prepare_paid_opening_execution(&mut tx, configured)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(exhausted.authorization.id, policy_id);
    assert_eq!(exhausted.remaining, 0);
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT authorization_id FROM book_paid_opening_transition_receipts
                 WHERE free_version_id={}",
                open
            )
        ),
        policy_id
    );
    assert_eq!(
        PgPaidStorage::bound_paid_opening_replay_id(&pool, &claim, current).await,
        Ok(None)
    );
    let wrong = ChapterVersionRef {
        version_id: PositiveId::new(open).unwrap(),
        ..current
    };
    assert_eq!(
        PgPaidStorage::bound_paid_opening_replay_id(&pool, &later, wrong).await,
        Ok(None)
    );
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_PLANNED_MOSCOW_SLOT_PROMOTES_EXACT_EDITION_ONCE_OK"
    )
    .unwrap();
    // The earlier kernel witness is never selected by the configured claim.
    // Close it in the test so later unbound-only fixture probes stay isolated.
    pg(
        url,
        &format!(
            "BEGIN; SELECT id FROM books WHERE id={unbound} FOR UPDATE;
             UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
             WHERE book_id={unbound} AND claim_epoch=0; COMMIT"
        ),
    );
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_CONFIGURED_ENTRY_SKIPS_UNBOUND_AND_REJECTS_STALE_AUTHORITY_OK"
    )
    .unwrap();
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT c.access_level,p.version_id,
                      (SELECT count(*) FROM book_paid_opening_transition_receipts
                       WHERE chapter_id={chapter}),
                      (SELECT count(*) FROM book_paid_free_opening_slots
                       WHERE book_id={book} AND policy_invalidated_at IS NOT NULL)
                 FROM chapter_publications p JOIN chapters c ON c.id=p.chapter_id
                 WHERE p.chapter_id={chapter}"
            ),
        ),
        format!("free|{}|1|1", open)
    );
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_LIVE_POLICY_FENCES_STAGED_BYTES_AND_NEVER_REFILLS_CAP_OK"
    )
    .unwrap();
}
