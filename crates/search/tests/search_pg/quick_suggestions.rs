//! Real PostgreSQL prefix/alias discovery and immediate visibility revocation.
use super::*;
use tor_search::repositories::CatalogFacets;

#[tokio::test]
#[ignore = "requires isolated tor_ci PostgreSQL fixtures"]
async fn f_03_quick_suggestions_prefix_alias_and_visibility() {
    let url = std::env::var("TEST_DATABASE_URL").expect("test URL");
    assert!(url.ends_with("/tor_ci"), "never modify production");
    let pool = PgPool::connect(&url).await.unwrap();
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(database, "tor_ci");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let prefix = format!("quick{stamp}");
    let alias = format!("alias{stamp}");
    let mut ids = Vec::new();
    for (n, visibility, level, held) in [
        (0, "public", "basic", false),
        (1, "draft", "basic", false),
        (2, "public", "adult", false),
        (3, "public", "pro_adult", false),
        (4, "public", "basic", true),
    ] {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO books(source_identity,target_language,title,original_title,alt_titles,
                               visibility,access_level,admin_hold)
             VALUES($1,'ru',$2,$3,ARRAY[$4]::text[],$5,$6,$7) RETURNING id",
        )
        .bind(format!("ci:quick:{stamp}:{n}"))
        .bind(format!("{prefix}book{n}"))
        .bind(format!("Original {prefix} {n}"))
        .bind(format!("{alias}edition{n}"))
        .bind(visibility)
        .bind(level)
        .bind(held)
        .fetch_one(&pool)
        .await
        .unwrap();
        ids.push(u64::try_from(id).unwrap());
    }
    let search = PgSearch::new(pool.clone());
    let original = format!("Original {prefix}");
    for term in [&prefix, &alias, &original] {
        let hits = search.quick_suggestions(term).await.unwrap();
        assert_eq!(hits.iter().map(|b| b.id).collect::<Vec<_>>(), vec![ids[0]]);
        assert_eq!(hits[0].work_rating, None);
        assert_eq!(hits[0].chapter_count, 0);
        assert_eq!(
            hits[0].original_title.as_deref(),
            Some(format!("Original {prefix} 0").as_str())
        );
        let facets = CatalogFacets {
            term,
            language: None,
            genre: None,
            tag: None,
            fandom: None,
        };
        assert_eq!(search.count_catalog(facets).await.unwrap(), 1);
        for sort in ["oldest", "newest", "title", "author", "relevance"] {
            let page = search
                .browse_catalog_page(facets, None, None, 2, Some(sort))
                .await
                .unwrap();
            assert_eq!(
                page.items.iter().map(|b| b.id).collect::<Vec<_>>(),
                vec![ids[0]]
            );
        }
        if term == &alias {
            assert_eq!(
                hits[0].matched_alias.as_deref(),
                Some(format!("{alias}edition0").as_str())
            );
        }
    }
    assert!(search.quick_suggestions("я").await.unwrap().is_empty());
    assert!(search
        .quick_suggestions(&format!("{alias}%absent"))
        .await
        .unwrap()
        .is_empty());
    for n in 5..=15 {
        sqlx::query(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
             VALUES($1,'ru',$2,'public','basic')",
        )
        .bind(format!("ci:quick:{stamp}:{n}"))
        .bind(format!("{prefix}book{n}"))
        .execute(&pool)
        .await
        .unwrap();
    }
    assert_eq!(search.quick_suggestions(&prefix).await.unwrap().len(), 8);
    let facets = CatalogFacets {
        term: &prefix,
        language: None,
        genre: None,
        tag: None,
        fandom: None,
    };
    assert_eq!(search.count_catalog(facets).await.unwrap(), 12);
    let quick = search.quick_suggestions(&prefix).await.unwrap();
    let ranked = search
        .browse_catalog_page(facets, None, None, 8, Some("relevance"))
        .await
        .unwrap();
    assert_eq!(
        quick.iter().map(|b| b.id).collect::<Vec<_>>(),
        ranked.items.iter().map(|b| b.id).collect::<Vec<_>>()
    );
    for sort in ["oldest", "newest", "title", "author", "relevance"] {
        let first = search
            .browse_catalog_page(facets, None, None, 2, Some(sort))
            .await
            .unwrap();
        let second = search
            .browse_catalog_page(facets, first.next_cursor.as_deref(), None, 2, Some(sort))
            .await
            .unwrap();
        let back = search
            .browse_catalog_page(
                facets,
                None,
                second.previous_cursor.as_deref(),
                2,
                Some(sort),
            )
            .await
            .unwrap();
        assert_eq!(first.items, back.items, "{sort}: reverse cursor mismatch");
    }
    // All extended predicates run before keyset pagination and exact count.
    let first_id = i64::try_from(ids[0]).unwrap();
    sqlx::query("UPDATE books SET genres=ARRAY['fantasy','adventure'],tags=ARRAY['safe'],original_language='zh' WHERE id=$1")
        .bind(first_id).execute(&pool).await.unwrap();
    let extras = tor_search::domain::catalog_filters::CatalogExtras {
        genres_all: vec!["fantasy".into(), "adventure".into()],
        tags_exclude: vec!["blocked".into()],
        original_language: Some("zh".into()),
        chapters_max: Some(0),
        ..Default::default()
    };
    let advanced = search.clone().with_catalog_extras(extras);
    assert_eq!(advanced.count_catalog(facets).await.unwrap(), 1);
    for sort in ["oldest", "newest", "title", "author", "relevance"] {
        let page = advanced.browse_catalog_page(facets, None, None, 2, Some(sort)).await.unwrap();
        assert_eq!(page.items.iter().map(|book| book.id).collect::<Vec<_>>(), vec![ids[0]]);
    }
    let counts = advanced.catalog_facet_counts(facets).await.unwrap();
    assert_eq!(counts.get("genre:fantasy"), Some(&1));
    let details = search.catalog_card_details(&ids).await.unwrap();
    assert_eq!(details.len(), 1);
    assert_eq!(details[&ids[0]].chapter_count, 0);
    assert_eq!(details[&ids[0]].original_language.as_deref(), Some("zh"));
    assert!(!details[&ids[0]].saved);
    assert!(!search.catalog_viewer().await.unwrap().authenticated);
    sqlx::query("UPDATE books SET admin_hold=TRUE WHERE id=$1")
        .bind(i64::try_from(ids[0]).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(search.quick_suggestions(&alias).await.unwrap().is_empty());
    assert_eq!(search.count_faceted(&alias, None, None).await.unwrap(), 0);
    pool.close().await;
}
