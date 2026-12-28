//! A real 21-chapter bound occurrence crosses the worker's 20-step limit.
use super::*;
use tor_web::paid_author_publish::{
    run_verified_scheduled_tariff_tick, ScheduledTariffTick, ScheduledTariffTickStop,
};

fn expire(fixture: &Fixture<'_>, claim: &PaidOpeningSlotClaim) {
    pg(
        fixture.url,
        &format!(
            "UPDATE book_paid_free_opening_slots
             SET lease_expires_at=clock_timestamp()-INTERVAL '1 second'
             WHERE book_id={} AND policy_revision={}
               AND target_at=to_timestamp({}::double precision) AND closed_at IS NULL",
            fixture.book, claim.policy_revision, claim.target_unix
        ),
    );
}

fn result(book: i64, opened: i32, stop: ScheduledTariffTickStop) -> ScheduledTariffTick {
    ScheduledTariffTick {
        book_id: Some(book),
        opened,
        stop,
    }
}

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
             VALUES('ci:drop-u-tariff-tick','ru','Bounded tariff tick','public',{owner},'basic') RETURNING id"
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
    let mut chapters = Vec::new();
    for number in 1..=21 {
        chapters.push(publish(&fixture, store, kek, number).await);
    }
    let claim = prepare_book(url, &fixture.catalog, book, session, 21).await;
    assert_eq!(claim.max_work, 20);
    assert_eq!(fixture.counters(), "21|0|f|0|0|21");
    expire(&fixture, &claim);
    assert_eq!(
        run_verified_scheduled_tariff_tick(&fixture.catalog, &fixture.source).await,
        result(book, 20, ScheduledTariffTickStop::WorkLimit)
    );
    assert_eq!(fixture.counters(), "1|20|f|20|0|21");
    for old in &chapters[..20] {
        fixture.assert_opened(old).await;
    }
    let last = &chapters[20];
    assert_eq!(fixture.candidate(last.pinned).await, *last);
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 20);
    finish(&fixture, &claim, last).await;
    println!("DROP_U_TARIFF_SCHEDULED_TICK_OK");
}

async fn finish(fixture: &Fixture<'_>, claim: &PaidOpeningSlotClaim, last: &TariffCandidate) {
    let chapter = last.pinned.chapter_id.get();
    expire(fixture, claim);
    pg(
        fixture.url,
        &format!("UPDATE chapters SET admin_hold=true WHERE id={chapter}"),
    );
    assert_eq!(
        run_verified_scheduled_tariff_tick(&fixture.catalog, &fixture.source).await,
        result(
            fixture.book,
            0,
            ScheduledTariffTickStop::Blocked(last.pinned.chapter_id)
        )
    );
    assert_eq!(fixture.counters(), "1|20|f|20|0|21");
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 20);
    pg(
        fixture.url,
        &format!("UPDATE chapters SET admin_hold=false WHERE id={chapter}"),
    );
    expire(fixture, claim);
    assert_eq!(
        run_verified_scheduled_tariff_tick(&fixture.catalog, &fixture.failed).await,
        result(
            fixture.book,
            0,
            ScheduledTariffTickStop::Failed(AuthorError::Unavailable)
        )
    );
    assert_eq!(fixture.failed_reads.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.counters(), "1|20|f|20|0|21");
    assert_eq!(fixture.candidate(last.pinned).await, *last);
    expire(fixture, claim);
    assert_eq!(
        run_verified_scheduled_tariff_tick(&fixture.catalog, &fixture.source).await,
        result(fixture.book, 1, ScheduledTariffTickStop::WorkLimit)
    );
    fixture.assert_opened(last).await;
    assert_eq!(fixture.counters(), "0|21|t|21|0|21");
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 21);
    assert_eq!(fixture.failed_reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        scalar(
            fixture.url,
            &format!(
                "SELECT claim_epoch FROM book_paid_free_opening_slots WHERE book_id={}",
                fixture.book
            ),
        ),
        claim.claim_epoch + 4
    );
}
