-- Exact current release shelf oracle, independent of the allocator.
SELECT json_agg(id ORDER BY released_at DESC,id DESC) FROM (SELECT b.id,MAX(e.created_at) AS released_at
             FROM books b
             JOIN chapters c ON c.book_id=b.id
             JOIN chapter_first_release_events e ON e.chapter_id=c.id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
             WHERE b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND c.visibility='public' AND c.access_level='free'
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             GROUP BY b.id
             ORDER BY MAX(e.created_at) DESC,b.id DESC
             LIMIT 12) shelf;
