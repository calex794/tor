SELECT b.id,floor(extract(epoch FROM b.created_at)*1000000)::bigint,
 CASE v.access_level WHEN 'basic' THEN 0 WHEN 'adult' THEN 1
 WHEN 'pro_adult' THEN 2 ELSE 3 END,
 b.visibility='public' AND b.visibility_status='active'
 AND NOT b.admin_hold AND NOT b.is_deleted,
 c.campaign_id
FROM unnest($1::bigint[]) k(book_id)
CROSS JOIN LATERAL (
    SELECT book.* FROM books book WHERE book.id=k.book_id OFFSET 0
) b
LEFT JOIN LATERAL (
    SELECT candidate.access_level FROM rec_materializable_books candidate
    WHERE candidate.id=b.id OFFSET 0
) v ON true
LEFT JOIN LATERAL (
SELECT c.book_id,c.id AS campaign_id,
                      c.revision,c.priority,c.daily_view_target,
                      c.starts_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
                      AND c.updated_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
                        AS pacing_eligible
               FROM editorial_campaigns c
               WHERE c.slot='home_promo_strip' AND c.status='active'
                 AND c.starts_at<=now() AND c.ends_at>now() AND c.book_id=b.id
               ORDER BY c.priority DESC,c.id LIMIT 1
) c ON true ORDER BY b.id LIMIT 1025
