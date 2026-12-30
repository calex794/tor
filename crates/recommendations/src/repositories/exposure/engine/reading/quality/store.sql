WITH input AS (
    SELECT * FROM unnest($1::bigint[], $2::bigint[], $3::bigint[], $4::bigint[],
                         $5::bigint[], $6::bigint[], $7::bigint[], $8::bigint[])
        AS t(hour_utc,book_id,chapter_id,edition,visible,active,ambiguous,ambiguous_active)
), delta AS (
    SELECT grain,(hour_utc/grain)*grain AS bucket,book_id,chapter_id,edition,
           sum(visible)::bigint AS visible,sum(active)::bigint AS active,
           sum(ambiguous)::bigint AS ambiguous,sum(ambiguous_active)::bigint AS ambiguous_active
    FROM input CROSS JOIN (VALUES (1::smallint),(24::smallint)) span(grain)
    GROUP BY grain,bucket,book_id,chapter_id,edition
), changes AS (
    INSERT INTO public.flow_reading_duration AS old
        (grain,hour_utc,book_id,chapter_id,edition,guest,visible,active,ambiguous,ambiguous_active,updated_at)
    SELECT grain,bucket,book_id,chapter_id,edition,$9,visible,active,ambiguous,ambiguous_active,$10
    FROM delta ORDER BY book_id,chapter_id,edition,grain,bucket
    ON CONFLICT (book_id,chapter_id,edition,grain,hour_utc,guest) DO UPDATE SET
        visible=old.visible+EXCLUDED.visible,active=old.active+EXCLUDED.active,
        ambiguous=old.ambiguous+EXCLUDED.ambiguous,
        ambiguous_active=old.ambiguous_active+EXCLUDED.ambiguous_active,
        updated_at=greatest(old.updated_at,EXCLUDED.updated_at)
    RETURNING book_id,chapter_id,grain
)
INSERT INTO public.flow_reading_refresh AS queued(book_id,due_day)
SELECT DISTINCT book_id,$10::bigint/86400 FROM changes
WHERE grain=24 AND book_id>0 AND chapter_id=0 ORDER BY book_id
ON CONFLICT(book_id) DO UPDATE SET due_day=EXCLUDED.due_day
WHERE queued.due_day>EXCLUDED.due_day
