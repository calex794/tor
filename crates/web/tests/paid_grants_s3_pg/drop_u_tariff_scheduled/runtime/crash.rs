//! Real abrupt process exit and natural database-clock lease expiration.
use super::*;

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let fixture = super::super::cycle::fixture(url, owner, storage, "natural-crash").await;
    let first = publish(&fixture, storage.0, storage.1, 1).await;
    let second = publish(&fixture, storage.0, storage.1, 2).await;
    let claim = prepare_book(url, &fixture.catalog, fixture.book, session, 2).await;
    let id = second.pinned.chapter_id.get();
    pg(
        url,
        &format!("UPDATE chapters SET admin_hold=true WHERE id={id}"),
    );
    // Only the synthetic setup claim is expired to let the first actual
    // process acquire a genuine 120-second lease. Never edit that lease.
    expire(&fixture, &claim);
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (cmd, origin) = command(url, true);
    let mut process = start(cmd, &origin, &http).await;
    wait_for(&mut process, &fixture, "1|1|f|1|0|2").await;
    assert_body(&http, &origin, &first).await;
    let epoch = claim.claim_epoch + 1;
    let expiry = scalar(
        url,
        &format!(
            "SELECT extract(epoch FROM lease_expires_at)::bigint
             FROM book_paid_free_opening_slots WHERE book_id={} AND claim_epoch={epoch}",
            fixture.book
        ),
    );
    assert!(remaining(&fixture, expiry) > 60);
    assert_partial(&fixture, &second, epoch, expiry).await;

    // Child::kill is SIGKILL on the Linux CI runner, not graceful shutdown.
    let killed_at = std::time::Instant::now();
    process.0.kill().unwrap();
    assert!(!process.0.wait().unwrap().success());
    drop(process);
    assert_partial(&fixture, &second, epoch, expiry).await;

    pg(
        url,
        &format!("UPDATE chapters SET admin_hold=false WHERE id={id}"),
    );
    let (cmd, origin) = command(url, true);
    let mut replacement = start(cmd, &origin, &http).await;
    assert!(remaining(&fixture, expiry) > 30);
    assert_body(&http, &origin, &first).await;
    let mut checks = 0;
    tokio::time::timeout(Duration::from_secs(130), async {
        loop {
            replacement.alive();
            // Leave a margin for the real claim at the expiry boundary.
            // Never compare two non-atomic observations across that boundary.
            if remaining(&fixture, expiry) <= 3 {
                break;
            }
            assert_partial(&fixture, &second, epoch, expiry).await;
            checks += 1;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
    .await
    .expect("natural lease must expire using the database clock");
    assert!(checks >= 10, "must observe the live lease repeatedly");
    wait_for(&mut replacement, &fixture, "0|2|t|2|0|2").await;
    assert!(remaining(&fixture, expiry) <= 0);
    assert_body(&http, &origin, &first).await;
    assert_body(&http, &origin, &second).await;
    replacement.stop().await;
    fixture.assert_opened(&first).await;
    fixture.assert_opened(&second).await;
    assert_eq!(fixture.counters(), "0|2|t|2|0|2");
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT claim_epoch FROM book_paid_free_opening_slots WHERE book_id={}",
                fixture.book
            ),
        ),
        epoch + 1
    );
    println!(
        "DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_OK chapters=2 live_checks={checks} recovery_ms={}",
        killed_at.elapsed().as_millis()
    );
    println!("DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK");
}

fn remaining(fixture: &Fixture<'_>, expiry: i64) -> i64 {
    scalar(
        fixture.url,
        &format!("SELECT floor({expiry}-extract(epoch FROM clock_timestamp()))::bigint"),
    )
}

async fn assert_partial(fixture: &Fixture<'_>, second: &TariffCandidate, epoch: i64, expiry: i64) {
    assert_eq!(fixture.counters(), "1|1|f|1|0|2");
    // Chapter hold is a temporary fixture control, not a new edition.
    let current = fixture.candidate(second.pinned).await;
    assert_eq!(current.pinned, second.pinned);
    assert_eq!(current.price_amount, second.price_amount);
    assert_eq!(current.chapter_revision, second.chapter_revision);
    assert_eq!(
        scalar(
            fixture.url,
            &format!(
                "SELECT count(*) FROM book_paid_free_opening_slots
                 WHERE book_id={} AND claim_epoch={epoch}
                   AND extract(epoch FROM lease_expires_at)::bigint={expiry}
                   AND closed_at IS NULL",
                fixture.book
            ),
        ),
        1
    );
}
