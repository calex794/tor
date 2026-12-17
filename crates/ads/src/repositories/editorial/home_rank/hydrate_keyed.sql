-- Called only after authority.sql validated this REPEATABLE READ snapshot,
-- live session, tier, exact bounded exclusions and no topic/owner exclusions.
-- The catalogue view still independently certifies every requested book.
WITH requested AS MATERIALIZED (
    SELECT DISTINCT unnest($3::bigint[]) AS id
), live_campaigns AS MATERIALIZED (
    SELECT DISTINCT ON(c.book_id)
        c.book_id,c.id AS campaign_id,c.revision,c.priority,c.daily_view_target,
        c.starts_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
        AND c.updated_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
        AS pacing_eligible
    FROM editorial_campaigns c
    WHERE c.book_id=ANY($3::bigint[]) AND c.slot='home_promo_strip' AND c.status='active'
      AND c.starts_at<=now() AND c.ends_at>now()
    ORDER BY c.book_id,c.priority DESC,c.id
)
SELECT b.id AS book_id,b.title,b.owner_user_id,c.campaign_id,c.revision,c.priority,
 c.daily_view_target,coalesce(c.pacing_eligible,false) AS pacing_eligible,
 floor(extract(epoch FROM now())/300)::bigint AS bucket,
 floor(extract(epoch FROM now()))::bigint AS now_epoch,
 (b.genres && $4::text[] OR b.tags && $5::text[] OR b.fandoms && $6::text[]) IS TRUE AS relevant,
 COALESCE(b.genres,ARRAY[]::text[]) AS score_genres,
 COALESCE(b.tags,ARRAY[]::text[]) AS score_tags,
 COALESCE(b.fandoms,ARRAY[]::text[]) AS score_fandoms
FROM requested
CROSS JOIN LATERAL (
    SELECT b.id,b.title,source_book.owner_user_id,source_book.genres,source_book.tags,source_book.fandoms
    FROM rec_materializable_books b JOIN books source_book ON source_book.id=b.id
    WHERE b.id=requested.id AND (
        b.access_level='basic'
        OR (b.access_level='adult' AND $1::integer>=1)
        OR (b.access_level='pro_adult' AND $1::integer=2)
    )
    OFFSET 0
) b
LEFT JOIN live_campaigns c ON c.book_id=b.id
WHERE NOT EXISTS (
    SELECT 1 FROM unnest($2::bigint[]) hidden(id) WHERE hidden.id=requested.id
)
