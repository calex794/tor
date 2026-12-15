//! Shared live discovery gate for editorial and mixed home selection.
// Bind $1 actor (or NULL guest) and $2 session digest; never a supplied owner.
pub(super) const VISIBLE_CTE: &str = r#"WITH visible AS NOT MATERIALIZED (
          SELECT b.id,b.title,b.created_at,source_book.owner_user_id,source_book.genres,source_book.tags,source_book.fandoms
          FROM rec_materializable_books b JOIN books source_book ON source_book.id=b.id
          WHERE ($1::bigint IS NULL OR EXISTS(SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id
              WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2 AND s.revoked_at IS NULL AND s.expires_at>now()))
            AND (b.access_level='basic'
              OR (b.access_level='adult' AND EXISTS(SELECT 1 FROM users u WHERE u.id=$1 AND u.account_state='active' AND (u.adult_enabled OR EXISTS(SELECT 1 FROM user_level_grants g WHERE g.user_id=u.id AND g.level='pro_adult' AND g.is_active))))
              OR (b.access_level='pro_adult' AND EXISTS(SELECT 1 FROM users u JOIN user_level_grants g ON g.user_id=u.id WHERE u.id=$1 AND u.account_state='active' AND g.level='pro_adult' AND g.is_active)))
            AND NOT EXISTS(SELECT 1 FROM reader_book_positions p WHERE p.user_id=$1 AND p.book_id=b.id)
            AND NOT EXISTS(SELECT 1 FROM reader_chapter_starts p WHERE p.user_id=$1 AND p.book_id=b.id)
            AND NOT EXISTS(SELECT 1 FROM reader_chapter_completions p WHERE p.user_id=$1 AND p.book_id=b.id)
            AND NOT EXISTS(SELECT 1 FROM rec_book_preferences p WHERE p.user_id=$1 AND p.book_id=b.id AND p.hidden AND p.expires_at>now())
            AND NOT EXISTS(SELECT 1 FROM rec_topic_preferences p WHERE p.user_id=$1
              AND (source_book.genres && p.excluded_genres OR source_book.tags && p.excluded_tags
                   OR source_book.fandoms && p.excluded_fandoms
                   OR source_book.owner_user_id=ANY(p.excluded_owner_ids)))
        )"#;
