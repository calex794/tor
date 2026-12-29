use super::{BOOK, SECOND_CHAPTER, SECOND_VERSION};
use sqlx::PgPool;
use tor_search::{
    repositories::showcases::{
        HomeRankPeriod, HomeRanksCache, PeriodScore, PgShowcases, DAY_POPULARITY_SQL,
        PERIOD_POPULARITY_LAST_SEEN_SQL, PERIOD_POPULARITY_REFERENCE_SQL,
    },
    SearchError,
};

async fn count_at(pool: &PgPool, until: i64) -> Option<i64> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(DAY_POPULARITY_SQL)
        .bind(until)
        .bind(512_i64)
        .fetch_all(pool)
        .await
        .unwrap();
    rows.into_iter()
        .find_map(|(book, readers)| (book == BOOK).then_some(readers))
}

// Run only on the already-disposable F04 fixture. Compare independent
// counting strategies over exactly the same retained, authorized facts.
async fn check_periods(pool: &PgPool, until: i64, expected: Option<(i64, i64, i64, i64)>) {
    type Row = (i64, i64, i64, i64, i64);
    let reference: Vec<Row> = sqlx::query_as(PERIOD_POPULARITY_REFERENCE_SQL)
        .bind(until)
        .bind(vec![BOOK])
        .fetch_all(pool)
        .await
        .unwrap();
    let candidate: Vec<Row> = sqlx::query_as(PERIOD_POPULARITY_LAST_SEEN_SQL)
        .bind(until)
        .bind(vec![BOOK])
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(candidate, reference);
    assert_eq!(
        reference,
        expected
            .map(|(day, week, month, all)| (BOOK, day, week, month, all))
            .into_iter()
            .collect::<Vec<_>>()
    );
    let batch = PgShowcases::new(pool.clone())
        .period_scores_for_refresh(&[BOOK as u64], until)
        .await
        .unwrap();
    assert_eq!(
        batch,
        expected
            .map(|(day, week, month, all)| PeriodScore {
                book_id: BOOK as u64,
                day: day as u64,
                week: week as u64,
                month: month as u64,
                retained_history: all as u64,
            })
            .into_iter()
            .collect::<Vec<_>>()
    );
    let visible_day = expected.and_then(|(day, _, _, _)| (day >= 3).then_some(day));
    assert_eq!(count_at(pool, until).await, visible_day);
}

