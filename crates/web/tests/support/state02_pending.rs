//! Test-only verified pending-removal transition for existing disposable
//! MinIO transport fixtures. HTTP owner submission is covered separately.
pub(super) fn enter(pg: impl FnOnce(&str) -> String, book: i64) -> i64 {
    pg(&format!(
        "BEGIN;
         INSERT INTO book_ordinary_deletion_requests
             (book_id,request_revision,owner_user_id,previous_lifecycle_status,previous_visibility)
         SELECT id,lifecycle_revision+1,owner_user_id,lifecycle_status,visibility
         FROM books WHERE id={book} AND visibility='public'
           AND lifecycle_status IN ('in_progress','completed','abandoned','on_hiatus');
         UPDATE books SET lifecycle_status='pending_deletion',visibility='draft',
                lifecycle_revision=lifecycle_revision+1
         WHERE id={book} AND visibility='public'
         RETURNING lifecycle_revision;
         COMMIT;"
    ))
    .parse()
    .expect("exact pending revision")
}

pub(super) fn withdraw(pg: impl FnOnce(&str) -> String, book: i64, revision: i64) {
    let restored = pg(&format!(
        "BEGIN;
         INSERT INTO book_ordinary_deletion_cancellations
             (book_id,request_revision,owner_user_id,next_revision)
         SELECT book_id,request_revision,owner_user_id,request_revision+1
         FROM book_ordinary_deletion_requests
         WHERE book_id={book} AND request_revision={revision};
         UPDATE books b
         SET lifecycle_status=r.previous_lifecycle_status,visibility=r.previous_visibility,
             lifecycle_revision=r.request_revision+1
         FROM book_ordinary_deletion_requests r
         WHERE b.id={book} AND r.book_id=b.id AND r.request_revision={revision}
           AND b.lifecycle_status='pending_deletion' AND b.lifecycle_revision={revision}
         RETURNING b.lifecycle_revision;
         COMMIT;"
    ));
    assert_eq!(restored, (revision + 1).to_string());
}
