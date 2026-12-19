//! Real PostgreSQL prefix/alias discovery and immediate visibility revocation.
use super::*;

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
        .bind(format!("Original {n}"))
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
    for term in [&prefix, &alias] {
        let hits = search.quick_suggestions(term).await.unwrap();
        assert_eq!(hits.iter().map(|b| b.id).collect::<Vec<_>>(), vec![ids[0]]);
        assert_eq!(hits[0].original_title.as_deref(), Some("Original 0"));
        if term == &alias {
            assert_eq!(
                hits[0].matched_alias.as_deref(),
                Some(format!("{alias}edition0").as_str())
            );
        }
    }
    assert!(search.quick_suggestions("я").await.unwrap().is_empty());
    assert!(search.quick_suggestions(&format!("{alias}%absent")).await.unwrap().is_empty());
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
    sqlx::query("UPDATE books SET admin_hold=TRUE WHERE id=$1")
        .bind(i64::try_from(ids[0]).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(search.quick_suggestions(&alias).await.unwrap().is_empty());
    pool.close().await;
}
