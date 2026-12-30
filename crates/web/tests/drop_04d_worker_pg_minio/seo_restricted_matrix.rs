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
    chapter_import_worker::ChapterImportWorkerResult, guest_reading_pilot::GuestReadingPilot,
    seo_http::chapter_delivery::prepare_with_store,
};
use tower::ServiceExt;

const ORIGIN: &str = "https://pandaolate.ru";
const BUCKET: &str = "tor-auth-read-matrix-ci";

fn marker(number: usize) -> String {
    format!("FREE_TAIL_{number:04}_END")
}

fn access_form(html: &str) -> &str {
    html.split_once("data-access-form")
        .expect("owner properties must contain a combined access form")
        .1
        .split_once("</form>")
        .expect("combined access form must be closed")
        .0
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

struct OwnerEditor {
    cookie: String,
    csrf: String,
    path: String,
}

impl OwnerEditor {
    async fn save(&self, app: &Router, mode: &str, cutoff: usize, revision: i64) -> StatusCode {
        let form = format!(
            "guest_read_mode={mode}&guest_open_through_chapter_no={cutoff}&guest_preview_percent=20&expected_revision={revision}&csrf_token={}",
            self.csrf
        );
        post(app, &self.path, &self.cookie, ORIGIN, &form).await
    }
}

async fn post(app: &Router, path: &str, cookie: &str, origin: &str, form: &str) -> StatusCode {
    app.clone()
        .oneshot(
            Request::builder()
                .uri(path)
                .method(Method::POST)
                .header(header::ORIGIN, origin)
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(form.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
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
        "1",
        "the disposable matrix must start with the closed migration fence"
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
        assert!(values[1] > 0);
        ids.push(u64::try_from(values[1]).unwrap());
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
                    chapter_id: i64::try_from(id).unwrap(),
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
    let base_app = tor_web::router_with_postgres_reading_auth_free_s3(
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

    // The test uses a real live owner session and existing settings form.
    // The fixture grants no HTTP pilot until the disposable fence is removed
    // and the selected book passes the actual runtime admission probe.
    let owner_token = generate_session_token();
    let owner_digest = session_token_digest(&owner_token);
    pg(
        &f.url,
        &format!(
            "INSERT INTO sessions(token_hash,user_id,expires_at)
             VALUES(decode('{}','hex'),{},now()+INTERVAL '1 hour')",
            hex::encode(owner_digest),
            f.actor
        ),
    );
    pg(
        &f.url,
        &format!(
            "INSERT INTO book_members(book_id,user_id,role)
             VALUES({},{} ,'owner') ON CONFLICT (book_id,user_id) DO NOTHING",
            f.book, f.actor
        ),
    );
    let settings = format!("/me/books/{}/settings", f.book);
    let csrf = generate_session_token();
    let editor = OwnerEditor {
        cookie: format!("__Host-tor-session={owner_token}; __Host-tor-csrf={csrf}"),
        csrf,
        path: format!("{settings}/guest-reading"),
    };
    let (status, _, html) = get(
        &base_app,
        Method::GET,
        &settings,
        Some(&editor.cookie),
        false,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("value=\"login_preview\" disabled"));
    assert_eq!(
        editor.save(&base_app, "login_preview", 0, 1).await,
        StatusCode::FORBIDDEN
    );
    assert!(GuestReadingPilot::prepare(&f.catalog, f.book, false)
        .await
        .is_err());
    scope::install(&f).await;
    let pilot = GuestReadingPilot::prepare(&f.catalog, f.book, true)
        .await
        .unwrap();
    let app = base_app.clone().layer(axum::Extension(pilot));
    let (status, _, html) = get(&app, Method::GET, &settings, Some(&editor.cookie), false).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("value=\"login_preview\">"));
    assert!(access_form(&html).contains("name=\"guest_revision\" value=\"1\""));
    assert!(html.contains(&format!("value=\"{}\"", editor.csrf)));
    let forged = format!(
        "title=AUTH-READ forged new restricted book&target_language=ru&command_key={}&guest_read_mode=login_preview&guest_open_through_chapter_no=0&guest_preview_percent=20&csrf_token={}",
        generate_session_token(), editor.csrf
    );
    assert_eq!(
        post(
            &app,
            "/me/books",
            &editor.cookie,
            ORIGIN,
            &forged.replace(' ', "+")
        )
        .await,
        StatusCode::FORBIDDEN
    );
    let other = super::support::insert_book(&f.url, f.actor, "AUTH-READ non-pilot");
    scope::reject_other_book(&f, other);
    let other_path = format!("/me/books/{other}/settings/guest-reading");
    let denied = OwnerEditor {
        cookie: editor.cookie.clone(),
        csrf: editor.csrf.clone(),
        path: other_path,
    };
    assert_eq!(
        denied.save(&app, "login_preview", 0, 0).await,
        StatusCode::FORBIDDEN
    );
    let wrong = OwnerEditor {
        cookie: format!("{cookie}; __Host-tor-csrf={}", editor.csrf),
        csrf: editor.csrf.clone(),
        path: editor.path.clone(),
    };
    assert_eq!(
        wrong.save(&app, "login_preview", 0, 1).await,
        StatusCode::NOT_FOUND
    );
    let forged = format!(
        "guest_read_mode=login_preview&guest_open_through_chapter_no=0&guest_preview_percent=20&expected_revision=1&csrf_token={}",
        editor.csrf
    );
    assert_eq!(
        post(
            &app,
            &editor.path,
            &editor.cookie,
            "https://foreign.invalid",
            &forged
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(
            &app,
            &editor.path,
            &editor.cookie,
            ORIGIN,
            &forged.replace(&editor.csrf, "invalid")
        )
        .await,
        StatusCode::FORBIDDEN
    );
    // Actually restrict through the owner HTTP CAS before checking TOC.
    assert_eq!(
        editor.save(&app, "login_preview", 0, 1).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        editor.save(&app, "login_preview", 10, 1).await,
        StatusCode::CONFLICT
    );
    let mut cursor = None::<String>;
    let mut toc = Vec::new();
    let mut paid_count = 0;
    for _ in 0..6 {
        let page = reader
            .public_book_page(u64::try_from(f.book).unwrap(), 100, cursor.as_deref())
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
        let revision = if phase == 0 { 2 } else { phase as i64 + 1 };
        assert_eq!(
            editor.save(&app, "login_preview", cutoff, revision).await,
            StatusCode::SEE_OTHER
        );
        let (status, _, html) =
            get(&app, Method::GET, &settings, Some(&editor.cookie), false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(html.contains("value=\"login_preview\" selected"));
        assert!(html.contains(&format!("step=\"1\" value=\"{cutoff}\"")));
        assert!(access_form(&html)
            .contains(&format!("name=\"guest_revision\" value=\"{}\"", phase + 2)));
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
            .seo_public_book_indexable(u64::try_from(f.book).unwrap())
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
    browser::check(&f, ids[0], ids[10], ids[300]).await;

    scope::reject_early_restore(&f);

    // The same owner can explicitly restore open; the editor remains the
    // only source of policy revisions and audit receipts in this matrix.
    assert_eq!(
        editor.save(&app, "open", 10, 5).await,
        StatusCode::SEE_OTHER
    );
    let (status, headers, html) = get(&app, Method::GET, &path, None, false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["x-robots-tag"], "index,follow");
    assert!(html.contains(&marker(11)));
    let history = pg(
        &f.url,
        &format!(
            "SELECT revision||':'||new_mode||':'||new_open_through
             FROM book_guest_read_policy_events WHERE book_id={} AND actor_id={}
             ORDER BY revision",
            f.book, f.actor
        ),
    );
    assert_eq!(
        history,
        "2:login_preview:0\n3:login_preview:10\n4:login_preview:30\n5:login_preview:10\n6:open:10"
    );
    println!("AUTH_READ_OWNER_PILOT_PASS: owner CAS, scope, CSRF, audit, open restore");
    scope::restore(&f).await;

    // General admission no longer needs a per-book ID. Keep default OPEN,
    // permit explicit restricted creation, and permit editing both books.
    let general = scope::install_general(&f).await;
    let general_app = base_app.layer(axum::Extension(general));
    pg(
        &f.url,
        &format!(
            "UPDATE users SET can_create_books=TRUE WHERE id={}",
            f.actor
        ),
    );
    let (status, _, html) = get(
        &general_app,
        Method::GET,
        "/me/books/new",
        Some(&editor.cookie),
        false,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("value=\"open\" selected"));
    assert!(html.contains("value=\"login_preview\">"));
    for (title, policy) in [
        ("GeneralDefault", ""),
        (
            "GeneralRestricted",
            "&guest_read_mode=login_preview&guest_open_through_chapter_no=0&guest_preview_percent=20",
        ),
    ] {
        let form = format!(
            "title={title}&target_language=ru&command_key={}&csrf_token={}{policy}",
            generate_session_token(),
            editor.csrf
        );
        assert_eq!(
            post(&general_app, "/me/books", &editor.cookie, ORIGIN, &form).await,
            StatusCode::SEE_OTHER
        );
    }
    let rows = pg(
        &f.url,
        &format!(
            "SELECT title||':'||guest_read_mode||':'||guest_policy_revision
             FROM books WHERE owner_user_id={} AND title IN ('GeneralDefault','GeneralRestricted')
             ORDER BY title",
            f.actor
        ),
    );
    assert_eq!(
        rows,
        "GeneralDefault:open:0\nGeneralRestricted:login_preview:1"
    );
    let new_id: i64 = pg(
        &f.url,
        &format!(
            "SELECT id FROM books WHERE owner_user_id={} AND title='GeneralRestricted'",
            f.actor
        ),
    )
    .parse()
    .unwrap();
    scope::reject_early_general_close(&f);
    let new_editor = OwnerEditor {
        cookie: editor.cookie.clone(),
        csrf: editor.csrf.clone(),
        path: format!("/me/books/{new_id}/settings/guest-reading"),
    };
    assert_eq!(
        new_editor.save(&general_app, "open", 0, 1).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        editor.save(&general_app, "login_preview", 10, 6).await,
        StatusCode::SEE_OTHER
    );
    let (status, _, html) = get(&general_app, Method::GET, &path, None, false).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains(&marker(11)));
    assert_eq!(
        editor.save(&general_app, "open", 10, 7).await,
        StatusCode::SEE_OTHER
    );
    general_runtime::check(&f, &editor, ids[10], marker(11)).await;
    scope::close_general(&f).await;
}

#[path = "seo_pilot_scope.rs"]
mod scope;

#[path = "seo_restricted_browser.rs"]
mod browser;

#[path = "seo_general_runtime.rs"]
mod general_runtime;
