-- The accepted partial rank index supports both directions.
SELECT p.book_id AS id,b.title,p.visible,p.active,p.guest_visible,p.ambiguous,
       p.previous_visible,p.updated_at
FROM public.flow_reading_period p
JOIN LATERAL (
    SELECT id,title,author_name,genres,tags FROM public.rec_public_books
    WHERE id=p.book_id OFFSET 0
) b ON true
WHERE p.days=$1 AND p.until_day=$2 AND p.visible>0
  AND (p.visible,p.book_id)<($3,$4)
  AND ($5::bigint IS NULL OR b.id=$5)
  AND ($6::bigint IS NULL OR EXISTS (
      SELECT 1 FROM public.books owner_book WHERE owner_book.id=b.id
        AND owner_book.owner_user_id=$6))
  AND ($7::text IS NULL OR
       (to_tsvector('simple'::regconfig,translate(lower(normalize(b.title,NFKC)),'ё','е')) ||
        to_tsvector('simple'::regconfig,translate(lower(normalize(b.author_name,NFKC)),'ё','е')))
        @@ plainto_tsquery('simple'::regconfig,translate(lower(normalize($7::text,NFKC)),'ё','е')))
  AND ($8::text IS NULL OR b.genres @> ARRAY[$8::text])
  AND ($9::text IS NULL OR b.tags @> ARRAY[$9::text])
ORDER BY p.visible DESC,p.book_id DESC LIMIT 21
