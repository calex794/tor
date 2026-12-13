
             live_campaigns AS MATERIALIZED (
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
               SELECT c.book_id,b.title,b.owner_user_id,c.campaign_id,c.revision,c.priority,
                      c.daily_view_target,c.pacing_eligible
               FROM live_campaigns c
               JOIN LATERAL (
                 SELECT b.title,b.owner_user_id FROM visible b
                 WHERE b.id=c.book_id OFFSET 0
               ) b ON true
             ), ranked AS (
               SELECT active.*,row_number() OVER(ORDER BY campaign_id)-1 AS position,
                      count(*) OVER() AS pool_size
               FROM active
             ), editorial_pool AS (
               SELECT book_id,title,owner_user_id,campaign_id,revision,priority,
                      daily_view_target,pacing_eligible
               FROM ranked
               ORDER BY mod(position+pool_size-mod(
                 floor(extract(epoch FROM now())/300)::bigint*$3::bigint,pool_size),pool_size),
                 campaign_id
               LIMIT $3
             ), budget AS (
               SELECT $4::bigint-count(*) AS slots FROM editorial_pool
             ), recent AS MATERIALIZED (
               SELECT b.id,b.title,b.owner_user_id
               FROM books scan
               JOIN LATERAL (
                 SELECT b.id,b.title,b.owner_user_id
                 FROM visible b
                 WHERE b.id=scan.id
                   AND NOT EXISTS (
                     SELECT 1 FROM editorial_campaigns c
                     WHERE c.book_id=b.id AND c.slot='home_promo_strip'
                       AND c.status='active' AND c.starts_at<=now() AND c.ends_at>now()
                   )
                 OFFSET 0
               ) b ON true
               WHERE scan.id>0 AND scan.visibility='public'
                 AND scan.visibility_status='active'
                 AND NOT scan.admin_hold AND NOT scan.is_deleted
                 AND ($1::bigint IS NULL OR EXISTS(SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id
              WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2 AND s.revoked_at IS NULL AND s.expires_at>now()))
               ORDER BY scan.created_at DESC,scan.id DESC
               LIMIT (SELECT slots/4 FROM budget)
             ), bounds AS (
               SELECT
                 (SELECT id FROM books WHERE id>0 AND visibility='public'
                    AND visibility_status='active' AND NOT admin_hold AND NOT is_deleted
                    ORDER BY id LIMIT 1) AS lo,
                 (SELECT id FROM books WHERE id>0 AND visibility='public'
                    AND visibility_status='active' AND NOT admin_hold AND NOT is_deleted
                    ORDER BY id DESC LIMIT 1) AS hi
             ), pivot AS (
               SELECT lo+mod(floor(extract(epoch FROM now())/300)*$5::bigint,
                             hi::numeric-lo+1)::bigint AS id
               FROM bounds WHERE lo IS NOT NULL AND hi>=lo
             ), after_pivot AS MATERIALIZED (
               SELECT b.id,b.title,b.owner_user_id
               FROM books scan
               JOIN LATERAL (
                 SELECT b.id,b.title,b.owner_user_id
                 FROM visible b
                 WHERE b.id=scan.id
                   AND NOT EXISTS (
                     SELECT 1 FROM editorial_campaigns c
                     WHERE c.book_id=b.id AND c.slot='home_promo_strip'
                       AND c.status='active' AND c.starts_at<=now() AND c.ends_at>now()
                   )
                 OFFSET 0
               ) b ON true
               WHERE scan.id>0 AND scan.visibility='public'
                 AND scan.visibility_status='active'
                 AND NOT scan.admin_hold AND NOT scan.is_deleted
                 AND ($1::bigint IS NULL OR EXISTS(SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id
              WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2 AND s.revoked_at IS NULL AND s.expires_at>now()))
                 AND scan.id>=(SELECT id FROM pivot)
                 AND NOT EXISTS(SELECT 1 FROM recent r WHERE r.id=scan.id)
               ORDER BY scan.id
               LIMIT (SELECT slots-(SELECT count(*) FROM recent) FROM budget)
             ), before_pivot AS (
               SELECT b.id,b.title,b.owner_user_id
               FROM books scan
               JOIN LATERAL (
                 SELECT b.id,b.title,b.owner_user_id
                 FROM visible b
                 WHERE b.id=scan.id
                   AND NOT EXISTS (
                     SELECT 1 FROM editorial_campaigns c
                     WHERE c.book_id=b.id AND c.slot='home_promo_strip'
                       AND c.status='active' AND c.starts_at<=now() AND c.ends_at>now()
                   )
                 OFFSET 0
               ) b ON true
               WHERE scan.id>0 AND scan.visibility='public'
                 AND scan.visibility_status='active'
                 AND NOT scan.admin_hold AND NOT scan.is_deleted
                 AND ($1::bigint IS NULL OR EXISTS(SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id
              WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2 AND s.revoked_at IS NULL AND s.expires_at>now()))
                 AND scan.id<(SELECT id FROM pivot)
                 AND NOT EXISTS(SELECT 1 FROM recent r WHERE r.id=scan.id)
               ORDER BY scan.id
               LIMIT (SELECT slots-(SELECT count(*) FROM recent)
                                  -(SELECT count(*) FROM after_pivot) FROM budget)
             ), organic_pool AS (
               SELECT id AS book_id,title,owner_user_id,NULL::bigint AS campaign_id,
                      NULL::bigint AS revision,NULL::smallint AS priority,
                      NULL::bigint AS daily_view_target,false AS pacing_eligible
               FROM (SELECT * FROM recent UNION ALL SELECT * FROM after_pivot
                     UNION ALL SELECT * FROM before_pivot) organic
             )
             SELECT p.*,floor(extract(epoch FROM now())/300)::bigint AS bucket,
                    floor(extract(epoch FROM now()))::bigint AS now_epoch
             FROM (SELECT * FROM editorial_pool UNION ALL SELECT * FROM organic_pool) p
