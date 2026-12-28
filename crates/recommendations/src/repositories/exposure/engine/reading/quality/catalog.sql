WITH page AS MATERIALIZED (
    SELECT id,title FROM public.rec_public_books WHERE id>$3 ORDER BY id LIMIT 21
)
SELECT b.id,b.title,p.visible,p.active,p.guest_visible,p.ambiguous,
       p.previous_visible,p.updated_at
FROM page b LEFT JOIN public.flow_reading_period p
    ON p.book_id=b.id AND p.days=$1 AND p.until_day=$2
ORDER BY b.id
