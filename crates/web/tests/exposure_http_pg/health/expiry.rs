//! Historical fixture only: real worker must catch up without waiting 5s
//! per batch. Do not edit the production TTL or advance a fake clock.
use super::*;

pub(super) fn seed(f: &Fixture) {
    // All values are fixed except the trusted fixture book's numeric ID.
    // Seed opportunities and proof state atomically, just as registration does.
    sql(
        &f.url,
        &format!(
            r#"BEGIN;
SELECT live_proofs FROM flow_observation_state WHERE singleton FOR UPDATE;
WITH stamp AS MATERIALIZED (
 SELECT now()-interval '16 minutes' AS issued
), added AS (
 INSERT INTO flow_observation_proofs
   (digest,book_id,surface,issued_at,expires_at,bucket,rendered,viewed)
 SELECT sha256(convert_to('ci-prune:'||{book}::text||':'||n,'UTF8')),
   {book},'catalog',s.issued,s.issued+interval '15 minutes',
   date_trunc('hour',s.issued AT TIME ZONE 'UTC') AT TIME ZONE 'UTC',n%3=0,n%3=0
 FROM generate_series(1,2501) n CROSS JOIN stamp s
 RETURNING bucket,book_id,surface,campaign_id,slot,rendered,viewed
), bumped AS (
 INSERT INTO flow_observation_hourly
   (bucket,book_id,surface,campaign_id,slot,opportunities,rendered,views)
 SELECT bucket,book_id,surface,campaign_id,slot,count(*),
   count(*) FILTER(WHERE rendered),count(*) FILTER(WHERE viewed)
 FROM added GROUP BY 1,2,3,4,5
)
UPDATE flow_observation_state SET live_proofs=live_proofs+(SELECT count(*) FROM added)
WHERE singleton;
COMMIT;"#,
            book = f.book
        ),
    );
}

pub(super) async fn assert_caught_up(f: &Fixture) {
    // At least three bounded deletions are necessary. The old 5s cadence
    // cannot satisfy this deadline, even with no other database work.
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let count = sql(
                &f.url,
                &format!(
                    "SELECT count(*) FROM flow_observation_proofs WHERE book_id={}",
                    f.book
                ),
            );
            if count == "0" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("bounded expiry catch-up must complete before the next normal tick");
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT sum(opportunities)::bigint,sum(rendered)::bigint,sum(views)::bigint,sum(expired_unobserved)::bigint FROM flow_observation_hourly WHERE book_id={}",
                f.book
            )
        ),
        "2501|833|833|1668"
    );
    assert_eq!(
        sql(
            &f.url,
            "SELECT live_proofs=(SELECT count(*) FROM flow_observation_proofs) FROM flow_observation_state WHERE singleton"
        ),
        "t"
    );
}
