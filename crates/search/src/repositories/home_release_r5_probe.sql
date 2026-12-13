WITH RECURSIVE chosen AS (
 (SELECT f.book_id,f.chapter_id,f.released_at,ARRAY[f.book_id] AS seen,1 AS n
 FROM public.home_release_facts f
JOIN books b ON b.id=f.book_id AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
JOIN LATERAL (
 SELECT 1 AS authorized FROM chapters c
 
        JOIN chapter_publications p ON p.chapter_id=c.id
        JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
    
 WHERE c.id=f.chapter_id AND c.book_id=f.book_id AND c.visibility='public' AND c.access_level='free'
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
 OFFSET 0
) live ON true
WHERE true
              ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC LIMIT 1)
 UNION ALL
 SELECT x.book_id,x.chapter_id,x.released_at,array_append(r.seen,x.book_id),r.n+1
 FROM chosen r
 CROSS JOIN LATERAL (
   SELECT f.book_id,f.chapter_id,f.released_at
   FROM public.home_release_facts f
JOIN books b ON b.id=f.book_id AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
JOIN LATERAL (
 SELECT 1 AS authorized FROM chapters c
 
        JOIN chapter_publications p ON p.chapter_id=c.id
        JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
    
 WHERE c.id=f.chapter_id AND c.book_id=f.book_id AND c.visibility='public' AND c.access_level='free'
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
 OFFSET 0
) live ON true
WHERE true
             
     AND (f.released_at,f.book_id,f.chapter_id)<(r.released_at,r.book_id,r.chapter_id)
     AND f.book_id<>ALL(r.seen)
   ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC LIMIT 1
 ) x
 WHERE r.n<$1
)
SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
FROM chosen r JOIN books b ON b.id=r.book_id
WHERE $1>0
ORDER BY r.released_at DESC,r.book_id DESC
