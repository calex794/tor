//! Closed real-schema sessions. Fixtures own grants, the app only projects.
use super::*;
use sqlx::Connection;
use tor_recommendations::domain::flow_engine::reading_session::ReadingFrame;
use tor_recommendations::repositories::exposure::{
    DurationFilter, DurationView, PgFlowEngine, ReadingPresence,
};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn duration_is_atomic_replay_safe_and_hidden_books_never_reappear() {
    let f = Fixture::new(2).await;
    let mut owner = f.flow_next_owner().await;
    let store = PgFlowEngine::new(f.pool.clone());
    let sid = f.actor;
    let yesterday: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM now())/86400)::bigint*86400-86400")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    let window = yesterday / 30;
    sqlx::query(
        "INSERT INTO flow_reading_sessions(sid,epoch,started_at,last_seen,guest)
         VALUES($1,1,$2,$2+150,true)",
    )
    .bind(sid)
    .bind(yesterday)
    .execute(&mut owner)
    .await
    .unwrap();
    for (n, book, chapter, visible, active) in [
        (1_i16, f.books[0], 1, 7, 1),
        (2, f.books[0], 2, 2, 2),
        (3, f.books[1], 1, 12, 4),
    ] {
        let chapter_id: i64 = sqlx::query_scalar(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES($1,$2,'test chapter','public','free',0) RETURNING id",
        )
        .bind(book)
        .bind(chapter)
        .fetch_one(&mut owner)
        .await
        .unwrap();
        let edition: i64 = sqlx::query_scalar(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES($1,1,'test text') RETURNING id",
        )
        .bind(chapter_id)
        .fetch_one(&mut owner)
        .await
        .unwrap();
        sqlx::query("INSERT INTO chapter_publications(chapter_id,version_id) VALUES($1,$2)")
            .bind(chapter_id)
            .bind(edition)
            .execute(&mut owner)
            .await
            .unwrap();
        let frame = ReadingFrame::new(window as u64, visible, active, 0).unwrap();
        let bytes = frame.encode();
        sqlx::query(
            "WITH g AS (
                INSERT INTO flow_reading_grants(digest,sid,ordinal,edition,key_id,issued_at,expires_at,source)
                VALUES(sha256(convert_to($1,'UTF8')),$2,$3,$4,1,$5::bigint,$5::bigint+900,5) RETURNING digest
             ) INSERT INTO flow_reading_receipts(digest,frames) SELECT digest,$6 FROM g",
        )
        .bind(format!("quality-{}-{n}", f.label))
        .bind(sid)
        .bind(n)
        .bind(edition)
        .bind(yesterday)
        .bind([bytes, bytes].concat())
        .execute(&mut owner)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO flow_reading_time VALUES($1,$2,15,7)")
        .bind(sid)
        .bind(window)
        .execute(&mut owner)
        .await
        .unwrap();
    store.maintain_reading_sessions().await.unwrap();
    let mut lock = owner.begin().await.unwrap();
    sqlx::query("SELECT sid FROM flow_reading_sessions WHERE sid=$1 FOR UPDATE")
        .bind(sid)
        .fetch_one(&mut *lock)
        .await
        .unwrap();
    let mut after = (0, 0);
    store.project_reading_duration(&mut after).await.unwrap();
    let missing: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM flow_reading_duration WHERE book_id=$1)",
    )
    .bind(f.books[0])
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert!(missing);
    lock.rollback().await.unwrap();
    after = (0, 0);
    for _ in 0..8 {
        if !store.project_reading_duration(&mut after).await.unwrap() {
            break;
        }
    }
    let fresh = PgFlowEngine::new(f.pool.clone());
    assert!(!fresh.project_reading_duration(&mut (0, 0)).await.unwrap());
    fresh.refresh_reading_periods().await.unwrap();
    assert_eq!(fresh.refresh_reading_periods().await.unwrap(), 0);
    let list = DurationView::Ranked { before: None };
    let report = fresh.duration_report(7, list).await.unwrap();
    let book = report.items.iter().find(|r| r.id == f.books[0]).unwrap();
    let c = book.counts.unwrap();
    assert_eq!(
        (c.visible, c.active, c.ambiguous, c.guest_visible),
        (2, 2, 1, 2)
    );
    assert!(book.previous_visible.is_none());
    let second = report.items.iter().find(|r| r.id == f.books[1]).unwrap();
    assert_eq!(second.counts.unwrap().visible, 1);
    let view = DurationView::Chapters {
        book: f.books[0],
        after: 0,
    };
    let chapters = fresh.duration_report(7, view).await.unwrap();
    assert_eq!(chapters.items.len(), 2);
    assert_eq!(chapters.items[0].counts.unwrap().visible, 1);
    assert!(chapters.items[1].counts.is_none());
    let catalog = DurationView::Catalog {
        after: f.books[0] - 1,
    };
    let today = fresh.duration_report(1, catalog).await.unwrap();
    assert!(today.items[0].counts.is_none());
    // The previous day has two attributable slots. Do not lose that
    // evidence just because the current day has no observations.
    assert_eq!(today.items[0].id, f.books[0]);
    assert_eq!(today.items[0].previous_visible, Some(2));
    let today_rank = fresh.duration_report(1, list).await.unwrap();
    assert!(today_rank.items.iter().all(|r| r.id != f.books[0]));
    let previous_only: bool = sqlx::query_scalar(
        "SELECT visible IS NULL AND active IS NULL AND guest_visible IS NULL
             AND ambiguous IS NULL AND previous_visible=2
         FROM flow_reading_period WHERE days=1 AND book_id=$1",
    )
    .bind(f.books[0])
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert!(previous_only);
    fresh.refresh_reading_catalog(1).await.unwrap();
    let snapshot = fresh.reading_catalog_snapshot(1).await.unwrap().unwrap();
    // Independent full-catalogue oracle is only used on the disposable
    // fixture. The production request reads one fixed row.
    let expected: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),count(p.visible),
                count(*) FILTER (WHERE p.visible IS NULL AND p.previous_visible IS NOT NULL)
         FROM rec_public_books b LEFT JOIN flow_reading_period p
           ON p.book_id=b.id AND p.days=1
           AND p.until_day=floor(extract(epoch FROM now())/86400)::bigint+1",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(snapshot.eligible_books, Some(expected.0));
    assert_eq!(snapshot.current_books, Some(expected.1));
    assert_eq!(snapshot.previous_only_books, Some(expected.2));
    assert_eq!(
        snapshot.unknown_books,
        Some(expected.0 - expected.1 - expected.2)
    );
    assert!(expected.2 >= 2);
    let mut filter = DurationFilter {
        book_id: Some(f.books[0]),
        presence: ReadingPresence::PreviousOnly,
        ..DurationFilter::default()
    };
    let previous = fresh
        .filtered_duration_report(1, DurationView::Catalog { after: 0 }, &filter)
        .await
        .unwrap();
    assert_eq!(previous.items.len(), 1);
    assert_eq!(previous.items[0].id, f.books[0]);
    assert!(previous.items[0].counts.is_none());
    assert_eq!(previous.items[0].previous_visible, Some(2));
    filter.presence = ReadingPresence::Unknown;
    assert!(fresh
        .filtered_duration_report(1, DurationView::Catalog { after: 0 }, &filter)
        .await
        .unwrap()
        .items
        .is_empty());
    filter.presence = ReadingPresence::Current;
    filter.ascending = true;
    let asc = fresh
        .filtered_duration_report(7, list, &filter)
        .await
        .unwrap();
    assert_eq!(asc.items.len(), 1);
    assert_eq!(asc.items[0].id, f.books[0]);
    filter.book_id = None;
    let asc = fresh
        .filtered_duration_report(7, list, &filter)
        .await
        .unwrap();
    let a = asc.items.iter().position(|r| r.id == f.books[0]).unwrap();
    let b = asc.items.iter().position(|r| r.id == f.books[1]).unwrap();
    assert!(b < a);
    let after = DurationView::Ranked {
        before: Some((1, f.books[1])),
    };
    assert!(fresh
        .filtered_duration_report(7, after, &filter)
        .await
        .unwrap()
        .items
        .iter()
        .all(|r| r.id != f.books[1]));
    filter.search = Some("zzzz-nonexistent-translation-9f2".into());
    assert!(fresh
        .filtered_duration_report(7, list, &filter)
        .await
        .unwrap()
        .items
        .is_empty());
    f.book_change("admin_hold=true").await;
    fresh.refresh_reading_catalog(1).await.unwrap();
    let moderated = fresh.reading_catalog_snapshot(1).await.unwrap().unwrap();
    assert_eq!(moderated.eligible_books, Some(expected.0 - 1));
    assert_eq!(moderated.previous_only_books, Some(expected.2 - 1));
    assert!(fresh
        .duration_report(7, view)
        .await
        .unwrap()
        .items
        .is_empty());
    let hidden = fresh.duration_report(7, list).await.unwrap();
    assert!(hidden.items.iter().all(|r| r.id != f.books[0]));
    // The rank feed is a keyed, bounded sample of materialized periods.
    // Even strong counts cannot re-admit a held title or a dirty key.
    sqlx::query(
        "UPDATE flow_reading_period SET visible=240000000,active=120,guest_visible=30,ambiguous=0
         WHERE days=7 AND book_id=ANY($1)",
    )
    .bind(&f.books)
    .execute(&mut owner)
    .await
    .unwrap();
    let ranked = fresh.reading_rank_candidates().await.unwrap();
    assert!(ranked.len() <= 20);
    assert!(!ranked.contains(&f.books[0]));
    assert!(ranked.contains(&f.books[1]));
    sqlx::query("UPDATE flow_reading_period SET guest_visible=61 WHERE days=7 AND book_id=$1")
        .bind(f.books[1])
        .execute(&mut owner)
        .await
        .unwrap();
    assert!(!fresh
        .reading_rank_candidates()
        .await
        .unwrap()
        .contains(&f.books[1]));
    sqlx::query("UPDATE flow_reading_period SET guest_visible=30 WHERE days=7 AND book_id=$1")
        .bind(f.books[1])
        .execute(&mut owner)
        .await
        .unwrap();
    sqlx::query("UPDATE flow_reading_refresh SET due_day=0 WHERE book_id=$1")
        .bind(f.books[1])
        .execute(&mut owner)
        .await
        .unwrap();
    assert!(!fresh
        .reading_rank_candidates()
        .await
        .unwrap()
        .contains(&f.books[1]));
    fresh.prune_reading_duration().await.unwrap();
    sqlx::query("DELETE FROM flow_reading_sessions WHERE sid=$1")
        .bind(sid)
        .execute(&mut owner)
        .await
        .unwrap();
    sqlx::query("DELETE FROM flow_reading_duration WHERE book_id=ANY($1)")
        .bind(&f.books)
        .execute(&mut owner)
        .await
        .unwrap();
    sqlx::query("DELETE FROM flow_reading_period WHERE book_id=ANY($1)")
        .bind(&f.books)
        .execute(&mut owner)
        .await
        .unwrap();
    sqlx::query("DELETE FROM flow_reading_refresh WHERE book_id=ANY($1)")
        .bind(&f.books)
        .execute(&mut owner)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM chapter_publications WHERE chapter_id IN
         (SELECT id FROM chapters WHERE book_id=ANY($1))",
    )
    .bind(&f.books)
    .execute(&mut owner)
    .await
    .unwrap();
    sqlx::query("DELETE FROM flow_reading_catalog_snapshot WHERE days=1")
        .execute(&mut owner)
        .await
        .unwrap();
    owner.close().await.unwrap();
    f.cleanup().await;
}
