//! CATALOG-V5: request-local exact age facet. An enum never grants authority.
use super::{catalog, PgSearch};
use crate::domain::{
    catalog_age::{CatalogAge, CatalogAgeAccess},
    catalog_extra::CatalogExtra,
    SearchError,
};
use std::borrow::Cow;

// Keep the deadline on the PostgreSQL server, not just on the HTTP future.
// SET LOCAL is scoped to the transaction and cannot poison a pooled session.
macro_rules! catalog_fetch {
    ($scope:expr, $pool:expr, $query:ident, $method:ident) => {{
        async {
            if let Some(mut tx) = $scope.bounded_transaction($pool).await? {
                let value = $query.$method(&mut *tx).await?;
                tx.commit().await?;
                Ok::<_, sqlx::Error>(value)
            } else {
                $query.$method($pool).await
            }
        }
        .await
    }};
}
pub(super) use catalog_fetch;

#[derive(Clone, Copy)]
pub(super) struct CatalogScope<'a> {
    pub digest: Option<&'a [u8; 32]>,
    pub age: Option<CatalogAge>,
    pub extra_json: Option<&'a str>,
}

impl CatalogScope<'_> {
    pub(super) async fn bounded_transaction(
        self,
        pool: &sqlx::PgPool,
    ) -> Result<Option<sqlx::Transaction<'static, sqlx::Postgres>>, sqlx::Error> {
        if self.extra_json.is_none() {
            return Ok(None);
        }
        let mut tx = pool.begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '1500ms'")
            .execute(&mut *tx)
            .await?;
        Ok(Some(tx))
    }

    pub fn sql(self, sql: &'static str, bind_index: usize) -> Cow<'static, str> {
        let mut scoped = catalog::scoped_sql(sql, self.digest, bind_index);
        if let Some(age) = self.age {
            let prefix = match age {
                CatalogAge::Basic => "WHERE books.access_level='basic' AND visibility='public'",
                CatalogAge::Adult => "WHERE books.access_level='adult' AND visibility='public'",
                CatalogAge::ProAdult => {
                    "WHERE books.access_level='pro_adult' AND visibility='public'"
                }
            };
            assert!(scoped.contains("WHERE visibility='public'"));
            scoped = Cow::Owned(scoped.replacen("WHERE visibility='public'", prefix, 1));
        }
        if self.extra_json.is_some() {
            let index = bind_index + usize::from(self.digest.is_some());
            // Only a bind index and checked-in SQL are formatted. Every term is
            // serialized from a validated request and bound as data.
            let param = format!("(${index}::jsonb)");
            let chapter_gate = "FROM chapters c
                JOIN chapter_publications p ON p.chapter_id=c.id
                JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
                WHERE c.book_id=books.id AND c.visibility='public' AND NOT c.admin_hold
                  AND NOT c.is_deleted
                  AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())";
            let personal = if self.digest.is_some() {
                format!(
                    "CASE WHEN {param}->>'library' IS NULL THEN TRUE ELSE EXISTS (
                        SELECT 1 FROM sessions sess JOIN users viewer ON viewer.id=sess.user_id
                        WHERE sess.token_hash=${bind_index}::bytea AND sess.revoked_at IS NULL
                          AND sess.expires_at>now() AND viewer.account_state='active'
                          AND CASE {param}->>'library'
                            WHEN 'saved' THEN EXISTS (SELECT 1 FROM reader_library_items li
                                WHERE li.user_id=viewer.id AND li.book_id=books.id)
                            WHEN 'not_saved' THEN NOT EXISTS (SELECT 1 FROM reader_library_items li
                                WHERE li.user_id=viewer.id AND li.book_id=books.id)
                            ELSE (
                                SELECT CASE {param}->>'library'
                                  WHEN 'unread' THEN NOT started
                                  WHEN 'reading' THEN started AND remaining
                                  WHEN 'read' THEN started AND NOT remaining AND EXISTS (SELECT 1 {chapter_gate})
                                  ELSE FALSE END
                                FROM (SELECT (
                                    EXISTS (SELECT 1 FROM reader_book_positions bp
                                        WHERE bp.book_id=books.id AND bp.user_id=viewer.id)
                                    OR EXISTS (SELECT 1 FROM reader_chapter_completions cc
                                        WHERE cc.book_id=books.id AND cc.user_id=viewer.id)
                                    ) AS started,
                                    EXISTS (SELECT 1 {chapter_gate} AND NOT EXISTS (
                                        SELECT 1 FROM reader_chapter_completions cc
                                        WHERE cc.book_id=books.id AND cc.user_id=viewer.id
                                          AND cc.chapter_id=c.id)) AS remaining
                                ) facts
                            )
                          END
                    ) END"
                )
            } else {
                format!("{param}->>'library' IS NULL")
            };
            let predicates = format!(
                "({param}->>'original_language' IS NULL OR books.original_language={param}->>'original_language')
                 AND ({param}->>'project_status' IS NULL OR books.project_status={param}->>'project_status')
                 AND books.genres @> ARRAY(SELECT jsonb_array_elements_text({param}->'include_genres'))
                 AND books.tags @> ARRAY(SELECT jsonb_array_elements_text({param}->'include_tags'))
                 AND books.fandoms @> ARRAY(SELECT jsonb_array_elements_text({param}->'include_fandoms'))
                 AND NOT (books.genres && ARRAY(SELECT jsonb_array_elements_text({param}->'exclude_genres')))
                 AND NOT (books.tags && ARRAY(SELECT jsonb_array_elements_text({param}->'exclude_tags')))
                 AND NOT (books.fandoms && ARRAY(SELECT jsonb_array_elements_text({param}->'exclude_fandoms')))
                 AND ({personal})
                 AND CASE WHEN {param}->>'min_chapters' IS NULL
                                AND {param}->>'max_chapters' IS NULL THEN TRUE
                     ELSE (SELECT count(*) FROM (
                         SELECT 1 {chapter_gate}
                         LIMIT COALESCE(({param}->>'max_chapters')::bigint+1,
                                        ({param}->>'min_chapters')::bigint)
                     ) bounded)
                     BETWEEN COALESCE(({param}->>'min_chapters')::bigint,0)
                         AND COALESCE(({param}->>'max_chapters')::bigint,1000000)
                     END
                 AND CASE WHEN {param}->>'price' IS NULL AND {param}->>'price_min' IS NULL
                              AND {param}->>'price_max' IS NULL THEN TRUE
                     ELSE EXISTS (
                         SELECT 1 {chapter_gate}
                          AND c.price_amount BETWEEN COALESCE(({param}->>'price_min')::bigint,0)
                              AND COALESCE(({param}->>'price_max')::bigint,9223372036854775807)
                          AND ({param}->>'price' IS NULL OR
                             ({param}->>'price'='paid' AND c.access_level='paid' AND c.price_amount>0)
                             OR ({param}->>'price' IN ('free','free_only')
                                 AND c.access_level='free' AND c.price_amount=0)
                         )
                     ) AND ({param}->>'price' IS DISTINCT FROM 'free_only' OR NOT EXISTS (
                         SELECT 1 {chapter_gate} AND c.access_level='paid'
                     ))
                     END
                 AND CASE WHEN {param}->>'translator' IS NULL THEN TRUE
                     ELSE books.catalog_section IN ('novels/chinese','novels/korean',
                         'novels/japanese','novels/english','fanfic/translated')
                         AND EXISTS (
                             SELECT 1 FROM users u
                             LEFT JOIN account_settings s ON s.user_id=u.id
                             WHERE u.id=books.owner_user_id AND u.account_state='active'
                               AND EXISTS (SELECT 1 FROM book_members m
                                   WHERE m.book_id=books.id AND m.user_id=u.id
                                     AND m.role='owner' AND m.is_active)
                               AND (
                                   lower(s.handle)=lower(ltrim({param}->>'translator','@'))
                                   OR (strpos(lower(u.display_name),u.email_normalized)=0
                                       AND lower(u.display_name)=lower({param}->>'translator'))
                               )
                         )
                     END"
            );
            let marker = "visibility='public' AND visibility_status='active'";
            assert!(scoped.contains(marker));
            scoped =
                Cow::Owned(scoped.replacen(marker, &format!("{marker} AND ({predicates})"), 1));
        }
        scoped
    }
}

