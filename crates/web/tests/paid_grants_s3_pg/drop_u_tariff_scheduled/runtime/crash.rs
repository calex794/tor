//! Real abrupt process exit; natural or explicitly controlled CI lease expiration.
use super::*;

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let controlled = env::var("TOR_CI_PAID_E2E_PROFILE").as_deref() == Ok("quick");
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
    assert_partial(&fixture, &second, epoch, expiry);

    // Child::kill is SIGKILL on the Linux CI runner, not graceful shutdown.
    let killed_at = std::time::Instant::now();
    process.0.kill().unwrap();
    assert!(!process.0.wait().unwrap().success());
    drop(process);
    assert_partial(&fixture, &second, epoch, expiry);

    pg(
        url,
        &format!("UPDATE chapters SET admin_hold=false WHERE id={id}"),
    );
    assert_eq!(fixture.candidate(second.pinned).await, second);
    let (cmd, origin) = command(url, true);
    let mut replacement = start(cmd, &origin, &http).await;
    assert!(remaining(&fixture, expiry) > 30);
    assert_body(&http, &origin, &first).await;
    let mut checks = 0;
    let receipt_floor = if controlled {
        // Only disposable CI: witness the actual killed process's live lease,
        // then explicitly move its deadline. This is NOT natural-clock evidence.
        replacement.alive();
        assert_partial(&fixture, &second, epoch, expiry);
        checks += 1;
        tokio::time::sleep(Duration::from_millis(250)).await;
        replacement.alive();
        assert!(remaining(&fixture, expiry) > 30);
        assert_partial(&fixture, &second, epoch, expiry);
        checks += 1;
        let floor = scalar(
            url,
            &format!(
                "UPDATE book_paid_free_opening_slots
                 SET lease_expires_at=clock_timestamp()-INTERVAL '1 second'
                 WHERE book_id={} AND policy_revision={} AND claim_epoch={epoch}
                   AND extract(epoch FROM lease_expires_at)::bigint={expiry}
                   AND lease_expires_at>clock_timestamp() AND closed_at IS NULL
                 RETURNING floor(extract(epoch FROM lease_expires_at))::bigint",
                fixture.book, claim.policy_revision
            ),
        );
        assert!(floor < expiry);
        floor
    } else {
        tokio::time::timeout(Duration::from_secs(130), async {
            loop {
                replacement.alive();
                // Do not compare observations across the natural expiry boundary.
                if remaining(&fixture, expiry) <= 3 {
                    break;
                }
                assert_partial(&fixture, &second, epoch, expiry);
                checks += 1;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        })
        .await
        .expect("natural lease must expire using the database clock");
        assert!(checks >= 10, "must observe the live lease repeatedly");
        expiry
    };
    wait_for(&mut replacement, &fixture, "0|2|t|2|0|2").await;
    assert!(remaining(&fixture, receipt_floor) <= 0);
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
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts
                 WHERE book_id={} AND chapter_id={id} AND claim_epoch={}
                   AND recorded_at>=to_timestamp({receipt_floor}::double precision)",
                fixture.book,
                epoch + 1
            ),
        ),
        1,
        "the second durable receipt cannot precede the tested lease boundary"
    );
    if controlled {
        println!(
            "DROP_U_TARIFF_CONTROLLED_CRASH_RECOVERY_OK chapters=2 live_checks={checks} recovery_ms={}",
            killed_at.elapsed().as_millis()
        );
        println!("DROP_U_TARIFF_CONTROLLED_CRASH_RECOVERY_PROOF_OK");
    } else {
        println!(
            "DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_OK chapters=2 live_checks={checks} recovery_ms={}",
            killed_at.elapsed().as_millis()
        );
        println!("DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK");
    }
}

fn remaining(fixture: &Fixture<'_>, expiry: i64) -> i64 {
    scalar(
        fixture.url,
        &format!("SELECT floor({expiry}-extract(epoch FROM clock_timestamp()))::bigint"),
    )
}

fn assert_partial(fixture: &Fixture<'_>, second: &TariffCandidate, epoch: i64, expiry: i64) {
    assert_eq!(fixture.counters(), "1|1|f|1|0|2");
    // The production candidate inspector intentionally excludes held chapters.
    // Read the exact pinned publication and price without bypassing that guard.
    assert_eq!(
        scalar(
            fixture.url,
            &format!(
                "SELECT count(*) FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
                 WHERE c.id={} AND p.version_id={} AND c.price_amount={}
                   AND c.edit_revision={} AND c.access_level='paid'",
                second.pinned.chapter_id.get(),
                second.pinned.version_id.get(),
                second.price_amount,
                second.chapter_revision
            ),
        ),
        1
    );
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
