-- No private message text, raw IPs, credentials or email fields are returned.
-- Exact ID or literal case-insensitive name/handle search. The page is bounded
-- before the counts for books, sessions and direct conversations are calculated.
WITH candidates AS (
    SELECT u.id,u.created_at,u.account_state,u.can_create_books,
           COALESCE('@'||s.handle,
               CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                    THEN u.display_name END,'Пользователь') AS name,
           ARRAY(SELECT r.role FROM account_roles r
                 WHERE r.user_id=u.id AND r.is_active ORDER BY r.role) AS roles,
           CASE WHEN $8::text='login' THEN (
                SELECT max(e.created_at) FROM account_login_events e WHERE e.user_id=u.id
           ) END AS sort_login
    FROM users u
    LEFT JOIN account_settings s ON s.user_id=u.id
    WHERE ($1::bigint IS NULL OR u.id=$1)
      AND ($2::text IS NULL
           OR ($3::bigint IS NOT NULL AND u.id=$3)
           OR ($3 IS NULL AND (
                position(lower(NULLIF(ltrim($2,'@'),'')) in lower(s.handle))>0
                OR (strpos(lower(u.display_name),u.email_normalized)=0
                    AND position(lower($2) in lower(u.display_name))>0)
           )))
      AND ($5::text IS NULL OR u.account_state=$5)
      AND ($7::boolean IS NULL OR $7=(
          EXISTS(SELECT 1 FROM social_conversations c WHERE c.user_low=u.id)
          OR EXISTS(SELECT 1 FROM social_conversations c WHERE c.user_high=u.id)
      ))
), matched AS (
    SELECT c.*,
           CASE $8
             WHEN 'name' THEN lower(c.name)
             WHEN 'login' THEN COALESCE(
                 to_char(c.sort_login AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS.US'),'')
             ELSE to_char(c.created_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS.US')
           END COLLATE "C" AS sort_key
    FROM candidates c
    WHERE ($4::text IS NULL OR ($4='user' AND cardinality(c.roles)=0) OR $4=ANY(c.roles))
      AND ($6::boolean IS NULL OR $6=(
          c.account_state='active' AND (c.can_create_books OR 'administrator'=ANY(c.roles))
      ))
), page AS (
    SELECT m.* FROM matched m
    WHERE ($10::text IS NULL
           OR ($9::boolean AND (m.sort_key,m.id)<($10 COLLATE "C",$11::bigint))
           OR (NOT $9 AND (m.sort_key,m.id)>($10 COLLATE "C",$11)))
    ORDER BY
        CASE WHEN $9 THEN m.sort_key END DESC,
        CASE WHEN $9 THEN m.id END DESC,
        CASE WHEN NOT $9 THEN m.sort_key END ASC,
        CASE WHEN NOT $9 THEN m.id END ASC
    LIMIT $12
)
SELECT p.id,p.name,p.roles,p.account_state,p.can_create_books,p.sort_key,
       to_char(p.created_at AT TIME ZONE 'Europe/Moscow','YYYY-MM-DD HH24:MI') AS created_msk,
       to_char((SELECT max(e.created_at) FROM account_login_events e WHERE e.user_id=p.id)
           AT TIME ZONE 'Europe/Moscow','YYYY-MM-DD HH24:MI') AS last_login_msk,
       (SELECT count(*) FROM books b
        WHERE b.owner_user_id=p.id AND NOT b.is_deleted
          AND b.lifecycle_status<>'ordinary_deleted') AS books,
       (SELECT count(*) FROM sessions s
        WHERE s.user_id=p.id AND s.revoked_at IS NULL AND s.expires_at>now()) AS sessions,
       (SELECT count(*) FROM social_conversations c WHERE c.user_low=p.id)
         +(SELECT count(*) FROM social_conversations c WHERE c.user_high=p.id) AS conversations
FROM page p
ORDER BY
    CASE WHEN $9 THEN p.sort_key END DESC,
    CASE WHEN $9 THEN p.id END DESC,
    CASE WHEN NOT $9 THEN p.sort_key END ASC,
    CASE WHEN NOT $9 THEN p.id END ASC
