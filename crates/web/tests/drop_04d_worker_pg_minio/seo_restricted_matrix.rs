//! AUTH-READ-05 acceptance: real restricted rows in a separate disposable DB.
//! The production rollout constraint remains installed by all migrations.
use super::{pg, Fixture};
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, Method, Request, StatusCode},
    Router,
};
use std::{collections::BTreeSet, fmt::Write, num::NonZeroU32};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::guest_prefix::{GuestPrefixTarget, PgGuestPrefix};
use tor_reading::repositories::PgReader;
use tor_search::PgSearch;
use tor_web::{
    chapter_import_worker::ChapterImportWorkerResult,
    seo_http::chapter_delivery::prepare_with_store,
};
use tower::ServiceExt;

const ORIGIN: &str = "https://pandaolate.ru";
const BUCKET: &str = "tor-auth-read-matrix-ci";

fn marker(number: usize) -> String {
    format!("FREE_TAIL_{number:04}_END")
}

async fn get(
    app: &Router,
    method: Method,
    path: &str,
    cookie: Option<&str>,
    range: bool,
) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    if range {
        request = request.header(header::RANGE, "bytes=0-31");
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 2_000_000).await.unwrap();
    (status, headers, String::from_utf8(body.to_vec()).unwrap())
}

fn urls(xml: &str) -> BTreeSet<u64> {
    xml.split("<loc>")
        .skip(1)
        .map(|loc| {
            loc.strip_prefix("https://pandaolate.ru/reader/")
                .unwrap()
                .split_once("</loc>")
                .unwrap()
                .0
                .parse()
                .unwrap()
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "dedicated AUTH-READ matrix CI database and loopback MinIO only"]
async fn auth_read_restricted_matrix() {
    assert_eq!(
        std::env::var("TEST_DATABASE_URL").as_deref(),
        Ok("postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_auth_read_ci")
    );
    assert_eq!(std::env::var("TOR_AUTH_READ_MATRIX_CI").as_deref(), Ok("1"));
    let f = Fixture::new_in_bucket("AUTH-READ 500 chapter matrix", BUCKET).await;
    assert_eq!(
        pg(
            &f.url,
            "SELECT count(*) FROM pg_constraint WHERE conname='books_guest_read_rollout_closed'"
        ),
        "0",
        "only the isolated acceptance database may allow restricted rows"
    );

    // The catalog path may specialize the shared policy for anonymous BASIC
    // reads only. Compare SQL WHERE truth, including unknown/invalid inputs.
    assert_eq!(
        pg(
            &f.url,
            "SELECT count(*) FROM
               unnest(ARRAY['open','login_preview','invalid',NULL]::text[]) r(mode)
               CROSS JOIN unnest(ARRAY[-1,0,10,NULL]::integer[]) o(cutoff)
               CROSS JOIN unnest(ARRAY[10,20,30,50,99,NULL]::smallint[]) p(percent)
               CROSS JOIN unnest(ARRAY[-1,0,1,NULL]::bigint[]) v(revision)
               CROSS JOIN unnest(ARRAY[-1,0,1,10,11,NULL]::integer[]) c(number)
               CROSS JOIN unnest(ARRAY['basic','adult','pro_adult','invalid',NULL]::text[]) b(tier)
             WHERE ((auth_read_free_decision(mode,cutoff,percent,revision,number,tier,NULL::bytea)
                      = 'full_open') IS TRUE)
                IS DISTINCT FROM
                   ((tier='basic' AND auth_read_guest_extent(
                       mode,cutoff,percent,revision,number)='full') IS TRUE)"
        ),
        "0",
        "anonymous SEO policy must match the canonical session-aware decision"
    );

    let mut source = String::new();
    for number in 1..=300 {
        write!(
            source,
            "# Глава {number}: FREE {number}\nVisible beginning {number}. {} {}\n\n",
            "ordinary text ".repeat(60),
            marker(number)
        )
        .unwrap();
    }
    f.enqueue(&source).await;
    assert_eq!(
        f.worker(true).run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    assert_eq!(f.count("chapter_publications"), 300);
    assert_eq!(f.count("free_edition_active_storage"), 300);
    assert_eq!(f.count("free_chapter_storage_objects"), 0);

    // Legacy PAID metadata fixtures exercise the real public paywall and
    // exclusion predicates, not purchase or encrypted-source provisioning.
    pg(
        &f.url,
        &format!(
            "WITH paid AS (
                 INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
                 SELECT {},n,'PAID '||n,'public','paid',100
                 FROM generate_series(301,500) n RETURNING id
             ), editions AS (
                 INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
                 SELECT id,1,'PAID_PRIVATE_MARKER_'||id FROM paid RETURNING id,chapter_id
             )
             INSERT INTO chapter_publications(chapter_id,version_id)
             SELECT chapter_id,id FROM editions;
             UPDATE books SET visibility='public',access_level='basic',
                 guest_policy_revision=1 WHERE id={}",
            f.book, f.book
        ),
    );
    let rows = pg(
        &f.url,
        &format!(
            "SELECT c.chapter_no||':'||c.id||':'||p.version_id
             FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
             WHERE c.book_id={} ORDER BY c.chapter_no",
            f.book
        ),
    );
    let mut ids = Vec::new();
    let mut versions = Vec::new();
    for (i, row) in rows.lines().enumerate() {
        let values: Vec<i64> = row.split(':').map(|value| value.parse().unwrap()).collect();
        assert_eq!(values[0], i as i64 + 1);
        ids.push(values[1] as u64);
        versions.push(values[2]);
    }
    assert_eq!(ids.len(), 500);
    assert!(ids.iter().all(|id| *id > 0 && *id <= 10_000));
    let pool = f.catalog.pool();
    let search = PgSearch::new(pool.clone());
    let reader = PgReader::new(pool.clone());
    let accounts = PgAccounts::from_pool(pool.clone());
    let prefix = PgGuestPrefix::new(pool);
    let author = f.author();

    // Precompute actual verified PACK source projections before restriction.
    // The full source never enters an excerpt or a public transfer grant.
    for number in [1, 11, 30, 31, 300] {
        let id = ids[number - 1];
        let proof = prepare_with_store(&search, &reader, id, &author)
            .await
            .unwrap()
            .unwrap();
        prefix
            .prepare_current(
                GuestPrefixTarget {
                    book_id: f.book,
                    chapter_id: id as i64,
                    version_id: versions[number - 1],
                    policy_revision: 1,
                },
                &proof.chapter().body_markdown,
            )
            .await
            .unwrap();
    }

    let token = generate_session_token();
    let digest = session_token_digest(&token);
    let actor = accounts
        .register_with_session(
            "auth-read-matrix-reader@example.test",
            "Matrix reader",
            &hash_password("AuthReadMatrix2026").unwrap(),
            &digest,
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let cookie = format!("__Host-tor-session={token}");
    let app = tor_web::router_with_postgres_reading_auth_free_s3(
        f.catalog.clone(),
        reader.clone(),
        accounts.clone(),
        (true, ORIGIN.to_owned()),
        None,
        author,
    )
    .merge(tor_web::instrument_additional_routes(
        tor_web::free_pack_http::router(
            accounts,
            true,
            ORIGIN.to_owned(),
            f.client.clone(),
            BUCKET.to_owned(),
        )
        .unwrap(),
    ));

    // Actually restrict the book before checking public TOC discoverability.
    pg(
        &f.url,
        &format!(
            "UPDATE books SET guest_read_mode='login_preview',
             guest_open_through_chapter_no=0,guest_policy_revision=2 WHERE id={}",
            f.book
        ),
    );
    let mut cursor = None::<String>;
    let mut toc = Vec::new();
    let mut paid_count = 0;
    for _ in 0..6 {
        let page = reader
            .public_book_page(f.book as u64, 100, cursor.as_deref())
            .await
            .unwrap()
            .unwrap();
        paid_count += page
            .chapters
            .iter()
            .filter(|chapter| chapter.is_paid)
            .count();
        toc.extend(page.chapters.into_iter().map(|chapter| chapter.id));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(toc, ids);
    assert_eq!(paid_count, 200);
    assert!(cursor.is_none());

    for (phase, cutoff) in [0_usize, 10, 30, 10].into_iter().enumerate() {
        pg(
            &f.url,
            &format!(
                "UPDATE books SET guest_read_mode='login_preview',
                   guest_open_through_chapter_no={cutoff},guest_preview_percent=20,
                   guest_policy_revision={} WHERE id={}",
                phase + 2,
                f.book
            ),
        );
        let expected: BTreeSet<_> = ids[..cutoff].iter().copied().collect();
        let candidates: BTreeSet<_> = search
            .seo_guest_full_chapter_candidates_in_bucket(0)
            .await
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.chapter_id)
            .collect();
        assert_eq!(candidates, expected);
        assert!(search
            .seo_public_book_indexable(f.book as u64)
            .await
            .unwrap());
        let (status, _, xml) = get(&app, Method::GET, "/sitemaps/chapters/0", None, false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(urls(&xml).is_empty(), "old policy evidence must vanish");

        // Actual no-JS HTTP GETs populate evidence for precisely the eligible
        // prefix; no forged evidence or metadata-only success is counted.
        for number in 1..=cutoff {
            let path = format!("/reader/{}", ids[number - 1]);
            let (status, headers, html) = get(&app, Method::GET, &path, None, false).await;
            assert_eq!(status, StatusCode::OK, "phase {phase}, chapter {number}");
            assert_eq!(headers["x-robots-tag"], "index,follow");
            assert!(html.contains(&marker(number)));
            assert!(!html.contains("data-free-s3-chapter="));
            assert!(html.contains(&format!("href=\"{ORIGIN}{path}\"")));
        }
        let (status, _, xml) = get(&app, Method::GET, "/sitemaps/chapters/0", None, false).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(urls(&xml), expected);
        assert_eq!(xml.matches("<loc>").count(), cutoff);
        let (status, _, index) = get(&app, Method::GET, "/sitemap.xml", None, false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(index.contains("/sitemaps/books/0"));
        assert_eq!(index.contains("/sitemaps/chapters/0"), cutoff > 0);

        for number in [1, 11, 30, 31, 300] {
            if number <= cutoff {
                continue;
            }
            let id = ids[number - 1];
            let path = format!("/reader/{id}");
            let (status, headers, html) = get(&app, Method::GET, &path, None, false).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
            assert!(html.contains("Visible beginning"));
            assert!(html.contains(&format!("/login?next=/reader/{id}")));
            assert!(!html.contains(&marker(number)));
            assert!(!html.contains("data-free-s3-"));
            assert!(!html.contains("rel=\"canonical\""));
            let route = format!("/api/v1/chapters/{id}/free-source");
            for method in [Method::GET, Method::HEAD] {
                let (status, _, text) = get(&app, method, &route, None, false).await;
                assert_eq!(status, StatusCode::NOT_FOUND);
                assert!(!text.contains(&marker(number)));
            }
        }
        for number in [301, 500] {
            let path = format!("/reader/{}", ids[number - 1]);
            let (status, headers, html) = get(&app, Method::GET, &path, None, false).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
            assert!(html.contains("Платная глава"));
            assert!(!html.contains("PAID_PRIVATE_MARKER"));
        }
    }

    // A held chapter must not shift the numeric prefix to chapter 11.
    pg(
        &f.url,
        &format!("UPDATE chapters SET admin_hold=TRUE WHERE id={}", ids[1]),
    );
    let (_, _, xml) = get(&app, Method::GET, "/sitemaps/chapters/0", None, false).await;
    let mut expected: BTreeSet<_> = ids[..10].iter().copied().collect();
    expected.remove(&ids[1]);
    assert_eq!(urls(&xml), expected);

    let id = ids[10];
    let path = format!("/reader/{id}");
    let route = format!("/api/v1/chapters/{id}/free-source");
    let (status, headers, shell) = get(&app, Method::GET, &path, Some(&cookie), false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
    assert!(shell.contains("data-free-same-origin=\"1\""));
    let (status, headers, text) = get(&app, Method::GET, &route, Some(&cookie), false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(!headers.contains_key(header::LOCATION));
    assert!(text.contains(&marker(11)));
    let (status, _, text) = get(&app, Method::GET, &route, Some(&cookie), true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!text.contains(&marker(11)));

    pg(
        &f.url,
        &format!("UPDATE sessions SET revoked_at=clock_timestamp() WHERE user_id={actor}"),
    );
    let (status, _, text) = get(&app, Method::GET, &route, Some(&cookie), false).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!text.contains(&marker(11)));
    let (status, headers, html) = get(&app, Method::GET, &path, Some(&cookie), false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
    assert!(!html.contains(&marker(11)));
    println!("AUTH_READ_RESTRICTED_MATRIX_PASS: 300 FREE, 200 PAID, 0/10/30/10, live HTTP, TOC, source and revocation");
}
