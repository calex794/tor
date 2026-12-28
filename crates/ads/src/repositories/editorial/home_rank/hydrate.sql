WITH reader_topics AS MATERIALIZED (
    SELECT user_id,excluded_genres,excluded_tags,excluded_fandoms,excluded_owner_ids
    FROM rec_topic_preferences WHERE user_id=$1
),
visible AS NOT MATERIALIZED (
          SELECT b.id,b.title,b.created_at,source_book.owner_user_id,source_book.genres,source_book.tags,source_book.fandoms
          FROM rec_materializable_books b JOIN books source_book ON source_book.id=b.id
          WHERE ($1::bigint IS NULL OR EXISTS(SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id
              WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2 AND s.revoked_at IS NULL AND s.expires_at>now()))
            AND (b.access_level='basic'
              OR (b.access_level='adult' AND EXISTS(SELECT 1 FROM users u WHERE u.id=$1 AND u.account_state='active' AND (u.adult_enabled OR EXISTS(SELECT 1 FROM user_level_grants g WHERE g.user_id=u.id AND g.level='pro_adult' AND g.is_active))))
              OR (b.access_level='pro_adult' AND EXISTS(SELECT 1 FROM users u JOIN user_level_grants g ON g.user_id=u.id WHERE u.id=$1 AND u.account_state='active' AND g.level='pro_adult' AND g.is_active)))
            AND NOT EXISTS(SELECT 1 FROM reader_book_positions p WHERE p.user_id=$1 AND p.book_id=b.id)
            AND NOT EXISTS(SELECT 1 FROM reader_chapter_starts p WHERE p.user_id=$1 AND p.book_id=b.id)
            AND NOT EXISTS(SELECT 1 FROM reader_chapter_completions p WHERE p.user_id=$1 AND p.book_id=b.id)
            AND NOT EXISTS(SELECT 1 FROM rec_book_preferences p WHERE p.user_id=$1 AND p.book_id=b.id AND p.hidden AND p.expires_at>now())
            AND NOT EXISTS(SELECT 1 FROM reader_topics p WHERE p.user_id=$1
              AND (source_book.genres && p.excluded_genres OR source_book.tags && p.excluded_tags
                   OR source_book.fandoms && p.excluded_fandoms
                   OR source_book.owner_user_id=ANY(p.excluded_owner_ids)))
        )
SELECT b.id AS book_id,b.title,b.owner_user_id,c.campaign_id,c.revision,c.priority,
 c.daily_view_target,coalesce(c.pacing_eligible,false) AS pacing_eligible,
 floor(extract(epoch FROM now())/300)::bigint AS bucket,
 floor(extract(epoch FROM now()))::bigint AS now_epoch,
 (b.genres && $4::text[] OR b.tags && $5::text[] OR b.fandoms && $6::text[]) IS TRUE AS relevant,
 COALESCE(b.genres,ARRAY[]::text[]) AS score_genres,
 COALESCE(b.tags,ARRAY[]::text[]) AS score_tags,
 COALESCE(b.fandoms,ARRAY[]::text[]) AS score_fandoms
FROM (SELECT DISTINCT unnest($3::bigint[]) AS id) requested
CROSS JOIN LATERAL (
    SELECT v.* FROM visible v WHERE v.id=requested.id OFFSET 0
) b
LEFT JOIN LATERAL (
SELECT c.book_id,c.id AS campaign_id,
                      c.revision,c.priority,c.daily_view_target,
                      c.starts_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
                      AND c.updated_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
                        AS pacing_eligible
               FROM editorial_campaigns c
               WHERE c.slot='home_promo_strip' AND c.status='active'
                 AND c.starts_at<=now() AND c.ends_at>now()
               AND c.book_id=b.id
               ORDER BY c.priority DESC,c.id LIMIT 1
) c ON true
