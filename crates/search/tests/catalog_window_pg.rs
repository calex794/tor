//! B-18: forward and reverse keysets match PostgreSQL for all four sort modes.
// SQLx 0.9 test SQL audit: ORDER BY comes only from the fixed test-case list; source is bound.
//! Only a disposable tor_ci database; never a user or production database.
use sqlx::PgPool;
use tor_search::{
    domain::catalog_extra::{CatalogExtra, CatalogExtraInput},
    repositories::{CatalogFacets, PgSearch},
    SearchError,
};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn b_18_47_public_books_forward_backward_no_skip_or_duplicate() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PG");
    assert!(url.ends_with("/tor_ci"), "never access a retained database");
    let pool = PgPool::connect(&url).await.expect("connect");
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(database, "tor_ci");
    let nonce: i64 =
        sqlx::query_scalar("SELECT (EXTRACT(EPOCH FROM clock_timestamp()) * 1000000)::bigint")
            .fetch_one(&pool)
            .await
            .unwrap();
    let term = format!("PagerBook{nonce}");
    let source = format!("ci:b18:{nonce}");
    sqlx::query(
        "INSERT INTO books(source_identity,target_language,title,author_name,
                genres,tags,fandoms,visibility,admin_hold,is_deleted,access_level)
         SELECT $1 || ':' || n::text,'ru',$2 || ' ' || lpad(n::text,3,'0'),
                $3 || (n%3)::text,
                ARRAY['pager-genre'],ARRAY['pager-tag'],ARRAY['pager-fandom'],
                CASE WHEN n<=47 THEN 'public' ELSE 'draft' END,n=49,n=50,'basic'
         FROM generate_series(1,50) AS n",
    )
    .bind(&source)
    .bind(&term)
    .bind(format!("Author{nonce}"))
    .execute(&pool)
    .await
    .expect("seed 47 visible and 3 hidden");

    let search = PgSearch::new(pool.clone());
    for (sort, order_by) in [
        ("oldest", "id ASC"),
        ("newest", "id DESC"),
        ("title", "lower(title) ASC,id ASC"),
        ("author", "lower(author_name) ASC,id ASC"),
    ] {
        let oracle_sql = format!(
            "SELECT id FROM books WHERE source_identity LIKE $1
             AND visibility='public' AND visibility_status='active' AND access_level='basic' AND NOT admin_hold AND NOT is_deleted
             ORDER BY {order_by}"
        );
        let expected: Vec<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(oracle_sql))
            .bind(format!("{source}:%"))
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(expected.len(), 47, "{sort}");

        let facets = CatalogFacets {
            term: &term,
            language: Some("ru"),
            genre: Some("pager-genre"),
            tag: Some("pager-tag"),
            fandom: Some("pager-fandom"),
        };
        let first = search
            .browse_catalog_page(facets, None, None, 20, Some(sort))
            .await
            .unwrap();
        assert_eq!(first.items.len(), 20, "{sort} first");
        assert!(first.previous_cursor.is_none());
        assert!(first.next_cursor.is_some());
        let second = search
            .browse_catalog_page(facets, first.next_cursor.as_deref(), None, 20, Some(sort))
            .await
            .unwrap();
        assert_eq!(second.items.len(), 20, "{sort} second");
        assert!(second.previous_cursor.is_some());
        assert!(second.next_cursor.is_some());
        let third = search
            .browse_catalog_page(facets, second.next_cursor.as_deref(), None, 20, Some(sort))
            .await
            .unwrap();
        assert_eq!(third.items.len(), 7, "{sort} third");
        assert!(third.previous_cursor.is_some());
        assert!(third.next_cursor.is_none());
        let combined = [&first.items[..], &second.items[..], &third.items[..]]
            .concat()
            .into_iter()
            .map(|book| i64::try_from(book.id).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(combined, expected, "{sort}: exactly 47 without gaps");

        let back2 = search
            .browse_catalog_page(
                facets,
                None,
                third.previous_cursor.as_deref(),
                20,
                Some(sort),
            )
            .await
            .unwrap();
        assert_eq!(back2.items, second.items, "{sort}: page 3 -> 2");
        assert!(back2.next_cursor.is_some());
        assert!(back2.previous_cursor.is_some());
        let forward3 = search
            .browse_catalog_page(facets, back2.next_cursor.as_deref(), None, 20, Some(sort))
            .await
            .unwrap();
        assert_eq!(forward3.items, third.items, "{sort}: page 2 -> 3");
        let back1 = search
            .browse_catalog_page(
                facets,
                None,
                back2.previous_cursor.as_deref(),
                20,
                Some(sort),
            )
            .await
            .unwrap();
        assert_eq!(back1.items, first.items, "{sort}: page 2 -> 1");
        assert!(back1.previous_cursor.is_none());
        assert!(back1.next_cursor.is_some());

        assert!(matches!(
            search
                .browse_catalog_page(facets, Some("1"), Some("2"), 20, Some(sort))
                .await,
            Err(SearchError::Invalid)
        ));
        assert!(matches!(
            search
                .browse_catalog_page(facets, None, Some("bad-cursor"), 20, Some(sort))
                .await,
            Err(SearchError::Invalid)
        ));
    }
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn catalog_v5_real_chapter_price_and_range_match_before_pagination() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PG");
    assert!(url.ends_with("/tor_ci"), "never access a retained database");
    let pool = PgPool::connect(&url).await.unwrap();
    let nonce: i64 =
        sqlx::query_scalar("SELECT (EXTRACT(EPOCH FROM clock_timestamp()) * 1000000)::bigint")
            .fetch_one(&pool)
            .await
            .unwrap();
    let term = format!("CatalogFacet{nonce}");
    let mut ids = Vec::new();
    for (index, kinds) in [
        (1, vec!["free"]),
        (2, vec!["free", "paid"]),
        (3, vec!["paid"]),
        (4, vec![]),
        (5, vec!["free", "paid"]),
    ] {
        let book: i64 = sqlx::query_scalar(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level,original_language,project_status)
             VALUES($1,'ru',$2,'public',$3,'zh','completed') RETURNING id",
        )
        .bind(format!("ci:catalog-facet:{nonce}:{index}"))
        .bind(format!("{term} {index}"))
        .bind(if index == 5 { "adult" } else { "basic" })
        .fetch_one(&pool)
        .await
        .unwrap();
        ids.push(u64::try_from(book).unwrap());
        for (number, kind) in kinds
            .into_iter()
            .chain(["draft", "unpublished"])
            .enumerate()
        {
            let paid = kind == "paid";
            let chapter: i64 = sqlx::query_scalar(
                "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
                 VALUES($1,$2,'Fixture',$3,$4,$5) RETURNING id",
            )
            .bind(book)
            .bind(i32::try_from(number + 1).unwrap())
            .bind(if kind == "draft" { "draft" } else { "public" })
            .bind(if paid { "paid" } else { "free" })
            .bind(if paid { 100_i64 } else { 0 })
            .fetch_one(&pool)
            .await
            .unwrap();
            let version: i64 = sqlx::query_scalar(
                "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
                 VALUES($1,1,'fixture') RETURNING id",
            )
            .bind(chapter)
            .fetch_one(&pool)
            .await
            .unwrap();
            if kind != "unpublished" {
                sqlx::query(
                    "INSERT INTO chapter_publications(chapter_id,version_id) VALUES($1,$2)",
                )
                .bind(chapter)
                .bind(version)
                .execute(&pool)
                .await
                .unwrap();
            }
        }
    }
    let facets = CatalogFacets {
        term: &term,
        language: None,
        genre: None,
        tag: None,
        fandom: None,
    };
    // A free chapter and a paid chapter on the same book cannot
    // independently satisfy an incompatible price range.
    for (price, low, high, expected) in [
        ("", 100, 100, 2),
        ("", 0, 0, 2),
        ("", 0, 100, 3),
        ("paid", 100, 100, 2),
        ("paid", 0, 99, 0),
        ("free", 0, 0, 2),
        ("free_only", 0, 0, 1),
        ("free", 100, 100, 0),
    ] {
        let extra = CatalogExtra::parse(CatalogExtraInput {
            price: Some(price),
            price_min: Some(low),
            price_max: Some(high),
            ..CatalogExtraInput::default()
        })
        .unwrap();
        let scoped = PgSearch::new(pool.clone())
            .with_catalog_extra(&extra)
            .unwrap();
        assert_eq!(scoped.count_catalog(facets).await.unwrap(), expected);
    }
    for (price, min, max, expected) in [
        (Some("free"), Some("1"), None, vec![ids[0], ids[1]]),
        (Some("paid"), None, None, vec![ids[1], ids[2]]),
        (Some("free_only"), None, None, vec![ids[0]]),
        (None, Some("2"), Some("2"), vec![ids[1]]),
        (None, None, Some("0"), vec![ids[3]]),
    ] {
        let extra = CatalogExtra::parse(CatalogExtraInput {
            original_language: Some("zh"),
            project_status: Some("completed"),
            price,
            min_chapters: min,
            max_chapters: max,
            ..CatalogExtraInput::default()
        })
        .unwrap();
        let search = PgSearch::new(pool.clone())
            .with_catalog_extra(&extra)
            .unwrap();
        assert_eq!(
            search.count_catalog(facets).await.unwrap(),
            expected.len() as u64
        );
        for sort in ["oldest", "newest", "title", "author", "relevance"] {
            let mut ordered = expected.clone();
            if sort == "newest" {
                ordered.reverse();
            }
            let first = search
                .browse_catalog_page(facets, None, None, 1, Some(sort))
                .await
                .unwrap();
            assert_eq!(first.items[0].id, ordered[0]);
            if ordered.len() > 1 {
                let next = search
                    .browse_catalog_page(facets, first.next_cursor.as_deref(), None, 1, Some(sort))
                    .await
                    .unwrap();
                assert_eq!(next.items[0].id, ordered[1]);
                let previous = search
                    .browse_catalog_page(
                        facets,
                        None,
                        next.previous_cursor.as_deref(),
                        1,
                        Some(sort),
                    )
                    .await
                    .unwrap();
                assert_eq!(previous.items[0].id, ordered[0]);
            } else {
                assert!(first.next_cursor.is_none());
            }
            let metadata = search.catalog_card_metadata(&expected).await.unwrap();
            assert_eq!(metadata.len(), expected.len());
            assert!(!metadata.contains_key(&ids[4]));
        }
    }
    pool.close().await;
}
