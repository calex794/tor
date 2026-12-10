//! Actual bound Moscow occurrence opening two verified private editions.
use super::*;
use tor_books::{
    repositories::postgres::{PaidOpeningCadence, PaidOpeningDraftPause, PaidOpeningWrite},
    services::authoring::{save_chapter, AuthorError, SaveChapterRequest},
};
use tor_web::{paid_author_publish::BoundPaidOpeningStep, PgPaidAuthorPublisher};

pub(super) async fn verify_two(
    url: &str,
    (owner, session): (i64, &str),
    (paid_store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    free: &PgFreeAuthorPublisher<S3FreeChapterStore>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let paid = PgPaidAuthorPublisher::new(
        catalog,
        paid_store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:opening-two-bound','ru','Two configured openings','public',{owner},'basic') RETURNING id"
        ),
    );
    let mut editions = Vec::new();
    for (number, title) in [(1, "First bound opening"), (2, "Second bound opening")] {
        let entry = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title,
            body: TEXT_V2,
            access: "paid",
            price_amount: 175,
            command_key: &generate_session_token(),
        })
        .unwrap();
        paid.publish_bodyless(owner, &entry).await.unwrap();
        let chapter = scalar(
            url,
            &format!("SELECT id FROM chapters WHERE book_id={book} AND chapter_no={number}"),
        );
        let version = scalar(
            url,
            &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
        );
        editions.push(ChapterVersionRef {
            chapter_id: PositiveId::new(chapter).unwrap(),
            version_id: PositiveId::new(version).unwrap(),
        });
    }
    let now = scalar(
        url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let target = now / 60 * 60 - 60;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 1,
        moscow_minute: i32::try_from((target / 60 + 180).rem_euclid(1440)).unwrap(),
        configured_cap: 2,
    };
    let schedule = PgAuthoring::new(pool.clone());
    let digest = session_token_digest(session);
    assert_eq!(
        schedule
            .save_paid_opening_book_settings(
                &digest,
                book,
                (1, 0),
                PaidOpeningWrite::Override(cadence)
            )
            .await,
        Ok(1)
    );
    let view = schedule
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    let planned = PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, view, target)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!((planned.target_unix, planned.planned_chapters), (target, 2));
    let claim = schedule
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.book_id, book);
    assert_eq!(claim.policy_revision, planned.policy_revision);
    assert_eq!(claim.verified_chapters, 0);
    // Exact chapter IDs are supplied by the test. This is not a chapter
    // selection rule or a permissive fallback for blocked editions.
    assert_eq!(
        paid.resume_or_close_bound_paid_opening_one(free, &claim)
            .await,
        Ok(BoundPaidOpeningStep::PaidChaptersRemain)
    );
    let mut tx = pool.begin().await.unwrap();
    let (_, reserved) =
        PgPaidStorage::reserve_bound_paid_opening_free_version(&mut tx, &claim, editions[0])
            .await
            .unwrap();
    tx.commit().await.unwrap();
    let first = reserved.get();
    let first_chapter = editions[0].chapter_id.get();
    let second_chapter = editions[1].chapter_id.get();
    let policy = claim.policy_revision;
    let settings_app = tor_web::router_with_postgres_reading_auth(
        PgCatalog::connect(url).await.unwrap(),
        PgReader::new(pool.clone()),
        PgAccounts::from_pool(pool.clone()),
        false,
        ORIGIN.to_owned(),
    );
    let settings_route = format!("/me/books/{book}/settings");
    verify_pause_html(&settings_app, &settings_route, session, false).await;
    assert_eq!(
        schedule.owned_paid_opening_draft_pause(&digest, book).await,
        Ok(None)
    );
    let draft = scalar(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES ({first_chapter},2,'Synthetic private working draft') RETURNING id"
        ),
    );
    pg(
        url,
        &format!(
            "BEGIN; SELECT id FROM books WHERE id={book} FOR UPDATE;
             INSERT INTO chapter_working_drafts(chapter_id,version_id)
             VALUES({first_chapter},{draft}); COMMIT"
        ),
    );
    assert_eq!(
        schedule.owned_paid_opening_draft_pause(&digest, book).await,
        Ok(Some(PaidOpeningDraftPause {
            chapter_id: first_chapter,
            chapter_no: 1,
            target_unix: target,
        }))
    );
    let accounts = PgAccounts::from_pool(pool.clone());
    let (outsider_id, outsider_session) =
        user(&accounts, "enot-opening-pause-outsider@tor-ci.example").await;
    let outsider = session_token_digest(&outsider_session);
    assert_eq!(
        schedule
            .owned_paid_opening_draft_pause(&outsider, book)
            .await,
        Err(AuthorError::Missing)
    );
    verify_pause_html(&settings_app, &settings_route, session, true).await;
    let guest = private_get(&settings_app, &settings_route, None).await;
    assert_eq!(guest.status(), StatusCode::SEE_OTHER);
    assert!(!html_body(guest).await.contains("paid-opening-draft-pause"));
    let denied = private_get(&settings_app, &settings_route, Some(&outsider_session)).await;
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    assert!(!html_body(denied).await.contains("paid-opening-draft-pause"));
    // An active collaborator may see the general settings, not the owner's
    // private opening diagnostics.
    pg(
        url,
        &format!(
            "INSERT INTO book_members(book_id,user_id,role) VALUES({book},{outsider_id},'translator')"
        ),
    );
    verify_pause_html(&settings_app, &settings_route, &outsider_session, false).await;
    let outsider_settings =
        private_get(&settings_app, "/me/settings", Some(&outsider_session)).await;
    assert_eq!(outsider_settings.status(), StatusCode::OK);
    let csrf_cookie = outsider_settings
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|value| {
            value
                .to_str()
                .ok()?
                .strip_prefix("tor-dev-csrf=")?
                .split(';')
                .next()
                .map(str::to_owned)
        })
        .unwrap();
    let result = settings_app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("{settings_route}/paid-opening"))
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(
                    header::COOKIE,
                    format!("tor-dev-session={outsider_session}; tor-dev-csrf={csrf_cookie}"),
                )
                .body(Body::from(format!(
                    "expected_ownership=1&expected_revision=1&mode=off&chapters_per_slot=1&interval_days=1&moscow_time=06%3A00&configured_cap=0&csrf_token={csrf_cookie}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        schedule.owned_paid_opening_draft_pause(&digest, book).await,
        Ok(Some(PaidOpeningDraftPause {
            chapter_id: first_chapter,
            chapter_no: 1,
            target_unix: target,
        }))
    );
    for _ in 0..2 {
        assert_eq!(
            paid.resume_or_close_bound_paid_opening_one(free, &claim)
                .await,
            Ok(BoundPaidOpeningStep::WorkingDraftBlocksReservedChapter)
        );
    }
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT cap.remaining_openings,s.verified_chapters,s.closed_at IS NULL,
                   (SELECT count(*) FROM book_paid_opening_transition_receipts
                    WHERE book_id={book} AND authorization_id={policy}),
                   (SELECT count(*) FROM book_paid_opening_preparations
                    WHERE book_id={book} AND policy_revision={policy}
                      AND chapter_id={first_chapter} AND reserved_free_version_id={first}),
                   (SELECT count(*) FROM book_paid_opening_preparations
                    WHERE book_id={book} AND policy_revision={policy}
                      AND chapter_id={second_chapter})
                 FROM book_paid_opening_execution_caps cap
                 JOIN book_paid_free_opening_slots s USING(book_id,policy_revision)
                 WHERE cap.book_id={book}"
            )
        ),
        "2|0|t|0|1|0"
    );
    pg(
        url,
        &format!(
            "BEGIN; SELECT id FROM books WHERE id={book} FOR UPDATE;
             DELETE FROM chapter_working_drafts
             WHERE chapter_id={first_chapter} AND version_id={draft}; COMMIT"
        ),
    );
    assert_eq!(
        schedule.owned_paid_opening_draft_pause(&digest, book).await,
        Ok(None)
    );
    verify_pause_html(&settings_app, &settings_route, session, false).await;
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_OWNER_SETTINGS_HIDE_AND_SHOW_EXACT_PAUSE_OK"
    )
    .unwrap();
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_OWNER_SEES_ONLY_LIVE_EXACT_DRAFT_PAUSE_OK"
    )
    .unwrap();
    assert_eq!(
        paid.resume_or_close_bound_paid_opening_one(free, &claim)
            .await,
        Ok(BoundPaidOpeningStep::Opened {
            free_version_id: first,
        })
    );
    assert_eq!(
        paid.execute_bound_paid_opening_single(free, &claim, editions[0])
            .await,
        Ok(first)
    );
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_BLOCKED_DRAFT_KEEPS_EXACT_RESERVATION_WITHOUT_SKIP_OK"
    )
    .unwrap();
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_WORKING_DRAFT_REPORTS_SPECIFIC_SAFE_PAUSE_OK"
    )
    .unwrap();
    assert_eq!(
        paid.execute_bound_paid_opening_single(free, &claim, editions[1])
            .await,
        Err(AuthorError::Conflict)
    );
    let resumed = schedule
        .resume_paid_opening_claim(&claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.claim_epoch, claim.claim_epoch);
    assert_eq!(resumed.target_unix, target);
    assert_eq!(resumed.verified_chapters, 1);
    let second = paid
        .execute_bound_paid_opening_single(free, &resumed, editions[1])
        .await
        .unwrap();
    assert_eq!(
        paid.execute_bound_paid_opening_single(free, &resumed, editions[1])
            .await,
        Ok(second)
    );
    assert_ne!(first, second);
    assert!(schedule
        .resume_paid_opening_claim(&resumed)
        .await
        .unwrap()
        .is_none());
    let authorization = claim.policy_revision;
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT cap.remaining_openings,s.verified_chapters,s.closed_at IS NOT NULL,
                   (SELECT count(*) FROM book_paid_opening_transition_receipts
                    WHERE book_id={book} AND authorization_id={authorization}
                      AND free_version_id IN ({first},{second})),
                   (SELECT count(*) FROM chapter_publications
                    WHERE version_id IN ({first},{second}))
                 FROM book_paid_opening_execution_caps cap
                 JOIN book_paid_free_opening_slots s USING(book_id,policy_revision)
                 WHERE cap.book_id={book}"
            )
        ),
        "0|2|t|2|2"
    );
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_TWO_BOUND_EDITIONS_RESUME_AND_DEBIT_EXACTLY_TWICE_OK"
    )
    .unwrap();

    let empty = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:opening-empty-bound','ru','Empty opening','public',{owner},'basic') RETURNING id"
        ),
    );
    assert_eq!(
        schedule
            .save_paid_opening_book_settings(
                &digest,
                empty,
                (1, 0),
                PaidOpeningWrite::Override(cadence)
            )
            .await,
        Ok(1)
    );
    let empty_view = schedule
        .owned_paid_opening_settings(&digest, empty)
        .await
        .unwrap()
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, empty_view, target)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    let empty_claim = schedule
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(empty_claim.book_id, empty);
    assert_eq!(
        paid.resume_or_close_bound_paid_opening_one(free, &empty_claim)
            .await,
        Ok(BoundPaidOpeningStep::ClosedEmpty)
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT cap.remaining_openings,s.verified_chapters,s.closed_at IS NOT NULL
                 FROM book_paid_opening_execution_caps cap
                 JOIN book_paid_free_opening_slots s USING(book_id,policy_revision)
                 WHERE cap.book_id={empty}"
            )
        ),
        "2|0|t"
    );
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_DORMANT_STEP_RESUMES_OR_CLOSES_WITHOUT_PICKING_OK"
    )
    .unwrap();
}

async fn verify_pause_html(app: &Router, route: &str, session: &str, expected: bool) {
    let response = private_get(app, route, Some(session)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let html = html_body(response).await;
    assert_eq!(html.contains("id=\"paid-opening-draft-pause\""), expected);
    assert!(!html.contains("Synthetic private working draft"));
    if expected {
        assert!(html.contains("Глава №1:"));
        assert!(html.contains("Автооткрытие приостановлено"));
        assert!(html.contains("лимит открытия не расходуется"));
    }
}
