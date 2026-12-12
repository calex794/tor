//! Exact parity of the two live homepage shelves, not a stale public cache.
use std::process::Command;
use tor_accounts::services::security::generate_session_token;
use tor_books::{
    repositories::{postgres::PgAuthoring, PgCatalog},
    services::authoring::{save_chapter, SaveChapterRequest},
};
use tor_search::{
    repositories::showcases::PgShowcases,
    services::showcases::{HomePublicShelves, HomeShowcases, RecentShowcases, ReleaseShowcases},
    SearchError,
};

// Match the existing tor-web isolated fixture helpers; no direct SQLx
// dependency is introduced into the HTTP adapter crate.
fn pg_sql(url: &str, query: &str) -> String {
    assert!(url.ends_with("/tor_ci"), "never use a live database");
    let result = Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            url,
            "--command",
            query,
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

async fn check(pg: &PgShowcases, limit: usize) -> HomePublicShelves {
    let batch = HomeShowcases::new(pg).public_shelves(limit).await.unwrap();
    let latest = RecentShowcases::new(pg)
        .latest_added(None, limit)
        .await
        .unwrap();
    let releases = ReleaseShowcases::new(pg)
        .recent_free_releases(limit)
        .await
        .unwrap();
    assert_eq!(batch.latest, latest);
    assert_eq!(batch.releases, releases);
    batch
}

#[tokio::test]
#[ignore = "requires isolated tor_ci PostgreSQL fixtures; run serially"]
async fn home_batch_preserves_order_caps_and_live_authority() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL");
    assert!(url.ends_with("/tor_ci"), "never use a live database");
    let pool = PgCatalog::connect(&url).await.unwrap().into_pool();
    assert_eq!(pg_sql(&url, "SELECT current_database()"), "tor_ci");

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = pg_sql(
        &url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES('home-batch-{stamp}@example.invalid','Home batch owner','$argon2id$fixture')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let mut books = Vec::new();
    for suffix in ["older", "newer"] {
        let id: i64 = pg_sql(
            &url,
            &format!(
                "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
                 VALUES('ci:home-batch:{stamp}:{suffix}','ru','Home batch {suffix}','public','basic',{owner})
                 RETURNING id"
            ),
        )
        .parse()
        .unwrap();
        books.push(id);
        // Direct chapter_publications INSERT is not a first release. Use
        // the actual owner Save path that commits the immutable release fact.
        for no in 1..=2 {
            let key = generate_session_token();
            let request = save_chapter(SaveChapterRequest {
                book_id: u64::try_from(id).unwrap(),
                chapter_id: None,
                number: no,
                expected_revision: 0,
                title: "Home batch chapter",
                body: "Isolated publication",
                access: "free",
                price_amount: 0,
                command_key: &key,
            })
            .unwrap();
            let saved = author
                .create_published_free_chapter(owner, &request)
                .await
                .unwrap();
            assert_eq!(
                pg_sql(
                    &url,
                    &format!(
                        "SELECT count(*) FROM chapter_first_release_events
                         WHERE chapter_id={} AND version_id={}",
                        saved.chapter_id, saved.version_id
                    )
                ),
                "1"
            );
        }
    }

    let pg = PgShowcases::new(pool.clone());
    let latest_id = u64::try_from(books[1]).unwrap();
    let first = check(&pg, 1).await;
    assert_eq!(first.latest[0].id, latest_id);
    let all = check(&pg, 24).await;
    for id in &books {
        let id = u64::try_from(*id).unwrap();
        assert!(all.latest.iter().any(|b| b.id == id));
        assert_eq!(all.releases.iter().filter(|b| b.id == id).count(), 1);
    }
    assert_eq!(
        HomeShowcases::new(&pg).public_shelves(0).await,
        Err(SearchError::Invalid)
    );
    assert_eq!(
        HomeShowcases::new(&pg).public_shelves(25).await,
        Err(SearchError::Invalid)
    );

    // The same two shelves must reflect a moderation hold immediately.
    pg_sql(
        &url,
        &format!("UPDATE books SET admin_hold=true WHERE id={}", books[1]),
    );
    let held = check(&pg, 24).await;
    assert!(!held
        .latest
        .iter()
        .chain(&held.releases)
        .any(|b| b.id == latest_id));
    pg_sql(
        &url,
        &format!("UPDATE books SET admin_hold=false WHERE id={}", books[1]),
    );
    let restored = check(&pg, 24).await;
    assert!(restored.latest.iter().any(|b| b.id == latest_id));
    assert!(restored.releases.iter().any(|b| b.id == latest_id));

    // Leave the test books out of later anonymous discovery assertions.
    for id in books {
        pg_sql(
            &url,
            &format!("UPDATE books SET admin_hold=true WHERE id={id}"),
        );
    }

    let unavailable = PgCatalog::connect(&url).await.unwrap().into_pool();
    unavailable.close().await;
    assert_eq!(
        HomeShowcases::new(&PgShowcases::new(unavailable))
            .public_shelves(12)
            .await,
        Err(SearchError::Unavailable)
    );
}
