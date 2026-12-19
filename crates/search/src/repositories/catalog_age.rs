//! CATALOG-V5: request-local exact age facet. An enum never grants authority.
use super::{catalog, PgSearch};
use crate::domain::SearchError;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogAge {
    Basic,
    Adult,
    ProAdult,
}

impl CatalogAge {
    pub fn parse(raw: Option<&str>) -> Result<Option<Self>, SearchError> {
        match raw {
            None | Some("") => Ok(None),
            Some("basic") => Ok(Some(Self::Basic)),
            Some("adult") => Ok(Some(Self::Adult)),
            Some("pro_adult") => Ok(Some(Self::ProAdult)),
            Some(_) => Err(SearchError::Invalid),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Adult => "adult",
            Self::ProAdult => "pro_adult",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Basic => "Без пометки",
            Self::Adult => "18+",
            Self::ProAdult => "21+",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CatalogAgeAccess {
    pub adult: bool,
    pub pro_adult: bool,
}

impl CatalogAgeAccess {
    pub const fn allows(self, age: CatalogAge) -> bool {
        match age {
            CatalogAge::Basic => true,
            CatalogAge::Adult => self.adult,
            CatalogAge::ProAdult => self.pro_adult,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct CatalogScope<'a> {
    pub digest: Option<&'a [u8; 32]>,
    pub age: Option<CatalogAge>,
}

impl CatalogScope<'_> {
    pub fn sql(self, sql: &'static str, bind_index: usize) -> Cow<'static, str> {
        let scoped = catalog::scoped_sql(sql, self.digest, bind_index);
        let Some(age) = self.age else {
            return scoped;
        };
        let prefix = match age {
            CatalogAge::Basic => "WHERE books.access_level='basic' AND visibility='public'",
            CatalogAge::Adult => "WHERE books.access_level='adult' AND visibility='public'",
            CatalogAge::ProAdult => "WHERE books.access_level='pro_adult' AND visibility='public'",
        };
        // Add an exact filter to the existing live entitlement predicate.
        // Never replace that predicate or interpolate an HTTP value.
        assert!(scoped.contains("WHERE visibility='public'"));
        Cow::Owned(scoped.replacen("WHERE visibility='public'", prefix, 1))
    }
}

impl PgSearch {
    #[must_use]
    pub fn with_catalog_age(mut self, age: Option<CatalogAge>) -> Self {
        self.catalog_age = age;
        self
    }

    pub(super) fn catalog_scope(&self) -> CatalogScope<'_> {
        CatalogScope {
            digest: self.viewer_digest.as_ref(),
            age: self.catalog_age,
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
        Ok(result.map_or_else(CatalogAgeAccess::default, |(adult, pro_adult)| {
            CatalogAgeAccess { adult, pro_adult }
        }))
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
        }
        .sql(base, 4);
        assert!(sql.contains("WHERE books.access_level='adult'"));
        assert!(sql.contains("sess.token_hash=$4"));
        assert!(sql.contains("acct.adult_enabled"));
        let anonymous = CatalogScope {
            digest: None,
            age: Some(CatalogAge::ProAdult),
        }
        .sql(base, 4);
        assert!(anonymous.contains("books.access_level='pro_adult'"));
        assert!(anonymous.contains("AND access_level='basic'"));
        assert_eq!(CatalogAge::parse(Some("16+")), Err(SearchError::Invalid));
    }

    #[test]
    fn grants_are_independent() {
        let access = CatalogAgeAccess { adult: false, pro_adult: true };
        assert!(access.allows(CatalogAge::Basic));
        assert!(!access.allows(CatalogAge::Adult));
        assert!(access.allows(CatalogAge::ProAdult));
    }
}
