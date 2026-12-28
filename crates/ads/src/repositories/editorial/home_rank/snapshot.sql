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
             )
SELECT b.id,floor(extract(epoch FROM b.created_at)*1000000)::bigint,
 CASE v.access_level WHEN 'basic' THEN 0 WHEN 'adult' THEN 1
 WHEN 'pro_adult' THEN 2 ELSE 3 END,
 b.visibility='public' AND b.visibility_status='active'
 AND NOT b.admin_hold AND NOT b.is_deleted,
 c.campaign_id
FROM books b LEFT JOIN rec_materializable_books v ON v.id=b.id
LEFT JOIN live_campaigns c ON c.book_id=b.id ORDER BY b.id LIMIT 1001001
