
, matched AS (
    SELECT c.*,floor(extract(epoch FROM c.occurred_at)*1000000)::bigint AS micros
    FROM cases c
    WHERE ($1::smallint=3 OR ($1=1 AND c.kind<=5) OR ($1=2 AND c.kind>=6))
      AND ($2::smallint IS NULL OR c.kind=$2)
      AND ($3::text IS NULL
           OR $4::bigint IN (c.case_id,c.book_id,c.chapter_id,c.comment_id,c.reporter_id,
                             c.subject_id,c.original_reviewer_id,c.reviewer_id)
           OR EXISTS (
               SELECT 1 FROM books b WHERE b.id=c.book_id AND NOT b.is_deleted
                 AND position(lower($3) in lower(b.title))>0
           )
           OR EXISTS (
               SELECT 1 FROM users u LEFT JOIN account_settings s ON s.user_id=u.id
               WHERE u.id IN (c.reporter_id,c.subject_id,c.original_reviewer_id,c.reviewer_id)
                 AND (position(lower(NULLIF(ltrim($3,'@'),'')) in lower(s.handle))>0
                      OR (strpos(lower(u.display_name),u.email_normalized)=0
                          AND position(lower($3) in lower(u.display_name))>0))
           ))
), page AS (
    SELECT m.* FROM matched m
    WHERE ($6::bigint IS NULL
           OR ($5::boolean AND (m.micros,m.kind,m.sort_id)<($6,$7::smallint,$8::bigint))
           OR (NOT $5 AND (m.micros,m.kind,m.sort_id)>($6,$7,$8)))
    ORDER BY
        CASE WHEN $5 THEN m.micros END DESC,
        CASE WHEN $5 THEN m.kind END DESC,
        CASE WHEN $5 THEN m.sort_id END DESC,
        CASE WHEN NOT $5 THEN m.micros END ASC,
        CASE WHEN NOT $5 THEN m.kind END ASC,
        CASE WHEN NOT $5 THEN m.sort_id END ASC
    LIMIT $9
)
SELECT p.kind,p.case_id,p.sort_id,p.micros,
       to_char(p.occurred_at AT TIME ZONE 'Europe/Moscow','YYYY-MM-DD HH24:MI:SS') AS time_msk,
       GREATEST(0,floor(extract(epoch FROM now()-p.occurred_at)))::bigint AS wait_seconds,
       p.book_id,b.title AS book_title,p.chapter_id,ch.title AS chapter_title,
       p.version_id,p.comment_id,
       p.reporter_id,ru.id IS NOT NULL AS reporter_exists,
       CASE WHEN rs.handle IS NOT NULL THEN '@'||rs.handle
            WHEN strpos(lower(ru.display_name),ru.email_normalized)=0 THEN ru.display_name END AS reporter_name,
       p.subject_id,su.id IS NOT NULL AS subject_exists,
       CASE WHEN ss.handle IS NOT NULL THEN '@'||ss.handle
            WHEN strpos(lower(su.display_name),su.email_normalized)=0 THEN su.display_name END AS subject_name,
       p.original_reviewer_id,ou.id IS NOT NULL AS original_reviewer_exists,
       CASE WHEN os.handle IS NOT NULL THEN '@'||os.handle
            WHEN strpos(lower(ou.display_name),ou.email_normalized)=0 THEN ou.display_name END AS original_reviewer_name,
       p.original_report_id,p.hide_event_id,p.reason,p.details,
       CASE WHEN b.id IS NOT NULL AND (p.chapter_id IS NULL OR ch.id IS NOT NULL)
            THEN p.content END AS content,p.original_note,
       p.reviewer_id,du.id IS NOT NULL AS reviewer_exists,
       CASE WHEN ds.handle IS NOT NULL THEN '@'||ds.handle
            WHEN strpos(lower(du.display_name),du.email_normalized)=0 THEN du.display_name END AS reviewer_name,
       p.decision,p.decision_note,p.action
FROM page p
LEFT JOIN books b ON b.id=p.book_id AND NOT b.is_deleted
LEFT JOIN chapters ch ON ch.id=p.chapter_id AND ch.book_id=p.book_id AND NOT ch.is_deleted
LEFT JOIN users ru ON ru.id=p.reporter_id
LEFT JOIN account_settings rs ON rs.user_id=ru.id
LEFT JOIN users su ON su.id=p.subject_id
LEFT JOIN account_settings ss ON ss.user_id=su.id
LEFT JOIN users ou ON ou.id=p.original_reviewer_id
LEFT JOIN account_settings os ON os.user_id=ou.id
LEFT JOIN users du ON du.id=p.reviewer_id
LEFT JOIN account_settings ds ON ds.user_id=du.id
ORDER BY
    CASE WHEN $5 THEN p.micros END DESC,
    CASE WHEN $5 THEN p.kind END DESC,
    CASE WHEN $5 THEN p.sort_id END DESC,
    CASE WHEN NOT $5 THEN p.micros END ASC,
    CASE WHEN NOT $5 THEN p.kind END ASC,
    CASE WHEN NOT $5 THEN p.sort_id END ASC
