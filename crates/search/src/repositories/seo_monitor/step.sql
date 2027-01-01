-- Keyset bounds apply BEFORE publication, source and proof checks. Only
-- reviewed F fragments are substituted. Each step uses one statement snapshot.
WITH chapters_page AS MATERIALIZED (
    SELECT c.id, c.book_id, c.chapter_no, c.visibility, c.access_level,
           c.price_amount, c.admin_hold, c.is_deleted, c.reader_released_at
    FROM chapters c WHERE c.id > $1 AND c.id <= $2 ORDER BY c.id LIMIT 256
), books_page AS MATERIALIZED (
    SELECT id FROM books WHERE id > $3 AND id <= $4 ORDER BY id LIMIT 32
), book_counts AS (
    SELECT count(*) AS total,
           count(*) FILTER (WHERE EXISTS (SELECT 1 {books} AND b.id=k.id OFFSET 0)) AS candidates
    FROM books_page k
), published AS MATERIALIZED (
    SELECT c.id, ({free}) AS is_free,
           auth_read_guest_extent(b.guest_read_mode,b.guest_open_through_chapter_no,
               b.guest_preview_percent,b.guest_policy_revision,c.chapter_no)='full' AS full_access
    FROM chapters_page c
    JOIN books b ON b.id=c.book_id
    JOIN chapter_publications p ON p.chapter_id=c.id
    WHERE b.visibility='public' AND b.visibility_status='active'
      AND NOT b.admin_hold AND NOT b.is_deleted AND b.access_level='basic'
      AND b.lifecycle_status NOT IN ('ordinary_deleted','pending_deletion')
      AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
      AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
), counts AS (
    SELECT count(*) AS total, count(*) FILTER (WHERE k.is_free) AS free,
           count(*) FILTER (WHERE k.is_free AND k.full_access) AS guest_full,
           count(*) FILTER (WHERE EXISTS (SELECT 1 {eligible} AND c.id=k.id OFFSET 0)) AS eligible,
           count(*) FILTER (WHERE EXISTS (SELECT 1 {verified} AND c.id=k.id OFFSET 0)) AS verified
    FROM published k
)
UPDATE seo_monitor m SET
    observed_at=clock_timestamp(),
    chapter_cursor=COALESCE((SELECT max(id) FROM chapters_page),$2),
    book_cursor=COALESCE((SELECT max(id) FROM books_page),$4),
    books=m.books+b.total, book_candidates=m.book_candidates+b.candidates,
    published=m.published+c.total, free=m.free+c.free,
    guest_full=m.guest_full+c.guest_full, eligible=m.eligible+c.eligible,
    verified=m.verified+c.verified
FROM counts c, book_counts b WHERE m.slot=0
RETURNING m.chapter_cursor=m.chapter_end AND m.book_cursor=m.book_end
