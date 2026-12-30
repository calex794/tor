//! Exact admission boundaries, fixed book offsets and no cadence drift.
use super::*;

async fn pool() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    PgPool::connect(&url).await.unwrap()
}

async fn spread_book(pool: &PgPool, owner: i64, domain: &str) -> (i64, i64) {
    for _ in 0..32 {
        let id = book(pool, owner).await;
        let offset: i32 = sqlx::query_scalar("SELECT tor_schedule_jitter_seconds($1,$2)")
            .bind(id)
            .bind(domain)
            .fetch_one(pool)
            .await
            .unwrap();
        if offset >= 120 {
            sqlx::query("UPDATE books SET visibility='public' WHERE id=$1")
                .bind(id)
                .execute(pool)
                .await
                .unwrap();
            return (id, i64::from(offset));
        }
    }
    panic!("expected a nontrivial dispatch offset");
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn jitter_distribution_covers_all_seconds_without_minute_bursts() {
    let pool = pool().await;
    for domain in ["drop-u-v1", "s058-v1"] {
        let (min, max, buckets, peak): (i32, i32, i64, i64) = sqlx::query_as(
            "SELECT min(j),max(j),count(*),max(n)
             FROM (SELECT tor_schedule_jitter_seconds(id,$1) AS j,count(*) AS n
                   FROM generate_series(1::bigint,10000) AS ids(id) GROUP BY j) AS bins",
        )
        .bind(domain)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((min, max, buckets), (0, 300, 301));
        assert!(peak < 80);
        let peak_tick: i64 = sqlx::query_scalar(
            "SELECT max(n) FROM (
               SELECT count(*) AS n FROM generate_series(1::bigint,10000) AS ids(id)
               GROUP BY tor_schedule_jitter_seconds(id,$1)/15
             ) AS ticks",
        )
        .bind(domain)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(peak_tick < 650);
        println!("SCHEDULE_JITTER_DISTRIBUTION_OK domain={domain} books=10000 buckets={buckets} peak_second={peak} peak_15s={peak_tick}");
    }
    let collisions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM generate_series(1::bigint,10000) AS ids(id)
         WHERE tor_schedule_jitter_seconds(id,'drop-u-v1') =
               tor_schedule_jitter_seconds(id,'s058-v1')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(collisions < 100);
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn jitter_paid_admission_preserves_exact_target_and_lease_recovery() {
    let pool = pool().await;
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let (book, offset) = spread_book(&pool, owner, "drop-u-v1").await;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 1,
        moscow_minute: 720,
        configured_cap: 3,
    };
    service
        .save_paid_opening_book_settings(&digest, book, (1, 0), PaidOpeningWrite::Override(cadence))
        .await
        .unwrap();
    let snapshot = service
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let target = epoch(&pool, "2020-01-01 09:00:00+00").await;
    let planned = plan(&pool, snapshot, target).await;
    assert_eq!(planned.target_unix, target);
    let dispatch = target + offset;
    let stored: i64 = sqlx::query_scalar(
        "SELECT extract(epoch FROM dispatch_at)::bigint FROM book_paid_free_opening_slots
         WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, dispatch);
    assert!(service
        .claim_bound_paid_opening_slot_at_with_jitter(dispatch - 1, true)
        .await
        .unwrap()
        .is_none());
    let restarted = PgAuthoring::new(pool.clone());
    let (first, second) = tokio::join!(
        service.claim_bound_paid_opening_slot_at_with_jitter(dispatch, true),
        restarted.claim_bound_paid_opening_slot_at_with_jitter(dispatch, true)
    );
    let claims: Vec<_> = [first.unwrap(), second.unwrap()]
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(claims.len(), 1);
    let claim = &claims[0];
    assert_eq!(
        (claim.book_id, claim.target_unix, claim.claim_epoch),
        (book, target, 1)
    );
    assert_eq!(plan(&pool, snapshot, dispatch + 1).await, planned);
    assert!(restarted
        .claim_bound_paid_opening_slot_at_with_jitter(dispatch + 119, true)
        .await
        .unwrap()
        .is_none());
    let recovered = restarted
        .claim_bound_paid_opening_slot_at_with_jitter(dispatch + 120, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            recovered.book_id,
            recovered.target_unix,
            recovered.claim_epoch
        ),
        (book, target, 2)
    );
    assert_eq!(recovered.verified_chapters, 0);
    let remaining: i32 = sqlx::query_scalar(
        "SELECT remaining_openings FROM book_paid_opening_execution_caps WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, 3);
    service
        .save_paid_opening_book_settings(&digest, book, (1, 1), PaidOpeningWrite::Off)
        .await
        .unwrap();
    println!("SCHEDULE_JITTER_DROP_U_OK offset={offset} claims=2 verified=0 remaining=3");
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn jitter_s058_publication_keeps_nominal_order_and_next_cursor() {
    let pool = pool().await;
    let service = PgAuthoring::new(pool.clone());
    let (owner, _) = actor(&pool).await;
    let (book, offset) = spread_book(&pool, owner, "s058-v1").await;
    let mut chapter_ids = Vec::new();
    for number in [1, 2] {
        let key = format!("{number:043}");
        let saved = service
            .create_pending_free_chapter(
                owner,
                &save_chapter(SaveChapterRequest {
                    book_id: book as u64,
                    chapter_id: None,
                    number,
                    expected_revision: 0,
                    title: "Jitter witness",
                    body: "Exact chapter body",
                    access: "free",
                    price_amount: 0,
                    command_key: &key,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        chapter_ids.push(saved.chapter_id);
    }
    // Exercise two real, recently overdue Moscow slots. Historical dates
    // are intentionally skipped by the missed-slot recovery policy.
    let (target, first, second): (i64, String, String) = sqlx::query_as(
        "WITH t AS (SELECT date_trunc('minute',clock_timestamp())-interval '10 minutes' AS ts),
              nominal AS (SELECT CASE WHEN to_char(ts AT TIME ZONE 'Europe/Moscow','HH24:MI')='23:59'
                                      THEN ts-interval '1 minute' ELSE ts END AS ts FROM t)
         SELECT extract(epoch FROM ts)::bigint,
                to_char(ts AT TIME ZONE 'Europe/Moscow','HH24:MI'),
                to_char((ts+interval '1 minute') AT TIME ZONE 'Europe/Moscow','HH24:MI')
         FROM nominal",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    service
        .replace_book_delayed_schedule(owner, book, true, 1, &[first, second])
        .await
        .unwrap();
    // With at least 120 seconds of fixed offset, a nominal time in the
    // current minute cannot yet be dispatched. No wall-clock sleep.
    sqlx::query(
        "UPDATE book_delayed_publication_settings
         SET next_slot_at=date_trunc('minute',clock_timestamp()),next_slot_index=0
         WHERE book_id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    assert!(service
        .claim_due_book_slot_scoped_with_jitter(&"a".repeat(43), true, true)
        .await
        .unwrap()
        .is_none());
    let before: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chapter_publications p JOIN chapters c ON c.id=p.chapter_id
         WHERE c.book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(before, 0);
    // Set a real nominal Moscow slot in the past, and publish both ordered
    // chapters. The next cursor is always the author's clock, not dispatch.
    sqlx::query(
        "UPDATE book_delayed_publication_settings
         SET anchor_date=(to_timestamp($2::bigint::double precision) AT TIME ZONE 'Europe/Moscow')::date,
             next_slot_at=to_timestamp($2::bigint::double precision),
             next_slot_index=0 WHERE book_id=$1",
    )
    .bind(book)
    .bind(target)
    .execute(&pool)
    .await
    .unwrap();
    for (index, chapter) in chapter_ids.iter().enumerate() {
        let token = format!("{:043}", index + 10);
        let claim = service
            .claim_due_book_slot_scoped_with_jitter(&token, true, true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claim.book_id, book);
        assert_eq!(claim.slot_index, i32::try_from(index).unwrap());
        service
            .bind_book_slot_frontier(&claim, &token)
            .await
            .unwrap();
        service
            .release_bound_book_slot(&claim, &token)
            .await
            .unwrap();
        let published: i64 =
            sqlx::query_scalar("SELECT count(*) FROM chapter_publications WHERE chapter_id=$1")
                .bind(chapter)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(published, 1);
        let (nominal, effective): (i64, i64) = sqlx::query_as(
            "SELECT extract(epoch FROM next_slot_at)::bigint,
                    extract(epoch FROM dispatch_at)::bigint
             FROM book_delayed_publication_settings WHERE book_id=$1",
        )
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(nominal, target + if index == 0 { 60 } else { 86_400 });
        assert_eq!(effective, nominal + offset);
    }
    sqlx::query(
        "UPDATE book_delayed_publication_settings SET enabled=false,anchor_date=NULL,
                next_slot_at=NULL,next_slot_index=NULL WHERE book_id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    println!("SCHEDULE_JITTER_S058_OK offset={offset} chapters=2 drift=0");
}