pub(super) async fn verify(pool: &PgPool) {
    let pg = PgShowcases::new(pool.clone());
    let until = pg.day_popularity_snapshot().await.unwrap().until_epoch;
    for ids in [vec![], vec![0], vec![1, 1], vec![2, 1], (1..=65).collect()] {
        assert_eq!(
            pg.period_scores_for_refresh(&ids, until).await,
            Err(SearchError::Invalid)
        );
    }
    assert_eq!(
        pg.period_scores_for_refresh(&[BOOK as u64], until + 1)
            .await,
        Err(SearchError::Invalid)
    );
    assert_eq!(
        pg.period_scores_for_refresh(&[BOOK as u64], until + 7200)
            .await,
        Err(SearchError::Invalid)
    );
    assert_eq!(
        PgShowcases::new(pool.clone())
            .with_session_digest(Some([42; 32]))
            .period_scores_for_refresh(&[BOOK as u64], until)
            .await,
        Err(SearchError::Invalid)
    );
    let original: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT user_id,chapter_id,completed_at::text FROM reader_chapter_completions
         WHERE book_id=$1",
    )
    .bind(BOOK)
    .fetch_all(pool)
    .await
    .unwrap();
    // The existing fixture contains three active readers, an owner, a
    // suspended reader and two earlier readers. Re-anchor the same facts.
    sqlx::query(
        "UPDATE reader_chapter_completions SET completed_at=to_timestamp(
          ($1::bigint+CASE user_id WHEN 99805 THEN -86401 WHEN 99806 THEN 0
            WHEN 99802 THEN -86400 ELSE -3600 END)::double precision)
         WHERE book_id=$2",
    )
    .bind(until)
    .bind(BOOK)
    .execute(pool)
    .await
    .unwrap();
    // A row without its matching C event is not a verified reader.
    sqlx::query(
        "INSERT INTO reader_chapter_completions
         (user_id,book_id,chapter_id,first_version_id,source_event_id,completed_at)
         VALUES(99805,$1,$2,$3,gen_random_uuid(),
                to_timestamp(($4::bigint-3600)::double precision))",
    )
    .bind(BOOK)
    .bind(SECOND_CHAPTER)
    .bind(SECOND_VERSION)
    .bind(until)
    .execute(pool)
    .await
    .unwrap();
    // Includes the exact lower bound, excludes the upper bound, owner,
    // suspended account and unverified row. The second chapter adds no vote.
    assert_eq!(count_at(pool, until).await, Some(3));
    check_periods(pool, until, Some((3, 4, 4, 4))).await;
    sqlx::query(
        "UPDATE reader_chapter_completions SET completed_at=to_timestamp($1::double precision)
         WHERE book_id=$2 AND user_id=99803",
    )
    .bind(until)
    .bind(BOOK)
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(count_at(pool, until).await, None);
    check_periods(pool, until, Some((2, 3, 3, 3))).await;
    sqlx::query(
        "UPDATE reader_chapter_completions SET completed_at=to_timestamp(
          ($1::bigint+CASE WHEN user_id IN (99805,99806) THEN -172800 ELSE -3600 END)::double precision)
         WHERE book_id=$2",
    )
    .bind(until)
    .bind(BOOK)
    .execute(pool)
    .await
    .unwrap();

    let snapshot = pg.day_popularity_snapshot().await.unwrap();
    assert!(snapshot.rows.len() <= 512);
    assert_eq!(snapshot.until_epoch % 3600, 0);
    assert!(snapshot.rows.windows(2).all(|pair| {
        (pair[0].confirmed_readers, pair[0].book_id) > (pair[1].confirmed_readers, pair[1].book_id)
    }));
    assert_eq!(
        snapshot
            .rows
            .iter()
            .find(|row| row.book_id == BOOK as u64)
            .map(|row| row.confirmed_readers),
        Some(3)
    );
    let scoped = PgShowcases::new(pool.clone()).with_session_digest(Some([42; 32]));
    assert_eq!(
        scoped.day_popularity_snapshot().await,
        Err(SearchError::Invalid)
    );
    // Exercise every lower boundary and the retained-history-only bucket.
    // Reader 99801 has an old and a recent chapter; the old chapter cannot
    // displace the newer one. Owner, suspended and unmatched rows stay excluded.
    sqlx::query(
        "UPDATE reader_chapter_completions SET completed_at=to_timestamp(
          ($1::bigint+CASE
            WHEN user_id=99801 AND chapter_id=99821 THEN -604801
            WHEN user_id=99802 THEN -86400
            WHEN user_id=99803 THEN -2592001
            WHEN user_id=99805 AND chapter_id=99820 THEN -604800
            WHEN user_id=99806 THEN -2592000
            ELSE -3600 END)::double precision)
         WHERE book_id=$2",
    )
    .bind(until)
    .bind(BOOK)
    .execute(pool)
    .await
    .unwrap();
    check_periods(pool, until, Some((2, 3, 4, 5))).await;
    // Exercise the real complete generation and shared cache on the same
    // canonical fixture. Ranking retains exactly the same score semantics.
    let cache = HomeRanksCache::new(pool.clone());
    assert!(cache.snapshot().is_none());
    let peer = cache.clone();
    let (one, two) = tokio::join!(cache.refresh(), peer.refresh());
    assert_ne!(one.unwrap(), two.unwrap());
    assert!(!cache.refresh().await.unwrap());
    let generation = cache.snapshot().unwrap();
    let shared = peer.snapshot().unwrap();
    assert!(std::sync::Arc::ptr_eq(&generation, &shared));
    println!("TOR_HOME_RANK_SINGLEFLIGHT_OK contenders=2 builds=1");
    assert_eq!(generation.until_epoch, until);
    for (period, expected) in [
        (HomeRankPeriod::Day, None),
        (HomeRankPeriod::Week, Some(3)),
        (HomeRankPeriod::Month, Some(4)),
        (HomeRankPeriod::RetainedHistory, Some(5)),
        (HomeRankPeriod::Rising, Some(2)),
    ] {
        assert_eq!(
            generation
                .entries(period)
                .iter()
                .find(|entry| entry.book_id == BOOK as u64)
                .map(|entry| entry.score),
            expected
        );
    }
    let cards = cache.cards(HomeRankPeriod::Week, None, 12).await.unwrap();
    assert!(cards.iter().any(|book| book.id == BOOK as u64));

    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(BOOK)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(count_at(pool, until).await, None);
    check_periods(pool, until, None).await;
    assert!(!cache
        .cards(HomeRankPeriod::Week, None, 12)
        .await
        .unwrap()
        .iter()
        .any(|book| book.id == BOOK as u64));
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(BOOK)
        .execute(pool)
        .await
        .unwrap();
    // Remove only the new unmatched row; restore the weekly test's facts.
    sqlx::query(
        "DELETE FROM reader_chapter_completions
         WHERE book_id=$1 AND chapter_id=$2 AND user_id=99805",
    )
    .bind(BOOK)
    .bind(SECOND_CHAPTER)
    .execute(pool)
    .await
    .unwrap();
    for (user, chapter, completed_at) in original {
        sqlx::query(
            "UPDATE reader_chapter_completions SET completed_at=$1::text::timestamptz
             WHERE book_id=$2 AND user_id=$3 AND chapter_id=$4",
        )
        .bind(completed_at)
        .bind(BOOK)
        .bind(user)
        .bind(chapter)
        .execute(pool)
        .await
        .unwrap();
    }
}
