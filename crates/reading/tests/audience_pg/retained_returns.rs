//! Retained same-book completion cohorts on the installed current schema.
use super::*;
use tor_reading::repositories::audience::{CompletionCohortCounts, CompletionReturnReport};
use tor_reading::services::audience::AudienceError;

fn cohort(
    report: &CompletionReturnReport,
    book: i64,
    horizon: i32,
) -> Option<CompletionCohortCounts> {
    report
        .cohorts
        .iter()
        .find(|row| row.book_id == book && row.horizon == horizon)
        .unwrap()
        .counts
}

fn pairs(enrolled_pairs: i64, returned_pairs: i64) -> Option<CompletionCohortCounts> {
    Some(CompletionCohortCounts {
        enrolled_pairs,
        returned_pairs,
    })
}

#[tokio::test]
#[ignore = "requires migrated disposable PostgreSQL tor_ci"]
async fn flow_retained_returns_maturity_same_book_distinct_and_erasure() {
    let a = fixture().await;
    let b = fixture().await;
    let repo = PgAudience::new(a.pool.clone());
    let [first, second, third] = a.users;
    // Multiple chapters on an entrant or return day still count once.
    events(&a, first, (1, 2), 10 * 24, true).await;
    events(&a, first, (3, 5), 3 * 24, true).await;
    events(&a, second, (1, 1), 10 * 24, true).await;
    // Wrong day in the correct book, and correct day in another book.
    events(&a, second, (2, 2), 2 * 24, true).await;
    events(&b, second, (1, 1), 10 * 24, true).await;
    events(&b, second, (2, 2), 3 * 24, true).await;
    events(&a, third, (1, 1), 34 * 24, true).await;
    events(&a, third, (2, 3), 4 * 24, true).await;
    // A repeat chapter event does not become another return.
    events(&a, first, (3, 5), 3 * 24, true).await;
    // Starting a new chapter does not count as a completion.
    events(&a, second, (3, 3), 3 * 24, false).await;
    let report = repo
        .same_book_completion_returns(7, &[b.book, a.book, a.book, i64::MAX])
        .await
        .unwrap();
    assert_eq!(report.cohorts.len(), 6);
    assert_eq!(cohort(&report, a.book, 7), pairs(2, 1));
    assert_eq!(cohort(&report, a.book, 30), pairs(1, 1));
    assert_eq!(cohort(&report, b.book, 7), pairs(1, 1));
    assert_eq!(cohort(&report, b.book, 30), None);
    assert_eq!(cohort(&report, i64::MAX, 7), None);
    assert_eq!(
        repo.same_book_completion_returns(2, &[a.book]).await,
        Err(AudienceError::Invalid)
    );
    assert_eq!(
        repo.same_book_completion_returns(7, &[a.book; 51]).await,
        Err(AudienceError::Invalid)
    );
    // A first completion outside the cohort must not become a fresh entrant.
    events(&a, third, (4, 4), 10 * 24, true).await;
    let history = repo
        .same_book_completion_returns(7, &[a.book])
        .await
        .unwrap();
    assert_eq!(cohort(&history, a.book, 7), pairs(2, 1));
    // An unmatched retained proof fails the affected book closed, not to zero.
    sqlx::query(
        "UPDATE outbox_events e SET payload=jsonb_set(payload,'{authority}','\"ClientClaim\"')
         FROM reader_chapter_completions c JOIN chapters ch ON ch.id=c.chapter_id
         WHERE e.id=c.source_event_id AND c.book_id=$1 AND ch.chapter_no=2",
    )
    .bind(b.book)
    .execute(&b.pool)
    .await
    .unwrap();
    let incomplete = repo
        .same_book_completion_returns(7, &[a.book, b.book])
        .await
        .unwrap();
    assert_eq!(cohort(&incomplete, a.book, 7), pairs(2, 1));
    assert_eq!(cohort(&incomplete, b.book, 7), None);
    // Erasure changes the retained cohort; no independent identity store.
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(first)
        .execute(&a.pool)
        .await
        .unwrap();
    let erased = repo
        .same_book_completion_returns(7, &[a.book])
        .await
        .unwrap();
    assert_eq!(cohort(&erased, a.book, 7), pairs(1, 0));
    for f in [a, b] {
        sqlx::query("DELETE FROM users WHERE id=ANY($1)")
            .bind(f.users.to_vec())
            .execute(&f.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM outbox_events WHERE payload->>'book_id'=$1")
            .bind(f.book.to_string())
            .execute(&f.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM books WHERE id=$1")
            .bind(f.book)
            .execute(&f.pool)
            .await
            .unwrap();
        f.pool.close().await;
    }
}