impl PgSearch {
    #[must_use]
    pub fn with_catalog_age(mut self, age: Option<CatalogAge>) -> Self {
        self.catalog_age = age;
        self
    }

    pub fn with_catalog_extra(mut self, extra: &CatalogExtra) -> Result<Self, SearchError> {
        self.catalog_extra_json = if extra.is_empty() {
            None
        } else {
            Some(serde_json::to_string(extra).map_err(|_| SearchError::Invalid)?)
        };
        Ok(self)
    }

    pub(super) fn catalog_scope(&self) -> CatalogScope<'_> {
        CatalogScope {
            digest: self.viewer_digest.as_ref(),
            age: self.catalog_age,
            extra_json: self.catalog_extra_json.as_deref(),
        }
    }

    /// The option list is based on the same live session and independent
    /// adult/pro-adult grants as the existing per-statement catalog gate.
    pub async fn catalog_age_access(&self) -> Result<CatalogAgeAccess, SearchError> {
        let Some(digest) = self.viewer_digest.as_ref() else {
            return Ok(CatalogAgeAccess::default());
        };
        let result: Option<(bool, bool)> = sqlx::query_as(
            "SELECT acct.adult_enabled, EXISTS (
                SELECT 1 FROM user_level_grants g
                WHERE g.user_id=acct.id AND g.level='pro_adult' AND g.is_active
             )
             FROM sessions sess JOIN users acct ON acct.id=sess.user_id
             WHERE sess.token_hash=$1 AND sess.revoked_at IS NULL
               AND sess.expires_at>now() AND acct.account_state='active'",
        )
        .bind(digest.as_slice())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(
            result.map_or_else(CatalogAgeAccess::default, |(adult, pro_adult)| {
                CatalogAgeAccess {
                    authenticated: true,
                    adult,
                    pro_adult,
                }
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_age_never_replaces_live_gate() {
        let base = "SELECT id FROM books WHERE visibility='public' AND access_level='basic'";
        let digest = [1; 32];
        let sql = CatalogScope {
            digest: Some(&digest),
            age: Some(CatalogAge::Adult),
            extra_json: None,
        }
        .sql(base, 4);
        assert!(sql.contains("WHERE books.access_level='adult'"));
        assert!(sql.contains("sess.token_hash=$4"));
        assert!(sql.contains("acct.adult_enabled"));
        let anonymous = CatalogScope {
            digest: None,
            age: Some(CatalogAge::ProAdult),
            extra_json: None,
        }
        .sql(base, 4);
        assert!(anonymous.contains("books.access_level='pro_adult'"));
        assert!(anonymous.contains("AND access_level='basic'"));
        assert_eq!(CatalogAge::parse(Some("16+")), Err(SearchError::Invalid));
    }

    #[test]
    fn grants_are_independent() {
        let access = CatalogAgeAccess {
            authenticated: true,
            adult: false,
            pro_adult: true,
        };
        assert!(access.allows(CatalogAge::Basic));
        assert!(!access.allows(CatalogAge::Adult));
        assert!(access.allows(CatalogAge::ProAdult));
    }
}
