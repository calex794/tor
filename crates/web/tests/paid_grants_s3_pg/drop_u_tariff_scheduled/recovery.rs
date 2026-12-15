//! Real PG/MinIO ordered selection, lost response and lease takeover.
//! Reuse the read-only witness store and genuine bound cadence setup.
use super::*;
use tor_web::paid_author_publish::{run_verified_scheduled_tariff_step, ScheduledTariffStep};

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-scheduled-recovery','ru','Scheduled recovery','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    let fixture = Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(catalog.pool()),
        source: source(&catalog, store, kek, false, reads.clone()),
        failed: source(&catalog, store, kek, true, failed_reads.clone()),
        catalog,
        reads,
        failed_reads,
    };
    // Publish in reverse insertion order to distinguish chapter number
    // ordering from the primary key or publication time.
    let second = publish(&fixture, store, kek, 2).await;
    let first = publish(&fixture, store, kek, 1).await;
    assert!(first.pinned.chapter_id.get() > second.pinned.chapter_id.get());
    let claim = prepare_book(url, &fixture.catalog, book, session, 2).await;
    check_blocked(&fixture, &claim, &first, &second).await;
    check_recovery(&fixture, &claim, &first, &second).await;
    println!("DROP_U_TARIFF_SCHEDULED_ORDER_RECOVERY_OK");
}

async fn check_blocked(
    fixture: &Fixture<'_>,
    claim: &PaidOpeningSlotClaim,
    first: &TariffCandidate,
    second: &TariffCandidate,
) {
    let wrong = ScheduledTariffOpening {
        owner: fixture.owner,
        claim,
        expected: second,
    };
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.source, wrong).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 0);
    let chapter = first.pinned.chapter_id.get();
    pg(
        fixture.url,
        &format!("UPDATE chapters SET admin_hold=true WHERE id={chapter}"),
    );
    assert_eq!(
        run_verified_scheduled_tariff_step(&fixture.books, &fixture.source, claim).await,
        Ok(ScheduledTariffStep::Blocked {
            chapter_id: first.pinned.chapter_id,
        })
    );
    pg(
        fixture.url,
        &format!("UPDATE chapters SET admin_hold=false WHERE id={chapter}"),
    );
    assert_eq!(
        run_verified_scheduled_tariff_step(&fixture.books, &fixture.failed, claim).await,
        Err(AuthorError::Unavailable)
    );
    assert_eq!(fixture.counters(), "2|0|f|0|0|2");
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.failed_reads.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.candidate(first.pinned).await, *first);
    assert_eq!(fixture.candidate(second.pinned).await, *second);
}

async fn check_recovery(
    fixture: &Fixture<'_>,
    claim: &PaidOpeningSlotClaim,
    first: &TariffCandidate,
    second: &TariffCandidate,
) {
    let result = run_verified_scheduled_tariff_step(&fixture.books, &fixture.source, claim)
        .await
        .unwrap();
    let ScheduledTariffStep::Opened { receipt_id, pinned } = result else {
        panic!("first ordered opening required");
    };
    assert_eq!(pinned, first.pinned);
    assert_eq!(fixture.counters(), "1|1|f|1|0|2");
    fixture.assert_opened(first).await;
    let authoring = PgAuthoring::new(fixture.catalog.pool());
    let resumed = authoring
        .resume_paid_opening_claim(claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.verified_chapters, 1);
    // Expire only this disposable slot using DB time, preserving target and
    // first receipt. Reclaim via the existing real SKIP LOCKED claim path.
    let book = fixture.book;
    pg(
        fixture.url,
        &format!(
            "UPDATE book_paid_free_opening_slots SET lease_expires_at=clock_timestamp()-INTERVAL '1 second'
             WHERE book_id={book} AND policy_revision={} AND closed_at IS NULL",
            claim.policy_revision
        ),
    );
    assert_eq!(
        run_verified_scheduled_tariff_step(&fixture.books, &fixture.source, claim).await,
        Ok(ScheduledTariffStep::NoLiveClaim)
    );
    let now = scalar(
        fixture.url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let reclaimed = authoring
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reclaimed.book_id, book);
    assert_eq!(reclaimed.target_unix, claim.target_unix);
    assert_eq!(reclaimed.claim_epoch, claim.claim_epoch + 1);
    assert_eq!(reclaimed.verified_chapters, 1);
    let old = ScheduledTariffOpening {
        owner: fixture.owner,
        claim,
        expected: first,
    };
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.failed, old).await,
        Ok(receipt_id)
    );
    let result = run_verified_scheduled_tariff_step(&fixture.books, &fixture.source, &reclaimed)
        .await
        .unwrap();
    assert!(matches!(
        result,
        ScheduledTariffStep::Opened { receipt_id: id, pinned }
            if id != receipt_id && pinned == second.pinned
    ));
    fixture.assert_opened(second).await;
    assert_eq!(fixture.counters(), "0|2|t|2|0|2");
    assert_eq!(
        run_verified_scheduled_tariff_step(&fixture.books, &fixture.source, &reclaimed).await,
        Ok(ScheduledTariffStep::NoLiveClaim)
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.failed_reads.load(Ordering::SeqCst), 1);
}
