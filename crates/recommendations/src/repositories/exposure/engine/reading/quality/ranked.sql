SELECT p.book_id AS id,b.title,p.visible,p.active,p.guest_visible,p.ambiguous,
       p.previous_visible,p.updated_at
FROM public.flow_reading_period p
JOIN LATERAL (
    SELECT title FROM public.rec_public_books WHERE id=p.book_id OFFSET 0
) b ON true
WHERE p.days=$1 AND p.until_day=$2 AND p.visible>0 AND (p.visible,p.book_id)<($3,$4)
ORDER BY p.visible DESC,p.book_id DESC LIMIT 21
