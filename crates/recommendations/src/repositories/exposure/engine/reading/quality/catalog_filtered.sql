-- Fixed indexed metadata and period reads only; no raw telemetry.
-- Preserve unknown and previous-only rows instead of inventing a zero.
SELECT b.id,b.title,p.visible,p.active,p.guest_visible,p.ambiguous,
       p.previous_visible,p.updated_at
FROM public.rec_public_books b
LEFT JOIN public.flow_reading_period p
    ON p.book_id=b.id AND p.days=$1 AND p.until_day=$2
WHERE b.id>$3
  AND ($4::bigint IS NULL OR b.id=$4)
  AND ($5::bigint IS NULL OR EXISTS (
      SELECT 1 FROM public.books owner_book WHERE owner_book.id=b.id
        AND owner_book.owner_user_id=$5))
  AND ($6::text IS NULL OR
       (to_tsvector('simple'::regconfig,translate(lower(normalize(b.title,NFKC)),'ё','е')) ||
        to_tsvector('simple'::regconfig,translate(lower(normalize(b.author_name,NFKC)),'ё','е')))
        @@ plainto_tsquery('simple'::regconfig,translate(lower(normalize($6::text,NFKC)),'ё','е')))
  AND ($7::text IS NULL OR b.genres @> ARRAY[$7::text])
  AND ($8::text IS NULL OR b.tags @> ARRAY[$8::text])
  AND CASE $9::smallint
        WHEN 0 THEN true
        WHEN 1 THEN p.visible IS NOT NULL
        WHEN 2 THEN p.visible IS NULL AND p.previous_visible IS NOT NULL
        WHEN 3 THEN p.visible IS NULL AND p.previous_visible IS NULL
        ELSE false
      END
ORDER BY b.id LIMIT 21
