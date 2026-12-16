//! DEAD-01A: read-only feasibility evidence; not a runtime retention API.
use super::Fixture;

const COHORT_SQL: &str = concat!(
    include_str!("completion_evidence.sql"),
    include_str!("cohort_experiment.sql")
);
const GRAPH_SQL: &str = concat!(
    include_str!("completion_evidence.sql"),
    include_str!("transition_experiment.sql")
);

async fn report(f: &Fixture, book: i64) -> Vec<(i32, i64, i64, i64)> {
    sqlx::query_as(COHORT_SQL)
        .bind(vec![book])
        .bind("2026-11-01")
        .bind("2026-12-15")
        .fetch_all(&f.app)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires migrated disposable PostgreSQL tor_ci"]
async fn dead_01a_retained_completion_cohorts_preserve_maturity_and_proof_gaps() {
    let f = Fixture::new().await;
    f.books(2).await;
    // The existing fixture runs as a SELECT-only app role, in a non-UTC timezone.
    // Each tuple is one distinct canonical chapter; the dates are fixed UTC.
    for (user, book, chapter, at, mode) in [
        (1, 1, 11, "'2026-11-01T12:00:00Z'", "free"),
        (1, 1, 12, "'2026-11-01T23:59:59Z'", "free"),
        (1, 1, 13, "'2026-11-02T00:00:00Z'", "free"),
        (1, 1, 14, "'2026-11-02T18:00:00Z'", "free"),
        (1, 1, 15, "'2026-11-08T12:00:00Z'", "paid"),
        (1, 1, 16, "'2026-12-01T12:00:00Z'", "free"),
        (2, 1, 21, "'2026-11-01T12:00:00Z'", "free"),
        (2, 1, 22, "'2026-11-03T12:00:00Z'", "free"),
        (3, 1, 31, "'2026-10-31T12:00:00Z'", "invalid"),
        (3, 1, 32, "'2026-11-01T12:00:00Z'", "paid"),
        (3, 1, 33, "'2026-11-08T12:00:00Z'", "mismatch"),
        (3, 1, 34, "'2026-12-01T12:00:00Z'", "missing"),
        (4, 1, 41, "'2026-10-31T12:00:00Z'", "free"),
        (4, 1, 42, "'2026-11-01T12:00:00Z'", "free"),
        (4, 1, 43, "'2026-11-08T12:00:00Z'", "free"),
        (5, 1, 51, "'2026-12-10T12:00:00Z'", "free"),
        (5, 1, 52, "'2026-12-11T12:00:00Z'", "free"),
        (5, 1, 53, "'2026-12-17T12:00:00Z'", "free"),
        (6, 1, 61, "'2026-11-02T12:00:00Z'", "invalid"),
        (7, 1, 71, "'2026-12-14T12:00:00Z'", "free"),
        (7, 1, 72, "'2026-12-15T00:00:00Z'", "free"),
        (2, 2, 81, "'2026-11-02T12:00:00Z'", "free"),
        (2, 2, 82, "'2026-11-08T12:00:00Z'", "free"),
    ] {
        f.completion(user, book, chapter, at, mode).await;
    }

    // Independent hand-calculated oracle:
    // D1: mature 1,2,3,5; returned 1,5. D7/D30: mature 1,2,3; returned 1.
    // User 4 first completed before the window, 6 has no verified fact,
    // 7 has no mature horizon. Missing/invalid evidence remains diagnostic,
    // not proof of non-return; no ratio is published for this experiment.
    let expected = vec![(1, 4, 2, 4), (7, 3, 1, 4), (30, 3, 1, 4)];
    assert_eq!(report(&f, 1).await, expected);
    assert_eq!(report(&f, 1).await, expected);
    assert_eq!(
        report(&f, 2).await,
        vec![(1, 1, 0, 0), (7, 1, 0, 0), (30, 1, 0, 0)]
    );
    assert!(report(&f, 999).await.is_empty());

    // Lost proof cannot be interpreted as a trustworthy zero-return rate.
    f.sql("DELETE FROM outbox_events WHERE aggregate_id=15")
        .await;
    assert_eq!(
        report(&f, 1).await,
        vec![(1, 4, 2, 5), (7, 3, 0, 5), (30, 3, 1, 5)]
    );
    // Current public eligibility must be enforced before returning any counts.
    f.sql("DELETE FROM reader_return_public_books WHERE id=1")
        .await;
    assert!(report(&f, 1).await.is_empty());
    f.finish().await;
}

async fn transitions(f: &Fixture) -> Vec<(i64, i64, i64, i64, i64)> {
    sqlx::query_as(GRAPH_SQL)
        .bind(vec![1_i64, 2, 3, 4])
        .bind("2026-11-01")
        .bind("2026-12-15")
        .fetch_all(&f.app)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires migrated disposable PostgreSQL tor_ci"]
async fn dead_01b_canonical_book_transitions_are_bounded_and_do_not_bridge_gaps() {
    let f = Fixture::new().await;
    f.books(4).await;
    for (user, book, chapter, at, mode) in [
        (1, 1, 101, "'2026-11-01T10:00:00Z'", "free"),
        (1, 2, 102, "'2026-11-01T10:30:00Z'", "free"),
        (1, 3, 103, "'2026-11-01T16:30:00Z'", "paid"),
        (1, 4, 104, "'2026-11-01T22:30:01Z'", "free"),
        (1, 1, 105, "'2026-11-02T10:00:00Z'", "free"),
        (2, 1, 201, "'2026-11-01T11:00:00Z'", "free"),
        (2, 2, 202, "'2026-11-01T11:31:00Z'", "free"),
        (2, 3, 203, "'2026-11-01T12:00:00Z'", "free"),
        (3, 1, 301, "'2026-11-02T10:00:00Z'", "free"),
        (3, 3, 303, "'2026-11-02T10:20:00Z'", "free"),
        (4, 1, 401, "'2026-11-02T11:00:00Z'", "free"),
        (4, 3, 403, "'2026-11-02T11:20:00Z'", "free"),
        (5, 1, 501, "'2026-11-03T10:00:00Z'", "free"),
        (5, 4, 504, "'2026-11-03T10:10:00Z'", "free"),
        (5, 2, 502, "'2026-11-03T10:20:00Z'", "free"),
        (6, 2, 602, "'2026-11-04T10:00:00Z'", "free"),
        (6, 1, 601, "'2026-11-04T10:20:00Z'", "free"),
        (7, 1, 701, "'2026-11-05T10:00:00Z'", "free"),
        (7, 2, 702, "'2026-11-05T10:00:00Z'", "free"),
        (7, 3, 703, "'2026-11-05T10:10:00Z'", "free"),
        (8, 1, 801, "'2026-10-31T23:59:59Z'", "free"),
        (8, 1, 811, "'2026-11-06T10:00:00Z'", "free"),
        (8, 2, 802, "'2026-11-06T10:10:00Z'", "free"),
        (9, 1, 901, "'2026-11-07T10:00:00Z'", "free"),
        (9, 4, 904, "'2026-11-07T10:05:00Z'", "mismatch"),
        (9, 2, 902, "'2026-11-07T10:10:00Z'", "free"),
        (10, 1, 1001, "'2026-12-14T23:55:00Z'", "free"),
        (10, 2, 1002, "'2026-12-15T00:00:00Z'", "free"),
    ] {
        f.completion(user, book, chapter, at, mode).await;
    }

    // Independent hand oracle: 1->2 = users 1 and 2 (700+210);
    // 1->3 = users 3 and 4 (700+700); 2->3 = users 1 and 2 (210+700).
    // Only observed ordered transitions are counted; this is not co-reading.
    let expected = vec![
        (1, 2, 2, 910, 650),
        (1, 3, 2, 1400, 1000),
        (2, 3, 2, 910, 1000),
    ];
    assert_eq!(transitions(&f).await, expected);
    // A hidden intermediate must not manufacture a new adjacent pair.
    f.sql("DELETE FROM reader_return_public_books WHERE id=4")
        .await;
    assert_eq!(transitions(&f).await, expected);
    // Missing proof disqualifies this synthetic account's transition chain.
    // Remaining single-account pairs are below the experimental support floor.
    f.sql("DELETE FROM outbox_events WHERE aggregate_id=202")
        .await;
    assert_eq!(transitions(&f).await, vec![(1, 3, 2, 1400, 1000)]);
    f.finish().await;
}
