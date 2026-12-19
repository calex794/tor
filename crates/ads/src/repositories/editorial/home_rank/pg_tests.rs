//! Exact full HOME-05F4 candidate and allocation oracle for the indexed route.
use super::super::{home::cards_from_rows, PgEditorial};
use super::*;
use crate::{domain::home_policy::HomePolicy, services::home::HomeShelfStore};

mod fixture;
mod guest_authority;
mod journal;
mod publication;
mod retention;
use fixture::Fixture;

type Candidate = (
    i64,
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i16>,
    Option<i64>,
    bool,
    i64,
    i64,
    bool,
    (Vec<String>, Vec<String>, Vec<String>),
);

fn candidates(rows: &[PgRow]) -> Vec<Candidate> {
    let mut keys: Vec<Candidate> = rows
        .iter()
        .map(|r| {
            (
                r.get("book_id"),
                r.get("title"),
                r.get("owner_user_id"),
                r.get("campaign_id"),
                r.get("revision"),
                r.get("priority"),
                r.get("daily_view_target"),
                r.get("pacing_eligible"),
                r.get("bucket"),
                r.get("now_epoch"),
                r.get("relevant"),
                (
                    r.get("score_genres"),
                    r.get("score_tags"),
                    r.get("score_fandoms"),
                ),
            )
        })
        .collect();
    keys.sort_unstable_by_key(|r| r.0);
    keys
}

async fn published(cache: &Cache) -> Arc<Generation> {
    let _refresh = tokio::time::timeout(Duration::from_secs(12), cache.refresh_gate.lock())
        .await
        .expect("actual detached refresh completion");
    cache.slot.lock().await.current.as_ref().unwrap().clone()
}

async fn parity(
    fixture: &Fixture,
    generation: &Generation,
    viewer: Option<&Viewer>,
    interests: &ReaderInterests,
    excluded: &[i64],
) -> Vec<Candidate> {
    let mut tx = begin_read(&fixture.pool).await.unwrap();
    let actual = read_generation(&mut tx, generation, viewer, interests, excluded)
        .await
        .expect("optimized path must not use fallback")
        .expect("optimized path must have an exact current generation");
    let expected = PgEditorial::sql_home_rows_in(&mut tx, viewer, interests, excluded)
        .await
        .unwrap();
    let receipt = candidates(&actual);
    assert_eq!(receipt, candidates(&expected));
    // Compare the hydration boundary itself on the same live snapshot.
    // Include candidates not selected by Rust (including tier-denied rows
    // and hidden/read books) so an allocator cannot conceal a gate error.
    let (_, _, valid, level, _, hidden, topics_excluded) =
        sqlx::query_as::<_, Authority>(include_str!("authority.sql"))
            .bind(viewer.map(|v| v.user_id))
            .bind(viewer.map(|v| v.session_digest.as_slice()))
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    if valid && !topics_excluded && hidden.len() <= MAX_HIDDEN {
        let ids = fixture.ids[..512]
            .iter()
            .copied()
            .filter(|id| !excluded.contains(id))
            .collect::<Vec<_>>();
        let original = sqlx::query(HYDRATE_REFERENCE)
            .bind(viewer.map(|v| v.user_id))
            .bind(viewer.map(|v| v.session_digest.as_slice()))
            .bind(&ids)
            .bind(interests.genres())
            .bind(interests.tags())
            .bind(interests.fandoms())
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        let keyed = sqlx::query(HYDRATE)
            .bind(level)
            .bind(&hidden)
            .bind(&ids)
            .bind(interests.genres())
            .bind(interests.tags())
            .bind(interests.fandoms())
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert_eq!(candidates(&keyed), candidates(&original));
    }
    let policies = [
        HomePolicy::default(),
        HomePolicy::new(20, 3, 80, 30, 17).unwrap(),
        HomePolicy::new(10, 0, 0, 30, 10).unwrap(),
    ];
    // One additional full reference query per policy, all in the same RR
    // transaction. No arbitrary wall clock or fallback can mask a mismatch.
    for policy in policies {
        let expected = PgEditorial::sql_home_rows_in(&mut tx, viewer, interests, excluded)
            .await
            .unwrap();
        let actual = read_generation(&mut tx, generation, viewer, interests, excluded)
            .await
            .unwrap()
            .unwrap();
        // Compare the complete ordered cards, including promotion slot and receipt.
        let actual = cards_from_rows(actual, None, interests, policy).unwrap();
        let expected = cards_from_rows(expected, None, interests, policy).unwrap();
        assert_eq!(actual, expected);
        assert!(actual
            .iter()
            .all(|card| !excluded.contains(&card.book_id())));
    }
    tx.commit().await.unwrap();
    receipt
}

