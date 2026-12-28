//! Ordered release fact projection with R5 selection: real owner publications and R0 parity.
use std::process::Command;
use tor_accounts::services::security::generate_session_token;
use tor_books::{
    repositories::{postgres::PgAuthoring, PgCatalog},
    services::authoring::{save_chapter, SaveChapterRequest},
};
use tor_search::{
    repositories::showcases::PgShowcases, services::showcases::ReleaseShowcases, SearchError,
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

const REFERENCE_SQL: &str = r#"SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
             FROM books b
             JOIN chapters c ON c.book_id=b.id
             JOIN chapter_first_release_events e ON e.chapter_id=c.id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
             WHERE b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND c.visibility='public' AND c.access_level='free'
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             GROUP BY b.id
             ORDER BY MAX(e.created_at) DESC,b.id DESC
             LIMIT $1"#;

async fn check(pg: &PgShowcases, url: &str, limit: usize) -> Vec<u64> {
    let releases = ReleaseShowcases::new(pg)
        .recent_free_releases(limit)
        .await
        .unwrap();
    let expected = pg_sql(url, &REFERENCE_SQL.replace("$1", &limit.to_string()));
    let ids = expected
        .lines()
        .map(|row| row.split('|').next().unwrap().parse::<u64>().unwrap())
        .collect::<Vec<_>>();
    let actual = releases.iter().map(|book| book.id).collect::<Vec<_>>();
    assert_eq!(actual, ids, "R5 exact R0 ordered IDs");
    assert!(actual.len() <= limit);
    actual
}

#[tokio::test]
#[ignore = "requires isolated tor_ci PostgreSQL fixtures; run serially"]
async fn release_projection_preserves_order_caps_and_live_authority() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL");
    assert!(url.ends_with("/tor_ci"), "never use a live database");
    let pool = PgCatalog::connect(&url).await.unwrap().into_pool();
    assert_eq!(pg_sql(&url, "SELECT current_database()"), "tor_ci");
    assert_eq!(
        pg_sql(
            &url,
            "SELECT has_table_privilege(current_user,'public.home_release_facts','SELECT'),
                    has_table_privilege(current_user,'public.home_release_facts','INSERT'),
                    has_table_privilege(current_user,'public.home_release_facts','UPDATE'),
                    has_table_privilege(current_user,'public.home_release_facts','DELETE'),
                    has_table_privilege(current_user,'public.home_release_facts','TRUNCATE')"
        ),
        "t|f|f|f|f",
        "application projection privilege must be read only"
    );

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = pg_sql(
        &url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES('home-release-r3-{stamp}@example.invalid','Home release R3 owner','$argon2id$fixture')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let mut books = Vec::new();
    let mut chapters = Vec::new();
    for suffix in ["older", "newer"] {
        let id: i64 = pg_sql(
            &url,
            &format!(
                "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
                 VALUES('ci:home-release-r3:{stamp}:{suffix}','ru','Home release R3 {suffix}','public','basic',{owner})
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
                title: "Home release R3 chapter",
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
            chapters.push(saved.chapter_id);
            assert_eq!(
                author
                    .create_published_free_chapter(owner, &request)
                    .await
                    .unwrap(),
                saved,
                "network retry must not create another projection fact"
            );
            assert_eq!(
                pg_sql(
                    &url,
                    &format!(
                        "SELECT count(*) FROM chapter_first_release_events e
                         JOIN public.home_release_facts f USING(chapter_id)
                         WHERE e.chapter_id={} AND e.version_id={}
                           AND f.book_id={id} AND f.released_at=e.created_at",
                        saved.chapter_id, saved.version_id
                    )
                ),
                "1"
            );
        }
    }

    let pg = PgShowcases::new(pool.clone());
    let latest_id = u64::try_from(books[1]).unwrap();
    assert_eq!(check(&pg, &url, 1).await[0], latest_id);
    let detailed = pg.recent_free_release_rows(1).await.unwrap();
    assert_eq!(detailed[0].book.id, latest_id);
    let release = detailed[0].chapter.as_ref().unwrap();
    assert_eq!(release.chapter_id, u64::try_from(chapters[3]).unwrap());
    assert_eq!(release.chapter_no, "2");
    assert_eq!(release.chapter_title, "Home release R3 chapter");
    let expected_time = pg_sql(
        &url,
        &format!(
            "SELECT to_char(released_at AT TIME ZONE 'UTC','DD.MM.YYYY HH24:MI')
             FROM public.home_release_facts WHERE chapter_id={}",
            chapters[3]
        ),
    );
    assert_eq!(release.released_utc, expected_time);
    use tor_search::repositories::showcases::ReleaseFeedFilter;
    let feed = pg.release_feed(ReleaseFeedFilter::All, None).await.unwrap();
    assert!(!feed.authenticated);
    assert_eq!(
        feed.facts
            .iter()
            .take(2)
            .map(|row| row.chapter.chapter_id)
            .collect::<Vec<_>>(),
        vec![
            u64::try_from(chapters[3]).unwrap(),
            u64::try_from(chapters[2]).unwrap()
        ]
    );
    assert!(feed.facts.iter().all(|row| !row.saved && !row.reading));
    assert!(pg
        .release_feed(ReleaseFeedFilter::Saved, None)
        .await
        .unwrap()
        .facts
        .is_empty());
    check(&pg, &url, 12).await;
    // Exclusions must precede both R5 limits. A skipped newest book must
    // backfill from the next eligible release, including a multi-chapter book.
    let digest = stamp.to_be_bytes().repeat(2);
    let digest_hex = format!("{stamp:032x}{stamp:032x}");
    pg_sql(
        &url,
        &format!(
            "INSERT INTO sessions(user_id,token_hash,expires_at)
           VALUES({owner},decode('{digest_hex}','hex'),now()+interval '1 hour');
         UPDATE books SET tags=ARRAY['release-omitted'] WHERE id={latest_id};
         INSERT INTO rec_topic_preferences(user_id,revision,excluded_tags)
           VALUES({owner},1,ARRAY['release-omitted'])"
        ),
    );
    let reader =
        PgShowcases::new(pool.clone()).with_session_digest(Some(digest.try_into().unwrap()));
    pg_sql(
        &url,
        &format!(
            "INSERT INTO reader_library_items(user_id,book_id) VALUES({owner},{})",
            books[0]
        ),
    );
    let saved = reader
        .release_feed(ReleaseFeedFilter::Saved, None)
        .await
        .unwrap();
    assert!(saved.authenticated);
    assert_eq!(saved.facts.len(), 2);
    assert!(saved
        .facts
        .iter()
        .all(|row| row.book.id == books[0] as u64 && row.saved));
    assert!(reader
        .release_feed(ReleaseFeedFilter::Reading, None)
        .await
        .unwrap()
        .facts
        .is_empty());
    let releases = ReleaseShowcases::new(&reader)
        .recent_free_releases(1)
        .await
        .unwrap();
    assert_eq!(releases[0].id, u64::try_from(books[0]).unwrap());
    pg_sql(
        &url,
        &format!(
            "UPDATE books SET tags=ARRAY['release-omitted'] WHERE id={};
         UPDATE books SET tags=ARRAY[]::text[] WHERE id={latest_id}",
            books[0]
        ),
    );
    let releases = ReleaseShowcases::new(&reader)
        .recent_free_releases(24)
        .await
        .unwrap();
    assert_eq!(releases[0].id, latest_id);
    assert!(!releases
        .iter()
        .any(|b| b.id == u64::try_from(books[0]).unwrap()));
    pg_sql(
        &url,
        &format!(
            "DELETE FROM rec_topic_preferences WHERE user_id={owner};
         DELETE FROM sessions WHERE token_hash=decode('{digest_hex}','hex');
         UPDATE books SET tags=ARRAY[]::text[] WHERE id={}",
            books[0]
        ),
    );
    let all = check(&pg, &url, 24).await;
    for id in &books {
        let id = u64::try_from(*id).unwrap();
        assert_eq!(all.iter().filter(|&&book| book == id).count(), 1);
    }
    assert_eq!(
        ReleaseShowcases::new(&pg).recent_free_releases(0).await,
        Err(SearchError::Invalid)
    );
    assert_eq!(
        ReleaseShowcases::new(&pg).recent_free_releases(25).await,
        Err(SearchError::Invalid)
    );
    pg_sql(
        &url,
        &format!("UPDATE books SET admin_hold=true WHERE id={}", books[1]),
    );
    assert!(!check(&pg, &url, 24).await.contains(&latest_id));
    pg_sql(
        &url,
        &format!("UPDATE books SET admin_hold=false WHERE id={}", books[1]),
    );
    assert_eq!(check(&pg, &url, 24).await, all);
    // Holding only the latest chapter must fall back to the same book's
    // earlier real release, not lose the book or reuse the newer timestamp.
    let last = chapters[3];
    pg_sql(
        &url,
        &format!("UPDATE chapters SET admin_hold=true WHERE id={last}"),
    );
    assert!(check(&pg, &url, 24).await.contains(&latest_id));
    let detail = pg.recent_free_release_rows(24).await.unwrap();
    let restored = detail.iter().find(|row| row.book.id == latest_id).unwrap();
    assert_eq!(
        restored.chapter.as_ref().unwrap().chapter_id,
        u64::try_from(chapters[2]).unwrap()
    );
    pg_sql(
        &url,
        &format!("UPDATE chapters SET admin_hold=false WHERE id={last}"),
    );
    assert_eq!(check(&pg, &url, 24).await, all);
    // Book authority and chapter authority must be checked independently.
    pg_sql(
        &url,
        &format!(
            "UPDATE books SET access_level='adult' WHERE id={}",
            books[1]
        ),
    );
    assert!(!check(&pg, &url, 24).await.contains(&latest_id));
    pg_sql(
        &url,
        &format!(
            "UPDATE books SET access_level='basic' WHERE id={}",
            books[1]
        ),
    );
    assert_eq!(check(&pg, &url, 24).await, all);
    pg_sql(
        &url,
        &format!(
            "UPDATE chapters SET admin_hold=true WHERE book_id={}",
            books[1]
        ),
    );
    assert!(!check(&pg, &url, 24).await.contains(&latest_id));
    pg_sql(
        &url,
        &format!(
            "UPDATE chapters SET admin_hold=false WHERE book_id={}",
            books[1]
        ),
    );
    assert_eq!(check(&pg, &url, 24).await, all);
    // Concurrent real publications on distinct books must commit both
    // canonical facts and their ordered projection, without shared refresh.
    let key_a = generate_session_token();
    let key_b = generate_session_token();
    let request_a = save_chapter(SaveChapterRequest {
        book_id: u64::try_from(books[0]).unwrap(),
        chapter_id: None,
        number: 3,
        expected_revision: 0,
        title: "Concurrent A",
        body: "Concurrent first release A",
        access: "free",
        price_amount: 0,
        command_key: &key_a,
    })
    .unwrap();
    let request_b = save_chapter(SaveChapterRequest {
        book_id: u64::try_from(books[1]).unwrap(),
        chapter_id: None,
        number: 3,
        expected_revision: 0,
        title: "Concurrent B",
        body: "Concurrent first release B",
        access: "free",
        price_amount: 0,
        command_key: &key_b,
    })
    .unwrap();
    let (a, b) = tokio::join!(
        author.create_published_free_chapter(owner, &request_a),
        author.create_published_free_chapter(owner, &request_b),
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_ne!(a.chapter_id, b.chapter_id);
    for (saved, id) in [(a, books[0]), (b, books[1])] {
        assert_eq!(
            pg_sql(
                &url,
                &format!(
                    "SELECT count(*) FROM chapter_first_release_events e
                     JOIN public.home_release_facts f USING(chapter_id)
                     WHERE e.chapter_id={} AND e.version_id={}
                       AND f.book_id={id} AND f.released_at=e.created_at",
                    saved.chapter_id, saved.version_id
                )
            ),
            "1"
        );
    }
    check(&pg, &url, 24).await;

    // A real batch of first publications spans the exact cursor boundary.
    for number in 4..=29 {
        let key = generate_session_token();
        let request = save_chapter(SaveChapterRequest {
            book_id: books[1] as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: "Paged release",
            body: "Isolated publication",
            access: "free",
            price_amount: 0,
            command_key: &key,
        })
        .unwrap();
        author
            .create_published_free_chapter(owner, &request)
            .await
            .unwrap();
    }
    let first = pg.release_feed(ReleaseFeedFilter::All, None).await.unwrap();
    assert_eq!(first.facts.len(), 24);
    let next = pg
        .release_feed(ReleaseFeedFilter::All, first.next)
        .await
        .unwrap();
    assert!(first.next.is_some());
    assert!(!next.facts.is_empty());
    assert!(next.facts.iter().all(|row| first
        .facts
        .iter()
        .all(|prior| prior.chapter.chapter_id != row.chapter.chapter_id)));

    // Fact identity stays immutable across authority changes.
    assert_eq!(
        pg_sql(
            &url,
            "SELECT count(*) FROM (
                 (SELECT e.chapter_id,c.book_id,e.created_at
                  FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id
                  EXCEPT SELECT chapter_id,book_id,released_at FROM public.home_release_facts)
                 UNION ALL
                 (SELECT chapter_id,book_id,released_at FROM public.home_release_facts
                  EXCEPT SELECT e.chapter_id,c.book_id,e.created_at
                  FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id)
             ) delta"
        ),
        "0"
    );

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
        ReleaseShowcases::new(&PgShowcases::new(unavailable))
            .recent_free_releases(12)
            .await,
        Err(SearchError::Unavailable)
    );
}
