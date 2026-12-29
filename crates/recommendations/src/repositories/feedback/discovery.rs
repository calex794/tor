//! Recommendation metadata visibility under verified session-derived actor identity.
//! Bind $1 as an Option<i64> on every query; anonymous traffic stays basic-only.
//! This CTE is read-side only. It does not grant reading or purchased rights.
macro_rules! actor_discovery_cte {
    ($hint:literal) => {
        concat!(
            r#"
WITH rec_actor_books AS "#,
            $hint,
            r#"(
    SELECT b.id, b.title, b.created_at
    FROM books b
    LEFT JOIN book_recommendation_audiences a ON a.book_id=b.id
    WHERE b.visibility='public' AND b.visibility_status='active'
      AND b.lifecycle_status<>'pending_deletion'
      AND NOT b.admin_hold AND NOT b.is_deleted
      -- Actor-scoped writes cannot reuse a retained REC subject once A suspends it.
      -- NULL remains the intentional anonymous, basic-only read path.
      AND ($1::bigint IS NULL OR EXISTS(
          SELECT 1 FROM users active_user
          WHERE active_user.id=$1 AND active_user.account_state='active'
      ))
      AND (
        (b.access_level='basic' AND COALESCE(a.audience,'general')='general')
        OR (b.access_level='adult' AND COALESCE(a.audience,'general') IN ('general','adult')
            AND EXISTS(SELECT 1 FROM users u WHERE u.id=$1 AND u.account_state='active' AND u.adult_enabled))
        OR (b.access_level='pro_adult' AND COALESCE(a.audience,'general') IN ('general','adult')
            AND EXISTS(SELECT 1 FROM users u JOIN user_level_grants g ON g.user_id=u.id
                       WHERE u.id=$1 AND u.account_state='active'
                         AND g.level='pro_adult' AND g.is_active))
      )
)
"#
        )
    };
}

pub(crate) const ACTOR_DISCOVERY_CTE: &str = actor_discovery_cte!("");
// Bounded interest lookups use this scope only inside key-driven probes.
pub(super) const KEYED_ACTOR_DISCOVERY_CTE: &str = actor_discovery_cte!("NOT MATERIALIZED ");

// Recommendation policy is not Book ACL. An excluded topic does not affect
// direct reading access, existing hide settings or an explicitly opened seed.
pub(crate) const REC_CANDIDATES_CTE: &str = r#"
rec_actor_candidates AS NOT MATERIALIZED (
    SELECT b.id,b.title,b.created_at FROM rec_actor_books b
    JOIN books meta ON meta.id=b.id
    WHERE NOT EXISTS(SELECT 1 FROM rec_topic_scope p
        WHERE meta.genres && p.excluded_genres
            OR meta.tags && p.excluded_tags OR meta.fandoms && p.excluded_fandoms
            OR meta.owner_user_id=ANY(p.excluded_owner_ids))
)
"#;
