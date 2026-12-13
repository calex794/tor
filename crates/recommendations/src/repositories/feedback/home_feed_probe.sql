
-- G1: let the ordered public-book index drive the limit. The complete
-- canonical actor visibility and preference joins still apply BEFORE it.
SELECT allowed.id,allowed.title,allowed.revision
FROM books candidate
JOIN LATERAL (
    SELECT b.id,b.title,
           (COALESCE(p.feedback_epoch,0)*$4+COALESCE(f.revision,0)) AS revision
    FROM rec_actor_books b
    LEFT JOIN rec_preference_accounts p ON p.user_id=$1
    LEFT JOIN rec_book_preferences f ON f.user_id=p.user_id AND f.book_id=b.id
    WHERE b.id=candidate.id
      AND NOT(COALESCE(f.hidden,false) AND f.expires_at>now())
    OFFSET 0
) allowed ON true
WHERE candidate.visibility='public' AND candidate.visibility_status='active'
  AND candidate.lifecycle_status<>'pending_deletion'
  AND NOT candidate.admin_hold AND NOT candidate.is_deleted
  AND ($2::bigint IS NULL OR candidate.id<>$2)
  AND ($1::bigint IS NULL OR EXISTS(
      SELECT 1 FROM users u WHERE u.id=$1 AND u.account_state='active'
  ))
ORDER BY candidate.created_at DESC,candidate.id DESC LIMIT $3
