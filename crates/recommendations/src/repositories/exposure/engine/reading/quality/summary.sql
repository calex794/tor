SELECT sum(visible)::bigint AS visible,sum(active)::bigint AS active,
       sum(ambiguous)::bigint AS ambiguous,
       sum(CASE WHEN guest THEN visible ELSE 0 END)::bigint AS guest_visible,
       max(updated_at) AS updated_at,
       (SELECT coalesce(sum(sessions-quality_processed+quality_gaps),0)::bigint
          FROM public.flow_reading_daily WHERE close_day>=$1 AND close_day<$2) AS unverified,
       EXISTS(SELECT 1 FROM public.flow_reading_refresh WHERE due_day<$2) AS pending
FROM public.flow_reading_duration
WHERE book_id=0 AND chapter_id=0 AND edition=0 AND grain=24
  AND hour_utc>=$1::bigint*24 AND hour_utc<$2::bigint*24
