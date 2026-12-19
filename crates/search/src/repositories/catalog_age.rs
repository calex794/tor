//! CATALOG-V5: request-local exact age facet. An enum never grants authority.
use super::{catalog, PgSearch};
use crate::domain::{
    catalog_age::{CatalogAge, CatalogAgeAccess},
    catalog_extra::CatalogExtra,
    SearchError,
};
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub(super) struct CatalogScope<'a> {
    pub digest: Option<&'a [u8; 32]>,
    pub age: Option<CatalogAge>,
    pub extra_json: Option<&'a str>,
}

impl CatalogScope<'_> {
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
            let predicates = format!(
                "({param}->>'original_language' IS NULL OR books.original_language={param}->>'original_language')
                 AND ({param}->>'project_status' IS NULL OR books.project_status={param}->>'project_status')
                 AND books.genres @> ARRAY(SELECT jsonb_array_elements_text({param}->'include_genres'))
                 AND books.tags @> ARRAY(SELECT jsonb_array_elements_text({param}->'include_tags'))
                 AND books.fandoms @> ARRAY(SELECT jsonb_array_elements_text({param}->'include_fandoms'))
                 AND NOT (books.genres && ARRAY(SELECT jsonb_array_elements_text({param}->'exclude_genres')))
                 AND NOT (books.tags && ARRAY(SELECT jsonb_array_elements_text({param}->'exclude_tags')))"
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
                CatalogAgeAccess { adult, pro_adult }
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
            adult: false,
            pro_adult: true,
        };
        assert!(access.allows(CatalogAge::Basic));
        assert!(!access.allows(CatalogAge::Adult));
        assert!(access.allows(CatalogAge::ProAdult));
    }
}
