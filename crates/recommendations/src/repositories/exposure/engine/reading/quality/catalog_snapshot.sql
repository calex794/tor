-- Single-statement snapshot. Reuse the exact B-owned catalogue count
-- (public BASIC), excluding explicitly non-general REC classifications.
-- Do not read all catalogue books, even when there are a million.
-- At most 4,097 keyed rows from each auxiliary table. Exceeding the
-- cap means unknown, not a sampled or extrapolated total.
WITH anchor AS MATERIALIZED (
    SELECT floor(extract(epoch FROM statement_timestamp())/86400)::bigint+1 AS until_day,
           floor(extract(epoch FROM statement_timestamp()))::bigint AS at
), classifications AS MATERIALIZED (
    SELECT book_id,audience FROM public.book_recommendation_audiences
    ORDER BY book_id LIMIT 4097
), excluded AS (
    SELECT count(*) AS scanned,
           count(*) FILTER (WHERE a.audience<>'general' AND
               (SELECT true FROM public.books b WHERE b.id=a.book_id
                  AND b.visibility='public' AND b.visibility_status='active'
                  AND b.access_level='basic' AND b.lifecycle_status<>'pending_deletion'
                  AND NOT b.admin_hold AND NOT b.is_deleted LIMIT 1) IS TRUE) AS n
    FROM classifications a
), scope AS (
    SELECT CASE WHEN e.scanned<=4096 AND s.visible_book_count>=e.n
                THEN s.visible_book_count-e.n END AS eligible_books
    FROM excluded e LEFT JOIN public.public_catalog_statistics s ON s.singleton
), period_rows AS MATERIALIZED (
    SELECT p.book_id,p.visible,p.previous_visible FROM public.flow_reading_period p
    WHERE p.days=$1 AND p.until_day=(SELECT until_day FROM anchor)
    ORDER BY p.book_id LIMIT 4097
), measured AS (
    SELECT count(*) AS scanned,
           count(*) FILTER (WHERE r.visible IS NOT NULL AND b.id IS NOT NULL) AS current_books,
           count(*) FILTER (WHERE r.visible IS NULL AND r.previous_visible IS NOT NULL
                             AND b.id IS NOT NULL) AS previous_only_books
    FROM period_rows r
    LEFT JOIN LATERAL (
        SELECT id FROM public.rec_public_books WHERE id=r.book_id OFFSET 0
    ) b ON true
), time_totals AS (
    SELECT sum(visible) FILTER (WHERE hour_utc>=(a.until_day-$1)*24)::bigint AS visible,
           sum(active) FILTER (WHERE hour_utc>=(a.until_day-$1)*24)::bigint AS active,
           sum(CASE WHEN guest THEN visible ELSE 0 END)
               FILTER (WHERE hour_utc>=(a.until_day-$1)*24)::bigint AS guest_visible,
           sum(ambiguous) FILTER (WHERE hour_utc>=(a.until_day-$1)*24)::bigint AS ambiguous,
           sum(visible) FILTER (WHERE hour_utc<(a.until_day-$1)*24)::bigint AS previous_visible
    FROM anchor a JOIN public.flow_reading_duration d
      ON d.book_id=0 AND d.chapter_id=0 AND d.edition=0 AND d.grain=24
     AND d.hour_utc>=(a.until_day-2*$1)*24 AND d.hour_utc<a.until_day*24
), values_to_store AS (
    SELECT a.until_day,a.at,s.eligible_books,
           CASE WHEN m.scanned<=4096 THEN m.current_books END AS current_books,
           CASE WHEN m.scanned<=4096 THEN m.previous_only_books END AS previous_only_books,
           CASE WHEN m.scanned<=4096 AND s.eligible_books>=m.current_books+m.previous_only_books
                THEN s.eligible_books-m.current_books-m.previous_only_books END AS unknown_books,
           t.*,
           (EXISTS(SELECT 1 FROM public.flow_reading_refresh WHERE due_day<a.until_day)
             OR EXISTS(SELECT 1 FROM public.flow_reading_sessions WHERE closed_at IS NOT NULL AND quality_pending))
               AS pending
    FROM anchor a CROSS JOIN scope s CROSS JOIN measured m CROSS JOIN time_totals t
)
INSERT INTO public.flow_reading_catalog_snapshot AS old
    (days,until_day,captured_at,eligible_books,current_books,previous_only_books,unknown_books,
     visible,active,guest_visible,ambiguous,previous_visible,pending)
SELECT $1,until_day,at,eligible_books,current_books,previous_only_books,unknown_books,
       visible,active,guest_visible,ambiguous,previous_visible,pending
FROM values_to_store
ON CONFLICT(days) DO UPDATE SET
    until_day=EXCLUDED.until_day,captured_at=EXCLUDED.captured_at,
    eligible_books=EXCLUDED.eligible_books,current_books=EXCLUDED.current_books,
    previous_only_books=EXCLUDED.previous_only_books,unknown_books=EXCLUDED.unknown_books,
    visible=EXCLUDED.visible,active=EXCLUDED.active,guest_visible=EXCLUDED.guest_visible,
    ambiguous=EXCLUDED.ambiguous,previous_visible=EXCLUDED.previous_visible,
    pending=EXCLUDED.pending
WHERE old.captured_at<=EXCLUDED.captured_at
