-- #2172 / STATE-01. Run with psql -X -v ON_ERROR_STOP=1 -f tools/book_state_audit.sql
-- against the target database before deciding on legacy status mappings.
-- Aggregate output only. No fallback or automatic correction of conflicts.
BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY;
SET LOCAL lock_timeout = '2s';
SET LOCAL statement_timeout = '30s';

SELECT a.attrelid::regclass AS relation, attname, format_type(atttypid, atttypmod) AS data_type,
       attnotnull, pg_get_expr(d.adbin, d.adrelid) AS default_expression
FROM pg_attribute a
LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
WHERE a.attrelid IN ('books'::regclass, 'book_ordinary_deletion_requests'::regclass)
  AND a.attname IN ('project_status', 'lifecycle_status', 'previous_lifecycle_status')
  AND NOT a.attisdropped
ORDER BY attname;

SELECT conname, convalidated, pg_get_constraintdef(oid) AS definition
FROM pg_constraint
WHERE conrelid = 'books'::regclass AND contype = 'c'
ORDER BY conname;

SELECT tgname, tgenabled, pg_get_triggerdef(oid) AS definition
FROM pg_trigger
WHERE tgrelid = 'books'::regclass AND NOT tgisinternal
ORDER BY tgname;

-- Keep deletion states separate even when their previous status agrees.
WITH pairs AS (
    SELECT project_status, lifecycle_status,
           is_deleted, admin_hold, count(*) AS books
    FROM books
    GROUP BY project_status, lifecycle_status,
             is_deleted, admin_hold
)
SELECT quote_nullable(project_status) AS project, lifecycle_status,
       is_deleted, admin_hold,
       CASE
         WHEN lifecycle_status IN ('pending_deletion', 'ordinary_deleted')
           OR is_deleted THEN 'preserve_deletion'
         WHEN project_status IS NULL OR project_status IN ('', 'planned')
           THEN 'legacy_review'
         WHEN (project_status, lifecycle_status) IN (
             ('ongoing', 'in_progress'), ('completed', 'completed'),
             ('paused', 'on_hiatus'), ('abandoned', 'abandoned')
         ) THEN 'aligned'
         ELSE 'pair_review'
       END AS disposition,
       books, sum(books) OVER () AS total_books
FROM pairs
ORDER BY disposition, project, lifecycle_status,
         is_deleted, admin_hold;
-- Count requests separately so repeated submissions cannot multiply the book totals.
-- A pending request can coexist with a normal lifecycle status (see #632).
SELECT r.previous_lifecycle_status, r.previous_visibility, b.lifecycle_status,
       coalesce(d.decision, 'pending') AS outcome,
       count(*) AS requests, count(DISTINCT r.book_id) AS distinct_books
FROM book_ordinary_deletion_requests r
LEFT JOIN book_ordinary_deletion_decisions d USING (book_id, request_revision)
LEFT JOIN books b ON b.id = r.book_id
GROUP BY r.previous_lifecycle_status, r.previous_visibility, b.lifecycle_status, d.decision
ORDER BY outcome, r.previous_lifecycle_status, r.previous_visibility, b.lifecycle_status;
ROLLBACK;
