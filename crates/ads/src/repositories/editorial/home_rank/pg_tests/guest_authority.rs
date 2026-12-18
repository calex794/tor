//! Real PostgreSQL: compare all bounded candidates and final cards, not
//! simply the number of books. Keep the unbounded reference independent.
use super::*;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn guest_home_indexed_candidates_keep_exact_live_authority() {
    let f = Fixture::new().await;
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(f.ids[5])
        .execute(&f.pool)
        .await
        .unwrap();
    let mut tx = begin_read(&f.pool).await.unwrap();
    let interests = ReaderInterests::default();
    let excluded = [f.ids[3], f.ids[360], f.ids[541]];
    let expected = PgEditorial::sql_home_rows_in(&mut tx, None, &interests, &excluded)
        .await
        .unwrap();
    let actual = PgEditorial::guest_home_rows_in(&mut tx, &excluded)
        .await
        .unwrap()
        .expect("bounded neutral acquisition must succeed on the fixture");
    assert!(!actual.is_empty());
    assert_eq!(candidates(&actual), candidates(&expected));
    let policy = HomePolicy::default();
    let actual = cards_from_rows(actual, None, &interests, policy).unwrap();
    let expected = cards_from_rows(expected, None, &interests, policy).unwrap();
    assert_eq!(actual, expected);
    for card in &actual {
        assert_ne!(card.book_id(), f.ids[5]);
        assert!(!excluded.contains(&card.book_id()));
    }
    tx.commit().await.unwrap();

    let blocked: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
         SELECT $1||'blocked:'||g::text,'ru','Unreviewed fixture','public','basic'
         FROM generate_series(1,1025) g RETURNING id",
    )
    .bind(&f.prefix)
    .fetch_all(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO book_recommendation_audiences(book_id,audience)
         SELECT id,'unreviewed' FROM unnest($1::bigint[]) AS ids(id)",
    )
    .bind(&blocked)
    .execute(&f.pool)
    .await
    .unwrap();
    let mut tx = begin_read(&f.pool).await.unwrap();
    assert!(
        PgEditorial::guest_home_rows_in(&mut tx, &excluded)
            .await
            .unwrap()
            .is_none(),
        "a full but insufficient prefix cannot authorize a shortened shelf"
    );
    let fallback = PgEditorial::sql_home_rows_in(&mut tx, None, &interests, &excluded)
        .await
        .unwrap();
    assert!(!fallback.is_empty());
    assert!(fallback.iter().all(|row| {
        let id: i64 = row.get("book_id");
        !blocked.contains(&id)
    }));
    tx.commit().await.unwrap();
    f.clean().await;
}
