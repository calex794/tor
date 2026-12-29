//! NEwBOO book stats: browser routes are private and use real Book membership.
#![forbid(unsafe_code)]
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::{
    LikeMutation, PgBookLikes, PgChapterThanks, PgLibrary, PgReader, ThanksMutation,
};
use tor_recommendations::repositories::{PgBookStars, StarKind};
use tower::ServiceExt;

fn pg(url: &str, statement: &str) -> String {
    let result = std::process::Command::new("psql")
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
            statement,
        ])
        .output()
        .expect("psql");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

async fn get(app: &Router, path: &str, session: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder().uri(path);
    if let Some(token) = session {
        request = request.header(header::COOKIE, format!("tor-dev-session={token}"));
    }
    app.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}
async fn body(response: axum::response::Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), 128 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn book_stats_page_csv_owner_foreign_guest_and_csv_formulas() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci"), "production database forbidden");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let owner_token = generate_session_token();
    let foreign_token = generate_session_token();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner = accounts
        .register_with_session(
            &format!("stats-owner-{unique}@example.invalid"),
            "Stats owner",
            &hash_password("StatsOwnerTestOnly2026").unwrap(),
            &session_token_digest(&owner_token),
            std::num::NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    accounts
        .register_with_session(
            &format!("stats-other-{unique}@example.invalid"),
            "Stats other",
            &hash_password("StatsOtherTestOnly2026").unwrap(),
            &session_token_digest(&foreign_token),
            std::num::NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level) \
         VALUES('ci:stats-owner:{unique}','ru','=2+3 Stats','public',{owner},'basic') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        false,
        "http://127.0.0.1:3098".to_owned(),
    );
    let page = format!("/books/{book}/stats");
    let csv_path = format!("{page}/export.csv");
    let chapter: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount) \
             VALUES({book},1,'Бесплатная глава','public','free',0) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let version: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) \
             VALUES({chapter},1,'Readable chapter text for the public reader fixture.') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id) VALUES({chapter},{version})"
        ),
    );

    // The browser report reads only stored, confirmed thanks.
    let thanks = PgChapterThanks::new(pool.clone());
    assert_eq!(
        thanks.thank_visible_free(owner, chapter).await.unwrap(),
        ThanksMutation::Added
    );

    let bookmarks = PgLibrary::new(pool.clone());
    bookmarks.add_book(owner, book).await.unwrap();
    bookmarks.add_book(owner, book).await.unwrap();
    let likes = PgBookLikes::new(pool.clone());
    assert_eq!(
        likes.set_like(owner, book, true).await.unwrap(),
        LikeMutation::Added
    );
    // Ratings pass F-05's canonical completion requirement, not direct SQL.
    pg(
        &url,
        &format!(
            "INSERT INTO reader_chapter_completions
             (user_id,book_id,chapter_id,first_version_id,source_event_id)
             VALUES({owner},{book},{chapter},{version},gen_random_uuid())"
        ),
    );
    let stars = PgBookStars::new(pool.clone());
    stars
        .set_rating(owner, book, StarKind::Work, 4)
        .await
        .unwrap();
    stars
        .set_rating(owner, book, StarKind::Translation, 5)
        .await
        .unwrap();

    // HEAD probes must never count as chapter opens.
    let reader_path = format!("/reader/{chapter}");
    let head = app
        .clone()
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(reader_path.as_str())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    let before: i64 = pg(
        &url,
        &format!("SELECT count(*) FROM book_chapter_open_daily WHERE chapter_id={chapter}"),
    )
    .parse()
    .unwrap();
    assert_eq!(before, 0);
    assert_eq!(
        get(&app, &reader_path, Some(&owner_token)).await.status(),
        StatusCode::OK
    );
    let after: i64 = pg(
        &url,
        &format!("SELECT count(*) FROM book_chapter_open_daily WHERE chapter_id={chapter}"),
    )
    .parse()
    .unwrap();
    assert_eq!(after, 1);

    let guest = get(&app, &page, None).await;
    assert_eq!(guest.status(), StatusCode::SEE_OTHER);
    assert_eq!(guest.headers()[header::LOCATION], "/login");
    assert_eq!(
        get(&app, &page, Some(&foreign_token)).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, &csv_path, Some(&foreign_token)).await.status(),
        StatusCode::NOT_FOUND
    );
    let ok = get(&app, &page, Some(&owner_token)).await;
    assert_eq!(ok.status(), StatusCode::OK);
    assert_eq!(ok.headers()[header::CACHE_CONTROL], "no-store");
    let html = body(ok).await;
    assert!(html.contains("Статистика книги"));
    assert!(html.contains("Благодарностей: 1"));
    assert!(html.contains("Закладок: 1"));
    assert!(html.contains("Отметок «Нравится»: 1"));
    assert!(html.contains("Оценка произведения: 4.00 (голосов: 1)"));
    assert!(html.contains("Оценка перевода: 5.00 (голосов: 1)"));
    assert!(html.contains(r#"<th scope="col">Спасибо</th>"#));
    let region = r#"role="region" tabindex="0" aria-label="#;
    assert_eq!(html.matches(region).count(), 2);
    assert!(html.contains(r#"aria-label="Статистика по главам""#));
    assert!(html.contains(r#"aria-label="Динамика за 30 дней""#));
    assert!(html.contains(r#"id="report-scroll-help""#));
    assert!(html.contains(r#"<th scope="row">"#));
    assert!(html.contains("Топ 5 глав по благодарностям"));
    assert!(html.contains("«Спасибо»: 1"));
    assert!(html.contains("=2+3 Stats"));
    let csv = get(&app, &csv_path, Some(&owner_token)).await;
    assert_eq!(csv.status(), StatusCode::OK);
    assert_eq!(csv.headers()[header::CACHE_CONTROL], "no-store");
    let data = body(csv).await;
    assert!(data.contains("\"'=2+3 Stats\""), "formula must not execute");
    assert!(data.contains("book,0,"));
    assert!(data.contains("gross_minor,completed,thanks"));
    assert!(data.contains("thanks,bookmarks,work_rating_avg,work_rating_votes,"));
    assert!(data.contains("translation_rating_avg,translation_rating_votes,likes"));
    // This fixture contains no commas in titles: every CSV row must have
    // all 17 columns, even when chapter/day scores are intentionally blank.
    assert!(
        data.lines().all(|line| line.split(',').count() == 17),
        "book, chapter and day rows must agree with the CSV header"
    );
    let book_row = data
        .lines()
        .find(|line| line.starts_with("book,0,"))
        .unwrap();
    assert!(book_row.ends_with(",1,1,4.00,1,5.00,1,1"));
    assert!(data
        .lines()
        .any(|line| line.starts_with("book,0,") && line.ends_with(",1")));
    assert!(data.lines().any(|line| {
        line.starts_with("chapter,1,")
            && line.split(',').nth(10) == Some("1")
            && line.ends_with(",,,,,,")
    }));
    assert!(data.lines().any(|line| {
        line.starts_with("daily,0,")
            && line.split(',').nth(10) == Some("1")
            && line.ends_with(",,,,,,")
    }));
    let later = get(&app, &format!("{page}?after=1:5"), Some(&owner_token)).await;
    assert_eq!(later.status(), StatusCode::OK);
    let later_html = body(later).await;
    assert!(later_html.contains(format!("/books/{book}/stats/export.csv?after=1:5").as_str()));
    let later_csv = get(&app, &format!("{csv_path}?after=1:5"), Some(&owner_token)).await;
    assert_eq!(later_csv.status(), StatusCode::OK);
    assert_eq!(
        get(&app, &format!("{page}?after=oops"), Some(&owner_token))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    // The new tab is participant-only and reads the same keyed aggregate.
    let flow = format!("/books/{book}/stats/reading?days=7");
    assert_eq!(get(&app, &flow, None).await.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        get(&app, &flow, Some(&foreign_token)).await.status(),
        StatusCode::NOT_FOUND
    );
    pg(
        &url,
        &format!(
            "INSERT INTO flow_reading_period
              (days,book_id,until_day,visible,active,guest_visible,ambiguous,previous_visible,updated_at)
             VALUES(7,{book},floor(extract(epoch FROM now())/86400)::bigint+1,
                    120,60,40,0,60,floor(extract(epoch FROM now()))::bigint)"
        ),
    );
    let response = get(&app, &flow, Some(&owner_token)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let html = body(response).await;
    assert!(html.contains("author-flow-reading"));
    assert!(html.contains("1 ч 00 мин 00 с"));
    assert!(html.contains("Ваши нетто начисления"));
    assert!(html.contains("flow-book-sales"));
    assert!(!html.contains("Нетто авторский пул"));
    assert!(!html.contains("example.invalid"));
    assert_eq!(
        get(&app, &format!("{flow}&actor={owner}"), Some(&owner_token))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(
            &app,
            &format!("/books/{book}/stats/reading?days=91"),
            Some(&owner_token)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    pg(
        &url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert_eq!(
        get(&app, &flow, Some(&owner_token)).await.status(),
        StatusCode::NOT_FOUND
    );
    pg(
        &url,
        &format!("UPDATE books SET admin_hold=false WHERE id={book}"),
    );
    pg(
        &url,
        &format!("UPDATE sessions SET revoked_at=now() WHERE user_id={owner}"),
    );
    assert_ne!(
        get(&app, &flow, Some(&owner_token)).await.status(),
        StatusCode::OK
    );
    pool.close().await;
}
