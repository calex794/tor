-- Use the existing partial period rank index. The MATERIALIZED limit is
-- before qualification and live metadata joins; a sparse sample stays sparse.
WITH candidates AS MATERIALIZED (
    SELECT book_id,visible,active,guest_visible,until_day
    FROM public.flow_reading_period
    WHERE days=7 AND visible>0
      AND until_day=floor(extract(epoch FROM transaction_timestamp())/86400)::bigint+1
    ORDER BY visible DESC,book_id DESC LIMIT 50
)
SELECT c.book_id FROM candidates c
WHERE c.active-c.guest_visible>=60
  AND (SELECT true FROM public.rec_public_books b WHERE b.id=c.book_id LIMIT 1) IS TRUE
  AND NOT EXISTS (
      SELECT 1 FROM public.flow_reading_refresh q
      WHERE q.book_id=c.book_id AND q.due_day<c.until_day
  )
ORDER BY c.visible DESC,c.book_id DESC LIMIT 20
