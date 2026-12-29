//! Installed organic journal under the real restricted application role.
use super::*;

#[path = "engine_cohort.rs"]
mod matched_cohort;
#[path = "engine_reach.rs"]
mod reach;
use sha2::{Digest, Sha256};
use tor_recommendations::{
    domain::{
        exposure_health::HealthCounters,
        flow_engine::witness::{Key, Keyring, Tag},
    },
    repositories::exposure::{EngineReceipt, PgExposureHealth, PgFlowEngine},
    services::exposure::worker_registration_key,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn engine_durable_receipts_and_grouped_rollup() {
    let f = Fixture::new(2).await;
    let health = PgExposureHealth::new(f.pool.clone());
    let now = health.clock_ms().await.unwrap();
    let lease = health
        .start_epoch(
            &worker_registration_key().unwrap(),
            None,
            now,
            HealthCounters::default(),
        )
        .await
        .unwrap();
    let store = PgFlowEngine::new(f.pool.clone());
    let old = Key::new(7, [7; 32]).unwrap();
    let keys = Keyring::new(old.clone(), None).unwrap();
    let rotated = Keyring::new(Key::new(8, [8; 32]).unwrap(), Some(old)).unwrap();
    let mut cards = vec![f.card(0); 65];
    cards[64] = f.card(1);
    let tag = store
        .register_organic(&keys, &cards, lease.epoch)
        .await
        .unwrap();
    let digest: Tag = Sha256::digest(tag).into();
    let source = include_str!("../../../../tests/load/flow_next_wire/vector.hex").trim();
    let mut frame: Vec<u8> = (0..source.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&source[i..i + 2], 16).unwrap())
        .collect();
    frame[4..36].copy_from_slice(&tag);
    tokio::time::sleep(Duration::from_millis(1050)).await;
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(f.books[1])
        .execute(&f.pool)
        .await
        .unwrap();
    // Both lock failures happen before the first write. The caller may
    // retry, but a commit error or an invalid request must never be retried.
    let mut held = f.pool.begin().await.unwrap();
    sqlx::query("SELECT epoch FROM flow_observation_epochs WHERE epoch=$1 FOR SHARE")
        .bind(lease.epoch)
        .fetch_one(&mut *held)
        .await
        .unwrap();
    sqlx::query("SELECT digest FROM flow_engine_pages WHERE digest=$1 FOR UPDATE")
        .bind(digest.as_slice())
        .fetch_one(&mut *held)
        .await
        .unwrap();
    assert!(matches!(
        health.begin_checkpoint(lease.epoch).await,
        Err(ExposureError::Contended)
    ));
    assert_eq!(
        store.append_organic(&keys, &frame, None, lease.epoch).await,
        Err(ExposureError::Contended)
    );
    held.rollback().await.unwrap();
    assert!(store.capacity_reconciled().await.unwrap());

    let first = [1, 0, 1 << 7];
    assert_eq!(
        store
            .append_organic(&keys, &frame, None, lease.epoch)
            .await
            .unwrap(),
        EngineReceipt::Stored(first)
    );
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(f.books[1])
        .execute(&f.pool)
        .await
        .unwrap();
    let reopened = PgFlowEngine::new(f.pool.clone());
    assert_eq!(
        reopened
            .append_organic(&rotated, &frame, None, lease.epoch)
            .await
            .unwrap(),
        EngineReceipt::Existing(first)
    );
    let mut changed = frame.clone();
    changed[64] ^= 1;
    assert_eq!(
        reopened
            .append_organic(&rotated, &changed, None, lease.epoch)
            .await
            .unwrap(),
        EngineReceipt::Conflict
    );
    frame[2] = 18;
    let high = 1_u128 << 64;
    assert_eq!(
        reopened
            .append_organic(&rotated, &frame, None, lease.epoch)
            .await
            .unwrap(),
        EngineReceipt::Stored([1 | high, high, 1 << 7])
    );
    let trial = reach::Trial::create(&f).await;
    // The capacity release occurs after aggregate and receipt updates.
    // Force that last write to time out: every earlier write must roll back.
    let mut held = f.pool.begin().await.unwrap();
    sqlx::query("SELECT shard FROM flow_engine_capacity WHERE shard=$1 FOR UPDATE")
        .bind(i16::from(digest[0] % 16))
        .fetch_one(&mut *held)
        .await
        .unwrap();
    assert!(trial.advance(&f.pool, digest, &cards).await.is_err());
    held.rollback().await.unwrap();
    assert!(trial.snapshot(&f.pool).await.is_empty());
    let pending_before: (i16, i64, i64) = sqlx::query_as(
        "SELECT pending_count,
         (SELECT count(*) FROM flow_engine_receipts WHERE page=$1 AND NOT applied),
         (SELECT count(*) FROM flow_engine_hourly WHERE book_id=ANY($2::bigint[]))
         FROM flow_engine_pages WHERE digest=$1",
    )
    .bind(digest.as_slice())
    .bind(&f.books)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(pending_before, (2, 2, 0));
    reach::check_admitted_receipts(&f.pool, digest, &cards).await;
    assert!(reopened.capacity_reconciled().await.unwrap());
    assert!(trial.advance(&f.pool, digest, &cards).await.unwrap());
    let committed_reach = trial.snapshot(&f.pool).await;
    assert_eq!(committed_reach.len(), 2);
    assert_eq!(committed_reach[0].0, 0);
    assert_eq!(committed_reach[1].0, cards[64].book_id);
    assert_eq!(committed_reach[0].1, 1);
    assert_eq!(committed_reach[1].1, 1);
    assert_eq!(committed_reach[0].2, committed_reach[1].2);
    assert!(!reopened.project_next().await.unwrap());
    for (index, expected) in [(0, (64, 2, 0, 1, 2)), (1, (1, 1, 1, 0, 0))] {
        let actual: (i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT opportunities,rendered,views,clicks,duplicate_bits FROM public.flow_engine_hourly WHERE book_id=$1",
        )
        .bind(f.books[index]).fetch_one(&f.pool).await.unwrap();
        assert_eq!(actual, expected);
    }
    // Nine new batches of already observed bits: the worker must apply no
    // more than eight per transaction and must not grow the unique counts.
    for sequence in 19_u8..=27 {
        frame[2] = sequence;
        assert_eq!(
            reopened
                .append_organic(&rotated, &frame, None, lease.epoch)
                .await
                .unwrap(),
            EngineReceipt::Stored([1 | high, high, 1 << 7])
        );
    }
    assert!(trial.advance(&f.pool, digest, &cards).await.unwrap());
    let tail: i16 =
        sqlx::query_scalar("SELECT pending_count FROM flow_engine_pages WHERE digest=$1")
            .bind(digest.as_slice())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(tail, 1);
    assert!(!reopened.projection_is_clear().await.unwrap());
    assert!(trial.advance(&f.pool, digest, &cards).await.unwrap());
    assert!(reopened.projection_is_clear().await.unwrap());
    assert_eq!(trial.snapshot(&f.pool).await, committed_reach);
    println!("FLOW_HLL_ENGINE_ATOMIC_OK scopes=2 rollback=true replay=true batches=3");
    assert!(reopened.capacity_reconciled().await.unwrap());
    let unique: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT sum(opportunities)::bigint,sum(rendered)::bigint,
         sum(views)::bigint,sum(clicks)::bigint FROM flow_engine_hourly
         WHERE book_id=ANY($1::bigint[])",
    )
    .bind(&f.books)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(unique, (65, 3, 1, 1));
    assert!(!reopened.reap_next(30_000).await.unwrap());
    let pending: i64 =
        sqlx::query_scalar("SELECT sum(pending_receipts)::bigint FROM public.flow_engine_capacity")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(pending, 0);
    // Test cleanup of its own still-live page. Runtime cleanup cannot reap it.
    let mut tx = f.pool.begin().await.unwrap();
    sqlx::query("DELETE FROM public.flow_engine_receipts WHERE page=$1")
        .bind(digest.as_slice())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.flow_engine_pages WHERE digest=$1")
        .bind(digest.as_slice())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE public.flow_engine_capacity SET live_cards=live_cards-65 WHERE shard=$1")
        .bind(i16::from(digest[0] % 16))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.flow_engine_hourly WHERE book_id=ANY($1::bigint[])")
        .bind(&f.books)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    trial.check_grouped(&f.pool, f.card(0)).await;
    trial.remove(&f).await;
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn engine_batch_projects_eight_pages_and_rolls_back_as_one() {
    let f = Fixture::new(2).await;
    let store = PgFlowEngine::new(f.pool.clone());
    let now = PgExposureHealth::new(f.pool.clone())
        .clock_ms()
        .await
        .unwrap();
    let bucket = now - now % 3_600_000 - 7_200_000;
    let keys = Keyring::new(Key::new(19, [19; 32]).unwrap(), None).unwrap();
    let cards = [f.card(0), f.card(0), f.card(1)];
    // Ten historical journal fixtures across two distinct hours. Each page
    // has two admitted frames carrying overlapping occurrence masks.
    let mut tx = f.pool.begin().await.unwrap();
    for index in 0..10_i64 {
        let issued = bucket + (index / 5) * 3_600_000;
        let (_, row) = keys.issue(issued, &cards).unwrap();
        let shard = i16::from(row.digest[0] % 16);
        sqlx::query(
            "INSERT INTO public.flow_engine_pages(digest,shard,key_id,nonce,manifest,cards,
             issued_ms,expires_ms,last_ordinal,pending_count)
             VALUES($1,$2,$3,$4,$5,3,$6,$7,2,2)",
        )
        .bind(row.digest.as_slice())
        .bind(shard)
        .bind(i64::from(row.key_id))
        .bind(row.nonce.as_slice())
        .bind(&row.manifest)
        .bind(row.issued_ms)
        .bind(row.expires_ms)
        .execute(&mut *tx)
        .await
        .unwrap();
        for sequence in 1..=2_i16 {
            sqlx::query(
                "INSERT INTO public.flow_engine_receipts(page,sequence,ordinal,request_digest,
                 accepted_ms,rendered,viewed,clicked) VALUES($1,$2,$2,$3,$4,$5,$6,$7)",
            )
            .bind(row.digest.as_slice())
            .bind(sequence)
            .bind([sequence as u8; 32].as_slice())
            .bind(issued + 1000)
            .bind(1_u128.to_le_bytes().as_slice())
            .bind(2_u128.to_le_bytes().as_slice())
            .bind(4_u128.to_le_bytes().as_slice())
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        sqlx::query(
            "UPDATE public.flow_engine_capacity SET live_cards=live_cards+3,
             pending_receipts=pending_receipts+2 WHERE shard=$1",
        )
        .bind(shard)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    let mut held = f.pool.begin().await.unwrap();
    sqlx::query(
        "SELECT shard FROM flow_engine_capacity WHERE shard=(
           SELECT shard FROM flow_engine_pages
           WHERE NOT opportunities_applied ORDER BY issued_ms,digest LIMIT 1
         ) FOR UPDATE",
    )
    .fetch_one(&mut *held)
    .await
    .unwrap();
    assert!(store.project_batch().await.is_err());
    held.rollback().await.unwrap();
    let untouched: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM flow_engine_pages WHERE NOT opportunities_applied),
         (SELECT count(*) FROM flow_engine_receipts WHERE NOT applied),
         (SELECT count(*) FROM flow_engine_hourly WHERE book_id=ANY($1::bigint[]))",
    )
    .bind(&f.books)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(untouched, (10, 20, 0));
    assert!(store.capacity_reconciled().await.unwrap());

    // A foreign-key lookup of a different page takes KEY SHARE on the
    // shard. Counter projection must coexist with it, but not with the
    // exclusive writer lock exercised above.
    let mut fk_reader = f.pool.begin().await.unwrap();
    sqlx::query("SELECT shard FROM flow_engine_capacity ORDER BY shard FOR KEY SHARE")
        .fetch_all(&mut *fk_reader)
        .await
        .unwrap();
    assert!(store.project_batch().await.unwrap());
    fk_reader.rollback().await.unwrap();
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM flow_engine_pages WHERE NOT opportunities_applied",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(remaining, 2);
    assert!(!store.projection_is_clear().await.unwrap());
    assert!(store.project_batch().await.unwrap());
    assert!(!store.project_batch().await.unwrap());
    assert!(store.projection_is_clear().await.unwrap());
    assert!(store.capacity_reconciled().await.unwrap());

    let actual: Vec<(i64, i64, i64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT bucket_ms,book_id,opportunities,rendered,views,clicks,duplicate_bits
         FROM flow_engine_hourly WHERE book_id=ANY($1::bigint[])
         ORDER BY bucket_ms,book_id",
    )
    .bind(&f.books)
    .fetch_all(&f.pool)
    .await
    .unwrap();
    let mut expected = Vec::new();
    for hour in [bucket, bucket + 3_600_000] {
        expected.push((hour, f.books[0], 10, 10, 5, 0, 10));
        expected.push((hour, f.books[1], 5, 5, 0, 5, 5));
    }
    expected.sort_unstable();
    assert_eq!(actual, expected);
    for _ in 0..10 {
        assert!(store.reap_next(30_000).await.unwrap());
    }
    assert!(!store.reap_next(30_000).await.unwrap());
    assert!(store.capacity_reconciled().await.unwrap());
    sqlx::query("DELETE FROM flow_engine_hourly WHERE book_id=ANY($1::bigint[])")
        .bind(&f.books)
        .execute(&f.pool)
        .await
        .unwrap();
    f.cleanup().await;
    println!("FLOW_BATCH_EIGHT_PAGE_ATOMIC_ROLLUP_OK");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn engine_expired_pending_receipt_survives_until_projected() {
    let f = Fixture::new(2).await;
    let health = PgExposureHealth::new(f.pool.clone());
    let now = health.clock_ms().await.unwrap();
    let keys = Keyring::new(Key::new(9, [9; 32]).unwrap(), None).unwrap();
    let cards = [f.card(0), f.card(0), f.card(1)];
    // Historical accepted fixture, not a production clock override.
    let (tag, row) = keys.issue(now - 182 * 86_400_000, &cards).unwrap();
    let shard = i16::from(row.digest[0] % 16);
    let mut tx = f.pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO public.flow_engine_pages(digest,shard,key_id,nonce,manifest,cards,
         issued_ms,expires_ms,last_ordinal,pending_count,heartbeat_mask) VALUES($1,$2,$3,$4,$5,3,$6,$7,1,1,5)",
    )
    .bind(row.digest.as_slice())
    .bind(shard)
    .bind(i64::from(row.key_id))
    .bind(row.nonce.as_slice())
    .bind(&row.manifest)
    .bind(row.issued_ms)
    .bind(row.expires_ms)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO public.flow_engine_receipts(page,sequence,ordinal,request_digest,
         accepted_ms,rendered,viewed,clicked) VALUES($1,1,1,$2,$3,$4,$5,$6)",
    )
    .bind(row.digest.as_slice())
    .bind([1_u8; 32].as_slice())
    .bind(row.issued_ms + 1000)
    .bind([0_u8; 16].as_slice())
    .bind(1_u128.to_le_bytes().as_slice())
    .bind(3_u128.to_le_bytes().as_slice())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE public.flow_engine_capacity SET live_cards=live_cards+3,
         pending_receipts=pending_receipts+1 WHERE shard=$1",
    )
    .bind(shard)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let store = PgFlowEngine::new(f.pool.clone());
    // An expired historical page may retain a committed bit, but cannot admit a new one.
    let lease = health
        .start_epoch(
            &worker_registration_key().unwrap(),
            None,
            now,
            HealthCounters::default(),
        )
        .await
        .unwrap();
    let mut heartbeat = [0_u8; 34];
    heartbeat[..2].copy_from_slice(&[2, 1]);
    heartbeat[2..].copy_from_slice(&tag);
    let replay = store
        .append_heartbeat(&keys, &heartbeat, lease.epoch)
        .await
        .unwrap();
    assert!(!replay);
    heartbeat[1] = 2;
    assert!(matches!(
        store.append_heartbeat(&keys, &heartbeat, lease.epoch).await,
        Err(tor_recommendations::domain::exposure::ExposureError::Expired)
    ));
    assert!(!store.reap_next(30_000).await.unwrap());
    assert!(!store.projection_is_clear().await.unwrap());
    let mut blocker = f.pool.begin().await.unwrap();
    sqlx::query("SELECT digest FROM flow_engine_pages WHERE digest=$1 FOR UPDATE")
        .bind(row.digest.as_slice())
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    // SKIP LOCKED reports no work, not completion.
    assert!(!store.project_next().await.unwrap());
    assert!(!store.projection_is_clear().await.unwrap());
    blocker.rollback().await.unwrap();
    assert!(store.project_next().await.unwrap());
    assert!(store.projection_is_clear().await.unwrap());
    // Retention must not erase the aggregate that reaping still needs.
    assert_eq!(store.prune_hourly().await.unwrap(), 0);
    assert!(store.reap_next(30_000).await.unwrap());
    assert!(!store.reap_next(30_000).await.unwrap());
    let bucket = row.issued_ms / 3_600_000 * 3_600_000;
    let observed: (i64, i64) = sqlx::query_as(
        "SELECT observed_pages,observed_slots FROM flow_engine_heartbeat_hourly WHERE bucket_ms=$1",
    )
    .bind(bucket)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(observed, (1, 2));
    for (index, expected) in [(0, (2, 2, 1, 1)), (1, (1, 0, 0, 1))] {
        let actual: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT opportunities,rendered,views,expired_unobserved
             FROM public.flow_engine_hourly WHERE book_id=$1",
        )
        .bind(f.books[index])
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(actual, expected);
    }
    let discovery: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT finalized_occurrences,finalized_views,finalized_clicks,view_click_pairs
         FROM flow_engine_hourly WHERE book_id=$1",
    )
    .bind(f.books[0])
    .fetch_one(&f.pool)
    .await
    .unwrap();
    // Two distinct occurrences of the same book: both clicked, only one viewed.
    assert_eq!(discovery, (2, 1, 2, 1));
    let remaining: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM public.flow_engine_pages WHERE digest=$1)
           +(SELECT count(*) FROM public.flow_engine_receipts WHERE page=$1)",
    )
    .bind(row.digest.as_slice())
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(remaining, 0);
    let reserved: (i64, i64) = sqlx::query_as(
        "SELECT live_cards,pending_receipts FROM public.flow_engine_capacity WHERE shard=$1",
    )
    .bind(shard)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(reserved, (0, 0));
    let recent = now - now % 3_600_000;
    sqlx::query(
        "INSERT INTO public.flow_engine_hourly(bucket_ms,book_id,surface,campaign_id,slot,opportunities)
         VALUES($1,$2,'home',0,'',1)",
    )
    .bind(recent)
    .bind(f.books[0])
    .execute(&f.pool)
    .await
    .unwrap();
    assert_eq!(store.prune_hourly().await.unwrap(), 2);
    let expired: i64 =
        sqlx::query_scalar("SELECT count(*) FROM flow_engine_heartbeat_hourly WHERE bucket_ms=$1")
            .bind(bucket)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(expired, 0);
    let surviving: Vec<i64> = sqlx::query_scalar(
        "SELECT bucket_ms FROM public.flow_engine_hourly WHERE book_id=ANY($1::bigint[])",
    )
    .bind(&f.books)
    .fetch_all(&f.pool)
    .await
    .unwrap();
    assert_eq!(surviving, vec![recent]);
    sqlx::query("DELETE FROM public.flow_engine_hourly WHERE book_id=ANY($1::bigint[])")
        .bind(&f.books)
        .execute(&f.pool)
        .await
        .unwrap();
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn engine_closed_hour_diagnostic_distinguishes_keys_and_replay_metrics() {
    let f = Fixture::new(2).await;
    let store = PgFlowEngine::new(f.pool.clone());
    let now = PgExposureHealth::new(f.pool.clone())
        .clock_ms()
        .await
        .unwrap();
    let bucket = now - now % 3_600_000 - 7_200_000;
    // Independent report fixtures: this checks diagnostic SQL, not browser parity.
    sqlx::query(
        "INSERT INTO public.flow_observation_hourly(bucket,book_id,surface,opportunities,rendered,views,clicks,replayed)
         SELECT to_timestamp($1::bigint::double precision/1000),x,'home',2,1,1,0,9
         FROM unnest($2::bigint[]) x",
    )
    .bind(bucket)
    .bind(&f.books)
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO public.flow_engine_hourly(bucket_ms,book_id,surface,campaign_id,slot,
         opportunities,rendered,views,clicks,duplicate_bits) VALUES($1,$2,'home',0,'',2,1,1,0,3)",
    )
    .bind(bucket)
    .bind(f.books[0])
    .execute(&f.pool)
    .await
    .unwrap();
    let compared = store.compare_closed_hour(bucket, &f.books).await.unwrap();
    assert_eq!(compared.matching_keys, 1);
    assert_eq!(compared.differing_keys, 0);
    assert_eq!(compared.legacy_only, 1);
    assert_eq!(compared.compact_only, 0);
    assert_eq!(compared.legacy_replayed, 18);
    assert_eq!(compared.compact_duplicate_bits, 3);
    assert!(compared.settled);
    let unknown = store.discovery_closed_hour(bucket, &f.books).await.unwrap();
    assert!(unknown.settled);
    assert_eq!(unknown.rows.len(), 1);
    assert_eq!(unknown.rows[0].finalized, None);
    assert!(!unknown.rows[0].cohort_complete);
    assert_eq!(unknown.rows[0].projected_rendered, 1);
    assert_eq!(unknown.rows[0].duplicate_bits, 3);
    assert!(!unknown.rows[0].coverage_sufficient);
    sqlx::query("UPDATE public.flow_engine_hourly SET views=0 WHERE book_id=$1")
        .bind(f.books[0])
        .execute(&f.pool)
        .await
        .unwrap();
    let changed = store.compare_closed_hour(bucket, &f.books).await.unwrap();
    assert_eq!(changed.matching_keys, 0);
    assert_eq!(changed.differing_keys, 1);
    assert!(store
        .compare_closed_hour(bucket + 1, &f.books)
        .await
        .is_err());
    assert!(store.compare_closed_hour(bucket, &[]).await.is_err());
    sqlx::query(
        "UPDATE public.flow_engine_hourly SET views=1,clicks=1,expired_unobserved=1,
         finalized_occurrences=2,finalized_views=1,finalized_clicks=1,view_click_pairs=1
         WHERE book_id=$1",
    )
    .bind(f.books[0])
    .execute(&f.pool)
    .await
    .unwrap();
    let known = store.discovery_closed_hour(bucket, &f.books).await.unwrap();
    assert!(known.rows[0].cohort_complete);
    let counts = known.rows[0].finalized.unwrap();
    assert_eq!((counts.occurrences, counts.views, counts.clicks), (2, 1, 1));
    assert_eq!(counts.view_click_pairs, 1);
    sqlx::query("DELETE FROM public.flow_engine_hourly WHERE book_id=ANY($1::bigint[])")
        .bind(&f.books)
        .execute(&f.pool)
        .await
        .unwrap();
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn engine_rejects_impossible_view_age_without_rewriting_receipts() {
    let f = Fixture::new(1).await;
    let health = PgExposureHealth::new(f.pool.clone());
    let now = health.clock_ms().await.unwrap();
    let lease = health
        .start_epoch(
            &worker_registration_key().unwrap(),
            None,
            now,
            HealthCounters::default(),
        )
        .await
        .unwrap();
    let store = PgFlowEngine::new(f.pool.clone());
    let keys = Keyring::new(Key::new(11, [11; 32]).unwrap(), None).unwrap();
    let tag = store
        .register_organic(&keys, &[f.card(0)], lease.epoch)
        .await
        .unwrap();
    let digest: Tag = Sha256::digest(tag).into();
    let mut frame = vec![0_u8; 43];
    frame[..4].copy_from_slice(&[1, 1, 1, 0]);
    frame[4..36].copy_from_slice(&tag);
    frame[36..40].copy_from_slice(&[1, 1, 1, 188]);
    frame[40..43].copy_from_slice(&900_000_u32.to_le_bytes()[..3]);
    assert_eq!(
        store
            .append_organic(&keys, &frame, None, lease.epoch)
            .await
            .unwrap(),
        EngineReceipt::Stored([1, 0, 1])
    );
    tokio::time::sleep(Duration::from_millis(1050)).await;
    assert_eq!(
        store
            .append_organic(&keys, &frame, None, lease.epoch)
            .await
            .unwrap(),
        EngineReceipt::Existing([1, 0, 1])
    );
    frame[40..43].copy_from_slice(&1000_u32.to_le_bytes()[..3]);
    assert_eq!(
        store
            .append_organic(&keys, &frame, None, lease.epoch)
            .await
            .unwrap(),
        EngineReceipt::Conflict
    );
    frame[2] = 2;
    assert_eq!(
        store
            .append_organic(&keys, &frame, None, lease.epoch)
            .await
            .unwrap(),
        EngineReceipt::Stored([1, 1, 1])
    );
    assert!(store.project_next().await.unwrap());
    assert!(store.projection_is_clear().await.unwrap());
    assert!(store.capacity_reconciled().await.unwrap());
    let counts: (i64, i64, i64) =
        sqlx::query_as("SELECT rendered,views,clicks FROM flow_engine_hourly WHERE book_id=$1")
            .bind(f.books[0])
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(counts, (1, 1, 1));
    let mut tx = f.pool.begin().await.unwrap();
    sqlx::query("DELETE FROM public.flow_engine_receipts WHERE page=$1")
        .bind(digest.as_slice())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.flow_engine_pages WHERE digest=$1")
        .bind(digest.as_slice())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE public.flow_engine_capacity SET live_cards=live_cards-1 WHERE shard=$1")
        .bind(i16::from(digest[0] % 16))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM public.flow_engine_hourly WHERE book_id=$1")
        .bind(f.books[0])
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    f.cleanup().await;
}
