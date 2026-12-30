-- The parent transaction already established the live participant scope.
-- Never project a draft, held chapter or private text.
WITH page AS MATERIALIZED (
    SELECT c.chapter_no::bigint AS id,c.title,c.id AS chapter_id
    FROM public.chapters c
    WHERE c.book_id=$3 AND c.chapter_no>$4::bigint AND c.visibility='public'
      AND NOT c.admin_hold AND NOT c.is_deleted
      AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
      AND EXISTS(SELECT 1 FROM public.chapter_publications cp WHERE cp.chapter_id=c.id)
    ORDER BY c.chapter_no LIMIT 21
)
SELECT c.id,c.title,t.* FROM page c CROSS JOIN LATERAL (
    SELECT sum(visible) FILTER (WHERE hour_utc>=($2::bigint-$1::bigint)*24)::bigint AS visible,
           sum(active) FILTER (WHERE hour_utc>=($2-$1)*24)::bigint AS active,
           sum(CASE WHEN guest THEN visible ELSE 0 END) FILTER (WHERE hour_utc>=($2-$1)*24)::bigint AS guest_visible,
           sum(ambiguous) FILTER (WHERE hour_utc>=($2-$1)*24)::bigint AS ambiguous,
           sum(visible) FILTER (WHERE hour_utc<($2-$1)*24)::bigint AS previous_visible,
           max(updated_at) FILTER (WHERE hour_utc>=($2-$1)*24) AS updated_at
    FROM public.flow_reading_duration d
    WHERE book_id=$3 AND chapter_id=c.chapter_id AND edition=0 AND grain=24
      AND hour_utc>=($2-2*$1)*24 AND hour_utc<$2*24
) t ORDER BY c.id
