-- The runner exports the static fixture oracle before the server starts.
-- Array index = book id - 1; -1 is unavailable, 0 is organic, positive
-- values are exact winning live campaign receipts. No sampled candidate
-- pool or allocator result is consulted.
WITH winners AS (
 SELECT DISTINCT ON(c.book_id) c.book_id,c.id
 FROM editorial_campaigns c
 WHERE c.slot='home_promo_strip' AND c.status='active'
   AND c.starts_at<=now() AND c.ends_at>now()
 ORDER BY c.book_id,c.priority DESC,c.id
)
SELECT json_agg(CASE WHEN b.id IS NULL THEN -1 ELSE coalesce(w.id,0) END ORDER BY n)
FROM generate_series(1,100000) n
LEFT JOIN rec_materializable_books b ON b.id=n AND b.access_level='basic'
LEFT JOIN winners w ON w.book_id=n;
