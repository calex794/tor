//! Installed journal, real Cache publication, and independent live SQL oracle.
use super::retention::{allow_refresh, hold_book};
use super::*;
use snapshot::Kind;

async fn replace(cache: &Cache, fixture: &Fixture, previous: &Generation) -> Arc<Generation> {
    allow_refresh(cache).await;
    cache.refresh(&fixture.pool, Some(previous.token));
    published(cache).await
}

async fn away_from_edge(cache: &Cache, fixture: &Fixture) -> Arc<Generation> {
    let old = published(cache).await;
    let stamp: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000000)::bigint")
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    if old.token.2.saturating_sub(stamp) < 10_000_000 {
        let wait = old.token.2.saturating_sub(stamp).max(0);
        tokio::time::sleep(Duration::from_micros(wait as u64 + 100_000)).await;
        return replace(cache, fixture, &old).await;
    }
    old
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_compact_runtime_delta_and_full_recovery() {
    let fixture = Fixture::new().await;
    let store = PgEditorial::new_with_ranked_home(fixture.pool.clone());
    let cache = store.home_rank.as_ref().unwrap();
    cache.refresh(&fixture.pool, None);
    let initial = published(cache).await;
    assert_eq!(initial.kind, Kind::Full);
    drop(initial);
    let first = away_from_edge(cache, &fixture).await;
    let revision = first.token.0;
    let book = fixture.ids[0];

    // The installed role may read but never forge the journal or watermark.
    for sql in [
        "UPDATE public.home_rank_retention SET floor_revision=floor_revision+1",
        "DELETE FROM public.home_rank_delta",
    ] {
        let error = sqlx::query(sql).execute(&fixture.pool).await.unwrap_err();
        assert_eq!(
            error.as_database_error().and_then(|e| e.code()).as_deref(),
            Some("42501")
        );
    }

    // Non-source metadata must not require either SQL capture or a new
    // index allocation. Live hydration still uses the updated title.
    sqlx::query("UPDATE books SET title='Compact live metadata' WHERE id=$1")
        .bind(book)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let metadata = replace(cache, &fixture, &first).await;
    assert_eq!(metadata.token.0, revision);
    assert_eq!(metadata.kind, Kind::Delta(0));
    assert!(Arc::ptr_eq(&metadata.index, &first.index));
    drop(first);
    neutral_parity(&fixture, &metadata, None).await;

    // Commit a real source change and verify the journal describes it.
    hold_book(&fixture.pool, book).await;
    let keys: Vec<i64> = sqlx::query_scalar(
        "SELECT book_id FROM public.home_rank_delta WHERE revision=$1 ORDER BY book_id",
    )
    .bind(revision + 1)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(keys, vec![book]);
    let mut tx = fixture.pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    assert!(
        read_generation(&mut tx, &metadata, None, &ReaderInterests::default(), &[])
            .await
            .unwrap()
            .is_none()
    );
    tx.commit().await.unwrap();
    let held = replace(cache, &fixture, &metadata).await;
    assert_eq!(held.token.0, revision + 1);
    assert_eq!(held.kind, Kind::Delta(1));
    assert!(!Arc::ptr_eq(&held.index, &metadata.index));
    assert!(metadata.index.book(book as u64).unwrap().public);
    assert!(!held.index.book(book as u64).unwrap().public);
    drop(metadata);
    assert!(neutral_parity(&fixture, &held, None)
        .await
        .iter()
        .all(|row| row.0 != book));

    // More revisions than the protected window: force real eviction.
    let mut writer = fixture.pool.begin().await.unwrap();
    for _ in 0..65 {
        sqlx::query("UPDATE books SET created_at=created_at+interval '1 second' WHERE id=$1")
            .bind(fixture.ids[1])
            .execute(&mut *writer)
            .await
            .unwrap();
    }
    writer.commit().await.unwrap();
    let floor: i64 =
        sqlx::query_scalar("SELECT floor_revision FROM public.home_rank_retention WHERE singleton")
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert!(floor > held.token.0);
    let recovered = replace(cache, &fixture, &held).await;
    assert_eq!(recovered.kind, Kind::Full);
    assert_eq!(recovered.token.0, held.token.0 + 65);
    drop(held);
    neutral_parity(&fixture, &recovered, Some(&fixture.reader)).await;

    // One statement larger than the per-revision cap records one barrier,
    // and the actual refresh must capture a complete new generation.
    sqlx::query(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
         SELECT $1||g::text,'ru','Compact bulk fixture','public','basic'
         FROM generate_series(1,1025) g",
    )
    .bind(format!("{}bulk:", fixture.prefix))
    .execute(&fixture.pool)
    .await
    .unwrap();
    let marker: Vec<i64> =
        sqlx::query_scalar("SELECT book_id FROM public.home_rank_delta WHERE revision=$1")
            .bind(recovered.token.0 + 1)
            .fetch_all(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(marker, vec![0]);
    let after_bulk = replace(cache, &fixture, &recovered).await;
    assert_eq!(after_bulk.kind, Kind::Full);
    assert_eq!(after_bulk.index.len(), recovered.index.len() + 1025);
    drop(recovered);
    neutral_parity(&fixture, &after_bulk, None).await;

    // After the full capture, incremental processing resumes normally.
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(book)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let last = replace(cache, &fixture, &after_bulk).await;
    assert_eq!(last.kind, Kind::Delta(1));
    assert!(last.index.book(book as u64).unwrap().public);
    drop(after_bulk);
    neutral_parity(&fixture, &last, None).await;
    fixture.clean().await;
    println!("HOME_RANK_COMPACT_RUNTIME_DELTA_FULL_RECOVERY_PASS");
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_topic_preimage_rollback_and_repeated_changes() {
    let fixture = Fixture::new().await;
    let cache = Cache::default();
    let term = format!("{}genre", fixture.prefix);
    let tagged: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,genres)
         VALUES($1,'ru','Label fixture','public','basic',ARRAY[$2::text]) RETURNING id",
    )
    .bind(format!("{}labels", fixture.prefix))
    .bind(&term)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    let interests = ReaderInterests::with_weighted_topics(vec![(term.clone(), 8)], vec![], vec![]);
    cache.refresh(&fixture.pool, None);
    let full = away_from_edge(&cache, &fixture).await;
    let matching = |g: &Generation| g.topics.matches(&g.index, 0, 0, &[], &interests);
    assert_eq!(matching(&full), vec![(tagged as u64, true)]);
    let mut tx = fixture.pool.begin().await.unwrap();
    sqlx::query("UPDATE books SET genres='{}' WHERE id=$1")
        .bind(tagged)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(fixture.revision().await, full.token.0);

    // Repeated writes to the same ID must use the first old labels, then
    // install only the final labels, in the correct namespace.
    let mut tx = fixture.pool.begin().await.unwrap();
    sqlx::query("UPDATE books SET tags=genres,genres='{}' WHERE id=$1")
        .bind(tagged)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE books SET fandoms=tags,tags='{}' WHERE id=$1")
        .bind(tagged)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let current = replace(&cache, &fixture, &full).await;
    assert_eq!(current.kind, Kind::Delta(1));
    assert_eq!(current.token.0, full.token.0 + 2);
    assert!(matching(&current).is_empty());
    assert_eq!(matching(&full), vec![(tagged as u64, true)]);
    drop(full);
    let fandom = ReaderInterests::with_fandoms(vec![], vec![], vec![term]);
    assert_eq!(
        current.topics.matches(&current.index, 0, 0, &[], &fandom),
        vec![(tagged as u64, false)]
    );
    parity(&fixture, &current, Some(&fixture.reader), &fandom, &[]).await;
    sqlx::query("DELETE FROM books WHERE id=$1")
        .bind(tagged)
        .execute(&fixture.pool)
        .await
        .unwrap();
    let deleted = replace(&cache, &fixture, &current).await;
    assert_eq!(deleted.kind, Kind::Delta(1));
    assert!(deleted
        .topics
        .matches(&deleted.index, 0, 0, &[], &fandom)
        .is_empty());
    assert!(deleted.index.book(tagged as u64).is_none());
    fixture.clean().await;
    println!("HOME_UNIFIED_PG_TOPIC_TRANSACTION_PASS");
}
