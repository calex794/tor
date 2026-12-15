//! DEAD-01A: read-only feasibility evidence; not a runtime retention API.
use super::Fixture;

const COHORT_SQL: &str = include_str!("cohort_experiment.sql");

async fn report(f: &Fixture, book: i64) -> Vec<(i32, i64, i64, i64)> {
    sqlx::query_as(COHORT_SQL)
        .bind(book)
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
