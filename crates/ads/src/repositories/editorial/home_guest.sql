-- Neutral guest only: raw ordered index prefixes must commit to their LIMIT
-- before any live discovery joins. The B-owned view remains the authority.
-- A full prefix with too few eligible rows explicitly refuses the fast path.
WITH live_campaigns AS MATERIALIZED (
    SELECT DISTINCT ON(c.book_id) c.book_id,c.id AS campaign_id,
           c.revision,c.priority,c.daily_view_target,
           c.starts_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
           AND c.updated_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
             AS pacing_eligible
    FROM editorial_campaigns c
    WHERE c.slot='home_promo_strip' AND c.status='active'
      AND c.starts_at<=now() AND c.ends_at>now()
    ORDER BY c.book_id,c.priority DESC,c.id
), active AS MATERIALIZED (
    SELECT c.*
    FROM live_campaigns c
    CROSS JOIN LATERAL (
        SELECT v.id FROM rec_materializable_books v
        WHERE v.id=c.book_id AND v.access_level='basic' OFFSET 0
    ) visible
    WHERE NOT (c.book_id=ANY($1::bigint[]))
), ranked AS (
    SELECT active.*,row_number() OVER(ORDER BY campaign_id)-1 AS position,
           count(*) OVER() AS pool_size
    FROM active
), editorial_pool AS MATERIALIZED (
    SELECT book_id AS id FROM ranked
    ORDER BY mod(position+pool_size-mod(
        floor(extract(epoch FROM now())/300)::bigint*$2::bigint,pool_size),pool_size),
        campaign_id
    LIMIT $2
), budget AS (
    SELECT $3::bigint-count(*) AS slots FROM editorial_pool
), bounds AS (
    SELECT
        (SELECT id FROM books WHERE id>0 AND visibility='public'
           AND visibility_status='active' AND NOT admin_hold AND NOT is_deleted
           ORDER BY id LIMIT 1) AS lo,
        (SELECT id FROM books WHERE id>0 AND visibility='public'
           AND visibility_status='active' AND NOT admin_hold AND NOT is_deleted
           ORDER BY id DESC LIMIT 1) AS hi
), pivot AS (
    SELECT lo+mod(floor(extract(epoch FROM now())/300)*$4::bigint,
                  hi::numeric-lo+1)::bigint AS id
    FROM bounds WHERE lo IS NOT NULL AND hi>=lo
), raw_recent AS MATERIALIZED (
    SELECT id,created_at FROM books
    WHERE id>0 AND visibility='public' AND visibility_status='active'
      AND lifecycle_status<>'pending_deletion'
      AND NOT admin_hold AND NOT is_deleted AND access_level='basic'
    ORDER BY created_at DESC,id DESC LIMIT 1024
), recent AS MATERIALIZED (
    SELECT r.id FROM raw_recent r
    CROSS JOIN LATERAL (
        SELECT v.id FROM rec_materializable_books v
        WHERE v.id=r.id AND v.access_level='basic' OFFSET 0
    ) visible
    WHERE NOT (r.id=ANY($1::bigint[]))
      AND NOT EXISTS(SELECT 1 FROM active a WHERE a.book_id=r.id)
    ORDER BY r.created_at DESC,r.id DESC
    LIMIT (SELECT slots/4 FROM budget)
), raw_after AS MATERIALIZED (
    SELECT id FROM books
    WHERE id>0 AND id>=(SELECT id FROM pivot)
      AND visibility='public' AND visibility_status='active'
      AND lifecycle_status<>'pending_deletion'
      AND NOT admin_hold AND NOT is_deleted AND access_level='basic'
    ORDER BY id LIMIT 1024
), after_pivot AS MATERIALIZED (
    SELECT r.id FROM raw_after r
    CROSS JOIN LATERAL (
        SELECT v.id FROM rec_materializable_books v
        WHERE v.id=r.id AND v.access_level='basic' OFFSET 0
    ) visible
    WHERE NOT (r.id=ANY($1::bigint[]))
      AND NOT EXISTS(SELECT 1 FROM active a WHERE a.book_id=r.id)
      AND NOT EXISTS(SELECT 1 FROM recent n WHERE n.id=r.id)
    ORDER BY r.id
    LIMIT (SELECT slots-(SELECT count(*) FROM recent) FROM budget)
), remainder AS (
    SELECT slots-(SELECT count(*) FROM recent)-
                 (SELECT count(*) FROM after_pivot) AS wanted FROM budget
), raw_before AS MATERIALIZED (
    SELECT id FROM books
    WHERE id>0 AND id<(SELECT id FROM pivot)
      AND (SELECT wanted FROM remainder)>0
      AND visibility='public' AND visibility_status='active'
      AND lifecycle_status<>'pending_deletion'
      AND NOT admin_hold AND NOT is_deleted AND access_level='basic'
    ORDER BY id LIMIT 1024
), before_pivot AS MATERIALIZED (
    SELECT r.id FROM raw_before r
    CROSS JOIN LATERAL (
        SELECT v.id FROM rec_materializable_books v
        WHERE v.id=r.id AND v.access_level='basic' OFFSET 0
    ) visible
    WHERE NOT (r.id=ANY($1::bigint[]))
      AND NOT EXISTS(SELECT 1 FROM active a WHERE a.book_id=r.id)
      AND NOT EXISTS(SELECT 1 FROM recent n WHERE n.id=r.id)
    ORDER BY r.id
    LIMIT (SELECT wanted FROM remainder)
), scope_check AS (
    SELECT
      ((SELECT count(*) FROM raw_recent)<1024 OR
       (SELECT count(*) FROM recent)>=(SELECT slots/4 FROM budget))
      AND ((SELECT count(*) FROM raw_after)<1024 OR
       (SELECT count(*) FROM after_pivot)>=(SELECT slots-(SELECT count(*) FROM recent) FROM budget))
      AND ((SELECT count(*) FROM raw_before)<1024 OR
       (SELECT count(*) FROM before_pivot)>=(SELECT wanted FROM remainder))
      AS complete
), selected AS (
    SELECT id FROM editorial_pool UNION ALL
    SELECT id FROM recent UNION ALL
    SELECT id FROM after_pivot UNION ALL
    SELECT id FROM before_pivot
)
SELECT b.id AS book_id,b.title,b.owner_user_id,c.campaign_id,c.revision,c.priority,
       c.daily_view_target,coalesce(c.pacing_eligible,false) AS pacing_eligible,
       floor(extract(epoch FROM now())/300)::bigint AS bucket,
       floor(extract(epoch FROM now()))::bigint AS now_epoch,
       false AS relevant,
       coalesce(b.genres,ARRAY[]::text[]) AS score_genres,
       coalesce(b.tags,ARRAY[]::text[]) AS score_tags,
       coalesce(b.fandoms,ARRAY[]::text[]) AS score_fandoms,
       proof.complete AS scope_complete
FROM selected s
CROSS JOIN LATERAL (
    SELECT id,title,owner_user_id,genres,tags,fandoms
    FROM books WHERE id=s.id OFFSET 0
) b
LEFT JOIN active c ON c.book_id=b.id
CROSS JOIN scope_check proof
