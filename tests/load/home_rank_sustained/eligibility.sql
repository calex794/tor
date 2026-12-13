-- Sorted compact (book ID, winning campaign ID) pairs, covering the whole
-- eligible catalogue, not only the dense 100k subset. No final pool/allocator
-- output is consulted. Absence means ineligible; campaign 0 means organic.
WITH winners AS (
 SELECT DISTINCT ON(c.book_id) c.book_id,c.id
 FROM editorial_campaigns c
 WHERE c.slot='home_promo_strip' AND c.status='active'
   AND c.starts_at<=now() AND c.ends_at>now()
 ORDER BY c.book_id,c.priority DESC,c.id
)
SELECT json_agg(json_build_array(b.id,coalesce(w.id,0)) ORDER BY b.id)
FROM rec_materializable_books b
LEFT JOIN winners w ON w.book_id=b.id
WHERE b.access_level='basic';
