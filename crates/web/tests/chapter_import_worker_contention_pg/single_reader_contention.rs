//! PERF-STATIC-10b: shared-pool HTTP with the SINGLE import metadata path.
//! Real PG and actual Axum routes; synthetic immutable upload receipts only.
use super::{call, isolated_psql, ORIGIN};
use axum::{http::StatusCode, Router};
use sha2::{Digest, Sha256};
use std::{
    num::NonZeroU32,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Barrier;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::{
    repositories::{
        free_s3_publish::{PgFreeS3Publication, VerifiedFreeImportEdition},
        postgres::PgAuthoring,
        PgCatalog,
    },
    services::{authoring::new_book, chapter_file_import::ImportedChapter},
};
use tor_reading::repositories::PgReader;
use tor_social::{repositories::mail::PgMail, services::MailService};

const CHAPTERS: usize = 500;
const REQUESTS: usize = 40;
const BUCKET: &str = "tor-private-s349-ci";

struct Route {
    name: &'static str,
    path: String,
    cookie: String,
    marker: String,
}

struct Evidence {
    name: &'static str,
    samples: Vec<Duration>,
    overlap: usize,
}

fn emit(phase: &str, evidence: &mut Evidence) {
    assert!(!evidence.samples.is_empty());
    evidence.samples.sort_unstable();
    let n = evidence.samples.len();
    let p50 = evidence.samples[(n * 50).div_ceil(100) - 1];
    let p95 = evidence.samples[(n * 95).div_ceil(100) - 1];
    let max = evidence.samples[n - 1];
    println!(
        "PERF_STATIC_10B phase={phase} route={} samples={n} overlap={} p50_us={} p95_us={} max_us={}",
        evidence.name,
        evidence.overlap,
        p50.as_micros(),
        p95.as_micros(),
        max.as_micros()
    );
    // Loose correctness/liveness budget, not a timing-ratio gate on CI hardware.
    assert!(p95 < Duration::from_secs(3), "{} starved", evidence.name);
}

async fn register(accounts: &PgAccounts, name: &str, hash: &str) -> (i64, String) {
    let token = generate_session_token();
    let id = accounts
        .register_with_session(
            &format!("{name}@example.invalid"),
            name,
            hash,
            &session_token_digest(&token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    (id, format!("tor-dev-session={token}"))
}

async fn import_metadata(
    store: &PgFreeS3Publication,
    actor: i64,
    book: i64,
    key: &str,
    chapters: &[ImportedChapter],
) -> Duration {
    let start = Instant::now();
    let reserved = store
        .prepare_import(actor, book, key, chapters)
        .await
        .unwrap();
    assert_eq!(reserved.len(), CHAPTERS);
    for (chapter, edition) in chapters.iter().zip(&reserved) {
        assert!(!edition.verified);
        let receipt = VerifiedFreeImportEdition {
            chapter_id: edition.chapter_id,
            version_id: edition.version_id,
            sha256: Sha256::digest(chapter.body.as_bytes()).into(),
            size_bytes: chapter.body.len() as u64,
        };
        store
            .mark_import_verified(actor, key, BUCKET, &receipt)
            .await
            .unwrap();
    }
    let editions: Vec<_> = chapters
        .iter()
        .zip(reserved)
        .map(|(chapter, edition)| VerifiedFreeImportEdition {
            chapter_id: edition.chapter_id,
            version_id: edition.version_id,
            sha256: Sha256::digest(chapter.body.as_bytes()).into(),
            size_bytes: chapter.body.len() as u64,
        })
        .collect();
    assert_eq!(
        store
            .finish_import(actor, book, key, chapters, BUCKET, &editions)
            .await,
        Ok(CHAPTERS)
    );
    start.elapsed()
}

async fn sample_routes(
    catalog: &PgCatalog,
    app: &Router,
    routes: &[Route],
    gate: Arc<Barrier>,
    active: Arc<AtomicBool>,
) -> Vec<Evidence> {
    let mut tasks = tokio::task::JoinSet::new();
    for route in routes {
        let app = app.clone();
        let name = route.name;
        let path = route.path.clone();
        let cookie = route.cookie.clone();
        let marker = route.marker.clone();
        let gate = gate.clone();
        let active = active.clone();
        tasks.spawn(async move {
            let mut evidence = Evidence {
                name,
                samples: Vec::with_capacity(REQUESTS),
                overlap: 0,
            };
            gate.wait().await;
            for _ in 0..REQUESTS {
                let concurrent = active.load(Ordering::Acquire);
                let start = Instant::now();
                let (status, body) = call(&app, &path, &cookie, None).await;
                evidence.samples.push(start.elapsed());
                assert_eq!(status, StatusCode::OK, "{name}");
                assert!(body.contains(&marker), "{name}: expected fixture marker");
                if concurrent {
                    evidence.overlap += 1;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            evidence
        });
    }
    let pool = catalog.pool();
    tasks.spawn(async move {
        let mut evidence = Evidence {
            name: "pool_acquire",
            samples: Vec::with_capacity(REQUESTS),
            overlap: 0,
        };
        gate.wait().await;
        for _ in 0..REQUESTS {
            let concurrent = active.load(Ordering::Acquire);
            let start = Instant::now();
            let connection = tokio::time::timeout(Duration::from_secs(3), pool.acquire())
                .await
                .expect("shared pool timeout")
                .expect("shared pool available");
            evidence.samples.push(start.elapsed());
            drop(connection);
            if concurrent {
                evidence.overlap += 1;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        evidence
    });
    let mut result = Vec::new();
    while !tasks.is_empty() {
        let joined = tasks.join_next().await.unwrap();
        result.push(joined.expect("route or pool sampler joined"));
    }
    result.sort_unstable_by_key(|row| row.name);
    result
}

fn verify_import(url: &str, book: i64) {
    let exact = isolated_psql(
        url,
        &format!(
            "SELECT count(*) FROM free_chapter_import_reservations r
             JOIN chapters c ON c.id=r.chapter_id AND c.book_id=r.book_id
             JOIN chapter_versions v ON v.id=r.version_id AND v.chapter_id=c.id
             JOIN free_chapter_storage_objects f ON f.chapter_id=c.id AND f.version_id=v.id
             JOIN chapter_publications p ON p.chapter_id=c.id AND p.version_id=v.id
             JOIN free_chapter_import_uploads u ON u.version_id=v.id
             JOIN books b ON b.id=c.book_id
             WHERE r.book_id={book} AND b.visibility='draft'
               AND c.chapter_no=r.chapter_no AND c.title=r.title
               AND v.body_markdown IS NULL AND v.content_sha256=r.content_sha256
               AND f.sha256=r.content_sha256 AND f.size_bytes=r.size_bytes
               AND u.content_sha256=f.sha256 AND u.size_bytes=f.size_bytes
               AND f.bucket='{BUCKET}' AND u.bucket=f.bucket"
        ),
    );
    assert_eq!(exact, CHAPTERS.to_string());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL18 /tor_ci"]
async fn perf_static_single_import_and_reader_routes_share_three_connections() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated TEST_DATABASE_URL");
    let parsed = reqwest::Url::parse(&url).unwrap();
    assert_eq!(parsed.scheme(), "postgresql");
    assert_eq!(parsed.host_str(), Some("127.0.0.1"));
    assert_eq!(parsed.username(), "tor_app");
    assert_eq!(parsed.path(), "/tor_ci");
    assert!(parsed.query().is_none() && parsed.fragment().is_none());
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let author = PgAuthoring::new(pool.clone());
    let store = PgFreeS3Publication::new(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let hash = hash_password("PerfStaticMixedFixture2026").unwrap();
    let (owner, _) = register(&accounts, &format!("perf-owner-{nonce}"), &hash).await;
    let (reader, cookie) = register(&accounts, &format!("perf-reader-{nonce}"), &hash).await;
    let mail = MailService::new(PgMail::new(pool.clone()));
    let mut peer_marker = String::new();
    for index in 0..100 {
        let name = format!("perf-peer-{nonce}-{index:03}");
        let (peer, _) = register(&accounts, &name, &hash).await;
        mail.start(reader, peer).await.unwrap();
        peer_marker = name;
    }

    let title = format!("PerfMixed{nonce}");
    let public: i64 = isolated_psql(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
             VALUES('ci:{title}','ru','{title}','public','basic') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let chapter_title = format!("PerfChapter{nonce}");
    let chapter: i64 = isolated_psql(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({public},1,'{chapter_title}','public','free',0) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let _ = isolated_psql(
        &url,
        &format!(
            "WITH version AS (
                INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
                VALUES({chapter},1,'Public benchmark body') RETURNING id
             )
             INSERT INTO chapter_publications(chapter_id,version_id)
             SELECT {chapter},id FROM version"
        ),
    );
    assert_eq!(
        isolated_psql(
            &url,
            &format!("UPDATE users SET can_create_books=true WHERE id={owner} RETURNING id"),
        ),
        owner.to_string()
    );
    let mut drafts = Vec::new();
    for phase in ["alone", "mixed"] {
        let key = generate_session_token();
        let book = new_book(
            &format!("ci:perf-static-mixed:{nonce}:{phase}"),
            "ru",
            &format!("Private benchmark import {nonce} {phase}"),
            &key,
        )
        .unwrap();
        drafts.push(author.create_owned_book(owner, &book).await.unwrap());
    }
    let chapters: Vec<_> = (1..=CHAPTERS)
        .map(|n| ImportedChapter {
            number: n as i32,
            title: format!("Chapter {n}"),
            body: format!("Chapter {n}\n\n{}", "Synthetic text 中文😀\n\n".repeat(30)),
        })
        .collect();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog.clone(),
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let routes = [
        Route {
            name: "catalog",
            path: format!("/catalog?q={title}"),
            cookie: String::new(),
            marker: title.clone(),
        },
        Route {
            name: "book",
            path: format!("/books/{public}"),
            cookie: String::new(),
            marker: title,
        },
        Route {
            name: "reader",
            path: format!("/reader/{chapter}"),
            cookie: String::new(),
            marker: chapter_title,
        },
        Route {
            name: "mail_100",
            path: "/mail?limit=100".to_owned(),
            cookie,
            marker: peer_marker,
        },
    ];

    // Warm up the exact routes, including real authorization and full HTML.
    for route in &routes {
        let (status, body) = call(&app, &route.path, &route.cookie, None).await;
        assert_eq!(status, StatusCode::OK, "{}", route.name);
        assert!(body.contains(&route.marker), "{}", route.name);
    }
    let active = Arc::new(AtomicBool::new(false));
    let idle = sample_routes(
        &catalog,
        &app,
        &routes,
        Arc::new(Barrier::new(routes.len() + 1)),
        active.clone(),
    )
    .await;
    let alone = import_metadata(
        &store,
        owner,
        drafts[0],
        &generate_session_token(),
        &chapters,
    )
    .await;
    let gate = Arc::new(Barrier::new(routes.len() + 2));
    let mixed_gate = gate.clone();
    let mixed_active = active.clone();
    let import = async {
        mixed_active.store(true, Ordering::Release);
        mixed_gate.wait().await;
        let elapsed = import_metadata(
            &store,
            owner,
            drafts[1],
            &generate_session_token(),
            &chapters,
        )
        .await;
        mixed_active.store(false, Ordering::Release);
        elapsed
    };
    let (mixed, concurrent) = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(sample_routes(&catalog, &app, &routes, gate, active), import)
    })
    .await
    .expect("mixed workload completed");
    for mut row in idle {
        assert_eq!(row.samples.len(), REQUESTS);
        assert_eq!(row.overlap, 0);
        emit("idle", &mut row);
    }
    for mut row in mixed {
        assert_eq!(row.samples.len(), REQUESTS);
        assert!(row.overlap > 0, "{}: no concurrent sample", row.name);
        emit("mixed", &mut row);
    }
    println!(
        "PERF_STATIC_10B import_chapters={CHAPTERS} alone_us={} mixed_us={}",
        alone.as_micros(),
        concurrent.as_micros()
    );
    verify_import(&url, drafts[0]);
    verify_import(&url, drafts[1]);
    pool.close().await;
}
