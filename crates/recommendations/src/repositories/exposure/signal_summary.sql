-- Exact global closed-window FLOW signal evidence.
-- Keep unobserved eligible books/genres in the denominators without
-- materializing title/tag/detail rows for all of them.
WITH bounds AS (
 SELECT date_trunc('hour',(now()-interval '15 minutes') AT TIME ZONE 'UTC')
        AT TIME ZONE 'UTC' AS until
), catalogue_groups AS MATERIALIZED (
 SELECT genres,count(*) AS books FROM rec_materializable_books GROUP BY genres
), catalogue AS (
 SELECT coalesce(sum(books),0)::bigint AS books FROM catalogue_groups
), observed AS MATERIALIZED (
 SELECT h.book_id,
  coalesce(sum(h.opportunities) FILTER(WHERE h.bucket>=a.until-make_interval(hours=>$1*24)),0)::bigint AS opportunities,
  coalesce(sum(h.rendered) FILTER(WHERE h.bucket>=a.until-make_interval(hours=>$1*24)),0)::bigint AS rendered,
  coalesce(sum(h.views) FILTER(WHERE h.bucket>=a.until-make_interval(hours=>$1*24)),0)::bigint AS views,
  coalesce(sum(h.clicks) FILTER(WHERE h.bucket>=a.until-make_interval(hours=>$1*24)),0)::bigint AS clicks,
  coalesce(sum(h.expired_unobserved) FILTER(WHERE h.bucket>=a.until-make_interval(hours=>$1*24)),0)::bigint AS expired_unobserved,
  coalesce(sum(h.replayed) FILTER(WHERE h.bucket>=a.until-make_interval(hours=>$1*24)),0)::bigint AS replayed,
  coalesce(sum(h.opportunities) FILTER(WHERE h.bucket<a.until-make_interval(hours=>$1*24)),0)::bigint AS previous_opportunities,
  coalesce(sum(h.rendered) FILTER(WHERE h.bucket<a.until-make_interval(hours=>$1*24)),0)::bigint AS previous_rendered,
  coalesce(sum(h.views) FILTER(WHERE h.bucket<a.until-make_interval(hours=>$1*24)),0)::bigint AS previous_views,
  coalesce(sum(h.clicks) FILTER(WHERE h.bucket<a.until-make_interval(hours=>$1*24)),0)::bigint AS previous_clicks,
  coalesce(sum(h.expired_unobserved) FILTER(WHERE h.bucket<a.until-make_interval(hours=>$1*24)),0)::bigint AS previous_expired_unobserved,
  coalesce(sum(h.replayed) FILTER(WHERE h.bucket<a.until-make_interval(hours=>$1*24)),0)::bigint AS previous_replayed
 FROM flow_observation_hourly h CROSS JOIN bounds a
 WHERE h.bucket>=a.until-make_interval(hours=>$1*48) AND h.bucket<a.until
 GROUP BY h.book_id
), live_observed AS MATERIALIZED (
 SELECT b.genres,o.* FROM observed o JOIN rec_materializable_books b ON b.id=o.book_id
), classified AS (
 SELECT *,CASE WHEN rendered<20 OR opportunities=0
   OR rendered::numeric*100<opportunities::numeric*80 THEN 'unknown'
   WHEN views<5 THEN 'low' ELSE 'observed' END AS class
 FROM live_observed
), totals AS (
 SELECT
  coalesce(sum(opportunities),0)::bigint AS opportunities,
  coalesce(sum(rendered),0)::bigint AS rendered,
  coalesce(sum(views),0)::bigint AS views,
  coalesce(sum(clicks),0)::bigint AS clicks,
  coalesce(sum(expired_unobserved),0)::bigint AS expired_unobserved,
  coalesce(sum(replayed),0)::bigint AS replayed,
  coalesce(sum(previous_opportunities),0)::bigint AS previous_opportunities,
  coalesce(sum(previous_rendered),0)::bigint AS previous_rendered,
  coalesce(sum(previous_views),0)::bigint AS previous_views,
  coalesce(sum(previous_clicks),0)::bigint AS previous_clicks,
  coalesce(sum(previous_expired_unobserved),0)::bigint AS previous_expired_unobserved,
  coalesce(sum(previous_replayed),0)::bigint AS previous_replayed,
  count(*) FILTER(WHERE class='low') AS low_books,
  count(*) FILTER(WHERE class<>'unknown') AS known_books
 FROM classified
), genre_labels AS (
 SELECT DISTINCT v AS label FROM catalogue_groups g
 CROSS JOIN LATERAL unnest(g.genres) v WHERE btrim(v)<>''
), genre_counts AS (
 SELECT g.label,sum(b.opportunities) AS opportunities,
        sum(b.rendered) AS rendered,sum(b.views) AS views
 FROM live_observed b CROSS JOIN LATERAL (
   SELECT DISTINCT v AS label FROM unnest(b.genres) v WHERE btrim(v)<>''
 ) g GROUP BY g.label
), genre_classes AS (
 SELECT l.label,CASE WHEN coalesce(c.rendered,0)<20 OR coalesce(c.opportunities,0)=0
   OR c.rendered*100<c.opportunities*80 THEN 'unknown'
   WHEN c.views<5 THEN 'low' ELSE 'observed' END AS class
 FROM genre_labels l LEFT JOIN genre_counts c ON c.label=l.label
), genre_summary AS (
 SELECT count(*) AS genres,count(*) FILTER(WHERE class='low') AS low,
  count(*) FILTER(WHERE class='unknown') AS unknown,
  ARRAY(SELECT label FROM genre_classes WHERE class='low'
        ORDER BY label COLLATE "C" LIMIT 20) AS low_labels
 FROM genre_classes
)
SELECT extract(epoch FROM a.until)::bigint AS until_epoch,c.books,t.*,
 c.books-t.known_books AS unknown_books,g.*
FROM bounds a CROSS JOIN catalogue c CROSS JOIN totals t CROSS JOIN genre_summary g
