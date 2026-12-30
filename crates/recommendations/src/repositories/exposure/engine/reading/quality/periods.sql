-- One queue lock per book. A racing writer either precedes this snapshot
-- or rearms the key after this commit. No scan/sort of the whole catalogue.
WITH daily AS MATERIALIZED (
    SELECT book_id,hour_utc/24 AS day,visible,active,guest,ambiguous
    FROM public.flow_reading_duration
    WHERE book_id=ANY($1::bigint[]) AND chapter_id=0 AND edition=0 AND grain=24
      AND hour_utc>=($2::bigint-179)*24 AND hour_utc<($2+1)*24
), spans AS MATERIALIZED (
    SELECT b.book_id,p.days,$2::bigint-p.days+1 AS first_day
    FROM unnest($1::bigint[]) AS b(book_id)
    CROSS JOIN (VALUES (1::smallint),(7::smallint),(30::smallint),(90::smallint)) p(days)
), sums AS MATERIALIZED (
    SELECT s.book_id,s.days,
        sum(d.visible) FILTER (WHERE d.day>=s.first_day)::bigint AS visible,
        sum(d.active) FILTER (WHERE d.day>=s.first_day)::bigint AS active,
        sum(CASE WHEN d.guest THEN d.visible ELSE 0 END)
            FILTER (WHERE d.day>=s.first_day)::bigint AS guest_visible,
        sum(d.ambiguous) FILTER (WHERE d.day>=s.first_day)::bigint AS ambiguous,
        sum(d.visible) FILTER (WHERE d.day<s.first_day)::bigint AS previous_visible
    FROM spans s LEFT JOIN daily d ON d.book_id=s.book_id AND d.day>=s.first_day-s.days
    GROUP BY s.book_id,s.days
), upserted AS (
    INSERT INTO public.flow_reading_period
        (days,book_id,until_day,visible,active,guest_visible,ambiguous,previous_visible,updated_at)
    SELECT days,book_id,$2+1,visible,active,guest_visible,ambiguous,previous_visible,$3
    FROM sums WHERE visible IS NOT NULL OR previous_visible IS NOT NULL ORDER BY days,book_id
    ON CONFLICT(days,book_id) DO UPDATE SET
        until_day=EXCLUDED.until_day,visible=EXCLUDED.visible,active=EXCLUDED.active,
        guest_visible=EXCLUDED.guest_visible,ambiguous=EXCLUDED.ambiguous,
        previous_visible=EXCLUDED.previous_visible,updated_at=EXCLUDED.updated_at
), removed AS (
    DELETE FROM public.flow_reading_period p USING sums s
    WHERE p.book_id=s.book_id AND p.days=s.days AND s.visible IS NULL AND s.previous_visible IS NULL
), scheduled AS (
    UPDATE public.flow_reading_refresh q SET due_day=$2+1
    WHERE q.book_id=ANY($1::bigint[]) AND EXISTS (
        SELECT 1 FROM sums s WHERE s.book_id=q.book_id AND (s.visible IS NOT NULL OR s.previous_visible IS NOT NULL))
)
DELETE FROM public.flow_reading_refresh q WHERE q.book_id=ANY($1::bigint[])
    AND NOT EXISTS (SELECT 1 FROM sums s WHERE s.book_id=q.book_id AND (s.visible IS NOT NULL OR s.previous_visible IS NOT NULL))
