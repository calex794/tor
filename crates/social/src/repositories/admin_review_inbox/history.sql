-- Immutable decision history across all seven sources; no comment or chapter text.
WITH cases AS (
    SELECT CASE WHEN r.comment_id IS NULL THEN 1 ELSE 2 END::smallint AS kind,
           r.id AS case_id,r.book_id,NULL::bigint AS chapter_id,NULL::bigint AS version_id,
           r.comment_id,r.reporter_user_id AS reporter_id,c.author_user_id AS subject_id,
           NULL::bigint AS original_reviewer_id,NULL::bigint AS original_report_id,
           NULL::bigint AS hide_event_id,r.reason,r.details,
           NULL::text AS content,NULL::text AS original_note,e.decided_at AS occurred_at,
           e.id AS sort_id,e.reviewer_user_id AS reviewer_id,e.decision,e.note AS decision_note,
           e.moderation_action AS action
    FROM social_book_content_review_events e
    JOIN social_book_content_reports r ON r.id=e.report_id
    LEFT JOIN discussion_comments c ON c.id=r.comment_id AND c.book_id=r.book_id
         AND c.chapter_id IS NULL AND c.version_id IS NULL
    UNION ALL
    SELECT 3::smallint,r.id,ch.book_id,r.chapter_id,r.version_id,r.comment_id,
           r.reporter_user_id,c.author_user_id,NULL::bigint,NULL::bigint,NULL::bigint,
           r.reason,r.details,NULL::text,NULL::text,e.decided_at,
           e.id,e.reviewer_user_id,e.decision,e.note,e.moderation_action
    FROM social_free_comment_review_events e
    JOIN social_free_comment_reports r ON r.id=e.report_id
    JOIN chapters ch ON ch.id=r.chapter_id
    LEFT JOIN discussion_comments c ON c.id=r.comment_id AND c.chapter_id=r.chapter_id
         AND c.version_id=r.version_id AND c.book_id IS NULL
    UNION ALL
    SELECT 4::smallint,r.id,ch.book_id,r.chapter_id,r.version_id,r.comment_id,
           r.reporter_user_id,c.author_user_id,NULL::bigint,NULL::bigint,NULL::bigint,
           r.reason,r.details,NULL::text,NULL::text,e.decided_at,
           e.id,e.reviewer_user_id,e.decision,e.note,e.moderation_action
    FROM social_paid_comment_review_events e
    JOIN social_paid_comment_reports r ON r.id=e.report_id
    JOIN chapters ch ON ch.id=r.chapter_id
    LEFT JOIN discussion_comments c ON c.id=r.comment_id AND c.chapter_id=r.chapter_id
         AND c.version_id=r.version_id AND c.book_id IS NULL
    UNION ALL
    SELECT 5::smallint,r.share_id,s.book_id,NULL::bigint,NULL::bigint,NULL::bigint,
           r.reporter_user_id,s.sender_user_id,NULL::bigint,NULL::bigint,NULL::bigint,
           r.reason,r.details,NULL::text,NULL::text,e.created_at,
           e.id,e.reviewer_user_id,e.decision,e.note,'none'::text
    FROM social_book_share_report_reviews e
    JOIN social_book_share_reports r ON r.share_id=e.share_id
    JOIN social_book_shares s ON s.id=r.share_id
    UNION ALL
    SELECT 6::smallint,a.id,r.book_id,NULL::bigint,NULL::bigint,r.comment_id,
           a.author_user_id,a.author_user_id,e.reviewer_user_id,r.id,a.hide_event_id,
           a.reason,''::text,NULL::text,e.note,d.decided_at,
           d.id,d.reviewer_user_id,d.decision,d.note,e.moderation_action
    FROM social_book_comment_appeal_decisions d
    JOIN social_book_comment_appeals a ON a.id=d.appeal_id
    JOIN social_book_content_review_events e ON e.id=a.hide_event_id
    JOIN social_book_content_reports r ON r.id=e.report_id
    UNION ALL
    SELECT 7::smallint,a.id,ch.book_id,r.chapter_id,r.version_id,r.comment_id,
           a.author_user_id,a.author_user_id,e.reviewer_user_id,r.id,a.hide_event_id,
           a.reason,''::text,NULL::text,e.note,d.decided_at,
           d.id,d.reviewer_user_id,d.decision,d.note,e.moderation_action
    FROM social_free_comment_appeal_decisions d
    JOIN social_free_comment_appeals a ON a.id=d.appeal_id
    JOIN social_free_comment_review_events e ON e.id=a.hide_event_id
    JOIN social_free_comment_reports r ON r.id=e.report_id
    JOIN chapters ch ON ch.id=r.chapter_id
    UNION ALL
    SELECT 8::smallint,a.id,ch.book_id,r.chapter_id,r.version_id,r.comment_id,
           a.author_user_id,a.author_user_id,e.reviewer_user_id,r.id,a.hide_event_id,
           a.reason,''::text,NULL::text,e.note,d.decided_at,
           d.id,d.reviewer_user_id,d.decision,d.note,e.moderation_action
    FROM social_paid_comment_appeal_decisions d
    JOIN social_paid_comment_appeals a ON a.id=d.appeal_id
    JOIN social_paid_comment_review_events e ON e.id=a.hide_event_id
    JOIN social_paid_comment_reports r ON r.id=e.report_id
    JOIN chapters ch ON ch.id=r.chapter_id
)