async fn neutral_parity(
    fixture: &Fixture,
    generation: &Generation,
    viewer: Option<&Viewer>,
) -> Vec<Candidate> {
    parity(
        fixture,
        generation,
        viewer,
        &ReaderInterests::default(),
        &[],
    )
    .await
}

async fn neutral_rows(cache: &Cache, pool: &PgPool) -> Result<Vec<PgRow>, EditorialError> {
    cache
        .rows(pool, None, &ReaderInterests::default(), &[])
        .await
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_unified_exact_personalization_and_recovery() {
    let fixture = Fixture::new().await;
    // Compare the actual transaction settings with the legacy setup, and
    // verify a write is rejected rather than relying on SQL string parity.
    let settings = "SELECT current_setting('transaction_isolation'),
        current_setting('transaction_read_only'),current_setting('statement_timeout'),
        current_setting('lock_timeout')";
    let mut original = fixture.pool.begin().await.unwrap();
    limits(&mut original, true).await.unwrap();
    let expected: (String, String, String, String) = sqlx::query_as(settings)
        .fetch_one(&mut *original)
        .await
        .unwrap();
    original.commit().await.unwrap();
    let mut optimized = begin_read(&fixture.pool).await.unwrap();
    let actual: (String, String, String, String) = sqlx::query_as(settings)
        .fetch_one(&mut *optimized)
        .await
        .unwrap();
    assert_eq!(actual, expected);
    assert_eq!(actual.0, "repeatable read");
    assert_eq!(actual.1, "on");
    assert_eq!(actual.2, "750ms");
    assert_eq!(actual.3, "75ms");
    let denied = sqlx::query("UPDATE books SET title=title WHERE false")
        .execute(&mut *optimized)
        .await
        .unwrap_err();
    assert_eq!(
        denied
            .as_database_error()
            .and_then(|db| db.code())
            .as_deref(),
        Some("25006")
    );
    optimized.rollback().await.unwrap();
    let store = PgEditorial::new_with_ranked_home(fixture.pool.clone());
    let cache = store.home_rank.as_ref().unwrap();
    let tag = format!("{}preferred", fixture.prefix);
    let weak = format!("{}weak", fixture.prefix);
    let fandom = format!("{}fandom", fixture.prefix);
    // Mix preferences across both organic and editorial inventory,
    // with sparse strong matches and a separate weaker term.
    sqlx::query("UPDATE books SET tags=ARRAY[$2::text] WHERE id=ANY($1::bigint[])")
        .bind(&fixture.ids[..180])
        .bind(&tag)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE books SET tags=ARRAY[$2::text] WHERE id=ANY($1::bigint[])")
        .bind(&fixture.ids[180..480])
        .bind(&weak)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE books SET fandoms=ARRAY[$2::text] WHERE id=ANY($1::bigint[])")
        .bind(&fixture.ids[500..600])
        .bind(&fandom)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let interests = ReaderInterests::with_weighted_topics(
        vec![],
        vec![(tag.clone(), 8), (weak, 1)],
        vec![(fandom, 4)],
    );
    let empty = ReaderInterests::default();
    let reserved = [fixture.ids[3], fixture.ids[360], fixture.ids[541]];
    let hidden = fixture.ids[4];
    sqlx::query(
        "INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
                 VALUES($1,$2,true,1,now()+interval '1 day')",
    )
    .bind(fixture.reader.user_id)
    .bind(hidden)
    .execute(&fixture.pool)
    .await
    .unwrap();

    cache.refresh(&fixture.pool, None);
    let first = published(cache).await;
    assert_eq!(first.kind, snapshot::Kind::Full);
    // Avoid the end of a real authority window during this fixture.
    let stamp: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000000)::bigint")
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    let first = if first.token.2.saturating_sub(stamp) < 15_000_000 {
        let wait = first.token.2.saturating_sub(stamp).max(0);
        tokio::time::sleep(Duration::from_micros(wait as u64 + 100_000)).await;
        cache.slot.lock().await.next_refresh = None;
        cache.refresh(&fixture.pool, Some(first.token));
        let next = published(cache).await;
        drop(first);
        next
    } else {
        first
    };
    parity(&fixture, &first, None, &empty, &reserved).await;
    parity(&fixture, &first, Some(&fixture.reader), &empty, &reserved).await;
    parity(
        &fixture,
        &first,
        Some(&fixture.reader),
        &interests,
        &reserved,
    )
    .await;

    // Label-only changes are transactional. A reader must reject the old
    // generation before hydration and use the exact SQL fallback.
    let changed = fixture.ids[605];
    sqlx::query("UPDATE books SET tags=ARRAY[$2::text] WHERE id=$1")
        .bind(changed)
        .bind(&tag)
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(fixture.revision().await, first.token.0 + 1);
    let mut tx = fixture.pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    assert!(read_generation(
        &mut tx,
        &first,
        Some(&fixture.reader),
        &interests,
        &reserved
    )
    .await
    .unwrap()
    .is_none());
    tx.commit().await.unwrap();
    retention::allow_refresh(cache).await;
    cache.refresh(&fixture.pool, Some(first.token));
    let refreshed = published(cache).await;
    assert_eq!(refreshed.kind, snapshot::Kind::Delta(1));
    assert_eq!(refreshed.token.0, first.token.0 + 1);
    drop(first);
    let first = refreshed;
    parity(
        &fixture,
        &first,
        Some(&fixture.reader),
        &interests,
        &reserved,
    )
    .await;

    let invalid = Viewer {
        user_id: fixture.reader.user_id,
        session_digest: [0; 32],
    };
    parity(&fixture, &first, Some(&invalid), &interests, &reserved).await;

    // A real held-book commit invalidates the old generation. New requests
    // cannot use the old candidate set, even if it is still resident.
    let held = fixture.ids[5];
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(held)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let mut tx = fixture.pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    assert!(read_generation(
        &mut tx,
        &first,
        Some(&fixture.reader),
        &interests,
        &reserved
    )
    .await
    .unwrap()
    .is_none());
    tx.commit().await.unwrap();
    cache.slot.lock().await.next_refresh = None;
    cache.refresh(&fixture.pool, Some(first.token));
    let next = published(cache).await;
    assert_eq!(next.kind, snapshot::Kind::Delta(1));
    assert_eq!(next.token.0, first.token.0 + 1);
    drop(first);
    parity(
        &fixture,
        &next,
        Some(&fixture.reader),
        &interests,
        &reserved,
    )
    .await;

    // Topic exclusions must not be silently weakened to an ID subset.
    sqlx::query(
        "INSERT INTO rec_topic_preferences(user_id,revision,excluded_tags)
                 VALUES($1,1,ARRAY[$2::text])",
    )
    .bind(fixture.reader.user_id)
    .bind(&tag)
    .execute(&fixture.pool)
    .await
    .unwrap();
    assert!(matches!(
        cache
            .rows(&fixture.pool, Some(&fixture.reader), &interests, &reserved)
            .await,
        Err(EditorialError::Unavailable)
    ));
    let fallback = store
        .home_cards_configured(
            Some(&fixture.reader),
            None,
            Some(&interests),
            &reserved,
            HomePolicy::default(),
        )
        .await
        .unwrap();
    assert!(fallback.iter().all(|card| {
        let id = card.book_id();
        !fixture.ids[..180].contains(&id)
            && id != changed
            && id != hidden
            && id != held
            && !reserved.contains(&id)
    }));
    sqlx::query("DELETE FROM rec_topic_preferences WHERE user_id=$1")
        .bind(fixture.reader.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    fixture.clean().await;
    println!("HOME_UNIFIED_PG_EXACT_CANDIDATES_AND_CONFIGURED_CARDS_PASS");
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_unified_match_overflow_is_not_truncated() {
    let fixture = Fixture::new().await;
    let tag = format!("{}common", fixture.prefix);
    sqlx::query(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,tags)
         SELECT $1||'common:'||g::text,'ru','Common fixture','public','basic',ARRAY[$2::text]
         FROM generate_series(1,4097) g",
    )
    .bind(&fixture.prefix)
    .bind(&tag)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let interests = ReaderInterests::new(vec![], vec![tag]);
    let mut tx = fixture.pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    assert!(matches!(
        matching_ids(&mut tx, &interests).await,
        Err(EditorialError::Unavailable)
    ));
    tx.commit().await.unwrap();
    let store = PgEditorial::new_with_ranked_home(fixture.pool.clone());
    let cache = store.home_rank.as_ref().unwrap();
    cache.refresh(&fixture.pool, None);
    let generation = published(cache).await;
    // The historical SQL probe overflowed, but the live indexed path must
    // now deliver the same candidates and cards without invoking fallback.
    parity(
        &fixture,
        &generation,
        Some(&fixture.reader),
        &interests,
        &[],
    )
    .await;
    let cards = store
        .home_cards_configured(
            Some(&fixture.reader),
            None,
            Some(&interests),
            &[],
            HomePolicy::default(),
        )
        .await
        .unwrap();
    assert_eq!(cards.len(), 40);
    fixture.clean().await;
    println!("HOME_UNIFIED_PG_WIDE_TOPIC_INDEX_PARITY_PASS");
}
