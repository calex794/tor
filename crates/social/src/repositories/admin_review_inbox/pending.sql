-- Read-only pending projections. Exact original comment/edition joins are preserved.
WITH pending AS (
    SELECT CASE WHEN r.comment_id IS NULL THEN 1 ELSE 2 END::smallint AS kind,
           r.id AS case_id,r.book_id,NULL::bigint AS chapter_id,NULL::bigint AS version_id,
           r.comment_id,r.reporter_user_id AS reporter_id,c.author_user_id AS subject_id,
           NULL::bigint AS original_reviewer_id,NULL::bigint AS original_report_id,
           NULL::bigint AS hide_event_id,r.reason,r.details,
           CASE WHEN c.visibility<>'deleted' THEN c.body END AS content,
           NULL::text AS original_note,r.reported_at AS occurred_at
    FROM social_book_content_reports r
    LEFT JOIN discussion_comments c ON c.id=r.comment_id AND c.book_id=r.book_id
         AND c.chapter_id IS NULL AND c.version_id IS NULL
    WHERE r.state='pending'
    UNION ALL
    SELECT 3::smallint,r.id,ch.book_id,r.chapter_id,r.version_id,r.comment_id,
           r.reporter_user_id,c.author_user_id,NULL::bigint,NULL::bigint,NULL::bigint,
           r.reason,r.details,CASE WHEN c.visibility<>'deleted' THEN c.body END,
           NULL::text,r.reported_at
    FROM social_free_comment_reports r
    JOIN discussion_comments c ON c.id=r.comment_id AND c.chapter_id=r.chapter_id
         AND c.version_id=r.version_id AND c.book_id IS NULL
    JOIN chapters ch ON ch.id=r.chapter_id
    WHERE r.state='pending'
    UNION ALL
    SELECT 4::smallint,r.id,ch.book_id,r.chapter_id,r.version_id,r.comment_id,
           r.reporter_user_id,c.author_user_id,NULL::bigint,NULL::bigint,NULL::bigint,
           r.reason,r.details,CASE WHEN c.visibility<>'deleted' THEN c.body END,
           NULL::text,r.reported_at
    FROM social_paid_comment_reports r
    JOIN discussion_comments c ON c.id=r.comment_id AND c.chapter_id=r.chapter_id
         AND c.version_id=r.version_id AND c.book_id IS NULL
    JOIN chapters ch ON ch.id=r.chapter_id
    WHERE r.state='pending'
    UNION ALL
    SELECT 5::smallint,r.share_id,s.book_id,NULL::bigint,NULL::bigint,NULL::bigint,
           r.reporter_user_id,s.sender_user_id,NULL::bigint,NULL::bigint,NULL::bigint,
           r.reason,r.details,s.message,NULL::text,r.reported_at
    FROM social_book_share_reports r
    JOIN social_book_shares s ON s.id=r.share_id
    WHERE r.state='pending'
    UNION ALL
    SELECT 6::smallint,a.id,r.book_id,NULL::bigint,NULL::bigint,c.id,
           a.author_user_id,c.author_user_id,e.reviewer_user_id,r.id,a.hide_event_id,
           a.reason,''::text,CASE WHEN c.visibility<>'deleted' THEN c.body END,
           e.note,a.filed_at
    FROM social_book_comment_appeals a
    JOIN social_book_content_review_events e ON e.id=a.hide_event_id
    JOIN social_book_content_reports r ON r.id=e.report_id
    JOIN discussion_comments c ON c.id=r.comment_id
         AND c.book_id=r.book_id AND c.chapter_id IS NULL AND c.version_id IS NULL
    WHERE a.state='pending' AND e.moderation_action='hide_book_comment'
    UNION ALL
    SELECT 7::smallint,a.id,ch.book_id,r.chapter_id,r.version_id,c.id,
           a.author_user_id,c.author_user_id,e.reviewer_user_id,r.id,a.hide_event_id,
           a.reason,''::text,CASE WHEN c.visibility<>'deleted' THEN c.body END,
           e.note,a.filed_at
    FROM social_free_comment_appeals a
    JOIN social_free_comment_review_events e ON e.id=a.hide_event_id
    JOIN social_free_comment_reports r ON r.id=e.report_id
    JOIN discussion_comments c ON c.id=r.comment_id
         AND c.book_id IS NULL AND c.chapter_id=r.chapter_id AND c.version_id=r.version_id
    JOIN chapters ch ON ch.id=r.chapter_id
    WHERE a.state='pending' AND e.moderation_action='hide_free_comment'
    UNION ALL
    SELECT 8::smallint,a.id,ch.book_id,r.chapter_id,r.version_id,c.id,
           a.author_user_id,c.author_user_id,e.reviewer_user_id,r.id,a.hide_event_id,
           a.reason,''::text,CASE WHEN c.visibility<>'deleted' THEN c.body END,
           e.note,a.filed_at
    FROM social_paid_comment_appeals a
    JOIN social_paid_comment_review_events e ON e.id=a.hide_event_id
    JOIN social_paid_comment_reports r ON r.id=e.report_id
    JOIN discussion_comments c ON c.id=r.comment_id
         AND c.book_id IS NULL AND c.chapter_id=r.chapter_id AND c.version_id=r.version_id
    JOIN chapters ch ON ch.id=r.chapter_id
    WHERE a.state='pending' AND e.moderation_action='hide_paid_comment'
)
