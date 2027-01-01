use sqlx::PgPool;

/// Open a book by recording independent registration approval in the test database.
pub(super) async fn approve_book(pool: &PgPool, book: i64) {
    let reviewer: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Independent test reviewer','$argon2id$test') RETURNING id",
    )
    .bind(format!("s058-slot-reviewer-{book}@tor-ci.example"))
    .fetch_one(pool)
    .await
    .unwrap();
    let result = sqlx::query(
        "WITH approval AS (
             INSERT INTO book_registration_decisions
                (book_id,reviewer_user_id,outcome,expected_visibility_revision,
                 resulting_visibility_revision)
             SELECT id,$2,'approved',visibility_status_revision,visibility_status_revision+1
             FROM books WHERE id=$1 AND visibility_status='pending_moderation'
             RETURNING id,book_id,resulting_visibility_revision
         )
         UPDATE books b SET visibility_status='active',
             visibility_status_revision=approval.resulting_visibility_revision,
             registration_approval_decision_id=approval.id
         FROM approval WHERE b.id=approval.book_id",
    )
    .bind(book)
    .bind(reviewer)
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(result.rows_affected(), 1);
    let status: String =
        sqlx::query_scalar("SELECT visibility || ':' || visibility_status FROM books WHERE id=$1")
            .bind(book)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(status, "public:active");
}
