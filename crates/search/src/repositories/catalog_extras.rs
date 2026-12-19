//! Extend the existing catalogue predicates, not a second search engine.
use super::{catalog::scoped_sql, PgSearch};
use crate::domain::{
    catalog_filters::{CatalogCardDetails, CatalogExtras, CatalogViewer},
    SearchError,
};
use sqlx::Row;
use std::{borrow::Cow, collections::HashMap, time::Duration};

const PUBLISHED: &str = "FROM chapters c
    JOIN chapter_publications p ON p.chapter_id=c.id
    JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
    WHERE c.book_id=books.id AND c.visibility='public' AND NOT c.admin_hold
      AND NOT c.is_deleted AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())";

#[derive(Clone, Copy)]
pub(super) struct CatalogScope<'a> {
    pub digest: Option<&'a [u8; 32]>,
    pub extras: &'a CatalogExtras,
}

impl CatalogScope<'_> {
    pub fn value(self) -> Option<String> {
        (!self.extras.is_empty()).then(|| {
            serde_json::to_string(self.extras).expect("catalogue filters are serializable")
        })
    }

    // Only fixed SQL fragments and internally calculated bind numbers enter
    // this string. Every caller-supplied value remains a bound JSON parameter.
    pub fn sql(self, base: &'static str, index: usize) -> Cow<'static, str> {
        let sql = scoped_sql(base, self.digest, index);
        if self.extras.is_empty() {
            return sql;
        }
        let e = self.extras;
        let arg = format!("${}::text::jsonb", index + usize::from(self.digest.is_some()));
        let mut conditions = Vec::new();
        for (key, column, values, exclude) in [
            ("genres_all", "genres", &e.genres_all, false),
            ("genres_exclude", "genres", &e.genres_exclude, true),
            ("tags_all", "tags", &e.tags_all, false),
            ("tags_exclude", "tags", &e.tags_exclude, true),
            ("fandoms_all", "fandoms", &e.fandoms_all, false),
            ("fandoms_exclude", "fandoms", &e.fandoms_exclude, true),
        ] {
            if !values.is_empty() {
                let op = if exclude { "&&" } else { "@>" };
                let not = if exclude { "NOT " } else { "" };
                conditions.push(format!(
                    "AND {not}(books.{column} {op} ARRAY(SELECT jsonb_array_elements_text({arg}->'{key}')))"
                ));
            }
        }
        for (key, column, value) in [
            ("original_language", "original_language", &e.original_language),
            ("age", "access_level", &e.age),
            ("status", "project_status", &e.status),
        ] {
            if value.is_some() {
                conditions.push(format!("AND books.{column}={arg}->>'{key}'"));
            }
        }
        if e.translator.is_some() {
            conditions.push(format!(
                "AND books.owner_user_id IN (
                    SELECT u.id FROM users u LEFT JOIN account_settings a ON a.user_id=u.id
                    WHERE u.account_state='active' AND
                      (a.handle=lower({arg}->>'translator') OR
                       (strpos(lower(u.display_name),u.email_normalized)=0
                        AND lower(u.display_name)=lower({arg}->>'translator'))))"
            ));
        }
        if e.chapters_min.is_some() {
            conditions.push(format!("AND (SELECT count(*) {PUBLISHED})>=({arg}->>'chapters_min')::bigint"));
        }
        if e.chapters_max.is_some() {
            conditions.push(format!("AND (SELECT count(*) {PUBLISHED})<=({arg}->>'chapters_max')::bigint"));
        }
        if e.payment.as_deref() == Some("paid") {
            conditions.push(format!("AND EXISTS(SELECT 1 {PUBLISHED} AND c.price_amount>0)"));
        } else if e.payment.as_deref() == Some("free") {
            conditions.push(format!("AND EXISTS(SELECT 1 {PUBLISHED}) AND NOT EXISTS(SELECT 1 {PUBLISHED} AND c.price_amount>0)"));
        }
        if e.price_min.is_some() || e.price_max.is_some() {
            let min = if e.price_min.is_some() {
                format!("AND c.price_amount>=({arg}->>'price_min')::bigint")
            } else {
                String::new()
            };
            let max = if e.price_max.is_some() {
                format!("AND c.price_amount<=({arg}->>'price_max')::bigint")
            } else {
                String::new()
            };
            conditions.push(format!("AND EXISTS(SELECT 1 {PUBLISHED} {min} {max})"));
        }
        if let Some(library) = e.library.as_deref() {
            if self.digest.is_some() {
                let saved = "EXISTS(SELECT 1 FROM reader_library_items li WHERE li.user_id=viewer.id AND li.book_id=books.id)";
                let completed = "EXISTS(SELECT 1 FROM reader_chapter_completions cc WHERE cc.user_id=viewer.id AND cc.book_id=books.id)";
                let position = "EXISTS(SELECT 1 FROM reader_book_positions bp WHERE bp.user_id=viewer.id AND bp.book_id=books.id)";
                let unread = format!("EXISTS(SELECT 1 {PUBLISHED} AND NOT EXISTS(SELECT 1 FROM reader_chapter_completions cc WHERE cc.user_id=viewer.id AND cc.book_id=books.id AND cc.chapter_id=c.id))");
                let rule = match library {
                    "saved" => saved.to_owned(),
                    "not_saved" => format!("NOT {saved}"),
                    "reading" => format!("({position} OR {completed}) AND {unread}"),
                    "read" => format!("{completed} AND EXISTS(SELECT 1 {PUBLISHED}) AND NOT {unread}"),
                    "unread" => format!("NOT ({position} OR {completed})"),
                    _ => "FALSE".to_owned(),
                };
                conditions.push(format!(
                    "AND EXISTS(SELECT 1 FROM sessions s JOIN users viewer ON viewer.id=s.user_id
                     WHERE s.token_hash=${index}::bytea AND s.revoked_at IS NULL
                       AND s.expires_at>now() AND viewer.account_state='active' AND ({rule}))"
                ));
            } else {
                conditions.push("AND FALSE".to_owned());
            }
        }
        // Every extended condition is inside the existing visible-book SELECT,
        // before any rank, cursor or LIMIT. The digest bind never shifts.
        let marker = "AND lifecycle_status<>'pending_deletion'";
        assert!(sql.contains(marker));
        // Even a direct construction of a malformed domain value cannot
        // change the number of bind parameters.
        conditions.push(format!("AND {arg} IS NOT NULL"));
        Cow::Owned(sql.replacen(marker, &format!("{marker} {}", conditions.join(" ")), 1))
    }
}

impl PgSearch {
    pub async fn catalog_viewer(&self) -> Result<CatalogViewer, SearchError> {
        let Some(digest) = self.viewer_digest.as_ref() else {
            return Ok(CatalogViewer::default());
        };
        let row: Option<(bool, bool)> = tokio::time::timeout(
            Duration::from_millis(300),
            sqlx::query_as(
                "SELECT u.adult_enabled, EXISTS(SELECT 1 FROM user_level_grants g
                    WHERE g.user_id=u.id AND g.level='pro_adult' AND g.is_active)
                 FROM sessions s JOIN users u ON u.id=s.user_id
                 WHERE s.token_hash=$1 AND s.revoked_at IS NULL AND s.expires_at>now()
                   AND u.account_state='active'",
            )
            .bind(digest.as_slice())
            .fetch_optional(&self.pool),
        )
        .await
        .map_err(|_| SearchError::Unavailable)?
        .map_err(|_| SearchError::Unavailable)?;
        Ok(row.map(|(adult, pro_adult)| CatalogViewer {
            authenticated: true,
            adult,
            pro_adult,
        }).unwrap_or_default())
    }

    /// One page-scoped, session-checked metadata read; no chapter text.
    pub async fn catalog_card_details(
        &self,
        ids: &[u64],
    ) -> Result<HashMap<u64, CatalogCardDetails>, SearchError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        if ids.len() > 100 {
            return Err(SearchError::Invalid);
        }
        let ids = ids.iter().map(|&id| i64::try_from(id).map_err(|_| SearchError::Invalid))
            .collect::<Result<Vec<_>, _>>()?;
        tokio::time::timeout(Duration::from_millis(450), self.read_catalog_card_details(&ids))
            .await
            .map_err(|_| SearchError::Unavailable)?
    }

    async fn read_catalog_card_details(
        &self,
        ids: &[i64],
    ) -> Result<HashMap<u64, CatalogCardDetails>, SearchError> {
        const SQL: &str = "
        WITH chosen AS MATERIALIZED (
          SELECT books.* FROM books
          WHERE books.id=ANY($1::bigint[]) AND visibility='public'
            AND visibility_status='active' AND access_level='basic'
            AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
        )
        SELECT books.id,books.access_level,books.original_title,books.original_language,
          left(books.description,600) AS description,books.project_status,
          COALESCE(a.handle, CASE WHEN strpos(lower(owner.display_name),owner.email_normalized)=0
            THEN NULLIF(owner.display_name,'') END) AS translator,
          (SELECT round(avg(r.rating::numeric),2)::text FROM user_book_star_ratings r
            WHERE r.book_id=books.id AND r.rating_kind='work') AS work_rating,
          stats.chapter_count,stats.paid,stats.read_count,stats.new_chapters,
          EXISTS(SELECT 1 FROM reader_library_items li
            WHERE li.user_id=viewer.id AND li.book_id=books.id) AS saved,
          progress.chapter_no IS NOT NULL AS reading
        FROM chosen books
        LEFT JOIN users owner ON owner.id=books.owner_user_id AND owner.account_state='active'
        LEFT JOIN account_settings a ON a.user_id=owner.id
        LEFT JOIN LATERAL (
          SELECT u.id FROM sessions s JOIN users u ON u.id=s.user_id
          WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
            AND u.account_state='active' LIMIT 1
        ) viewer ON TRUE
        LEFT JOIN reader_book_positions progress
          ON progress.user_id=viewer.id AND progress.book_id=books.id
        CROSS JOIN LATERAL (
          SELECT count(*) AS chapter_count,COALESCE(bool_or(c.price_amount>0),FALSE) AS paid,
            count(*) FILTER(WHERE done.chapter_id IS NOT NULL) AS read_count,
            count(*) FILTER(WHERE c.reader_released_at>progress.updated_at AND done.chapter_id IS NULL) AS new_chapters
          FROM chapters c
          JOIN chapter_publications p ON p.chapter_id=c.id
          JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
          LEFT JOIN reader_chapter_completions done
            ON done.user_id=viewer.id AND done.book_id=books.id AND done.chapter_id=c.id
          WHERE c.book_id=books.id AND c.visibility='public' AND NOT c.admin_hold
            AND NOT c.is_deleted AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
        ) stats";
        // $2 exists even for a guest. Reuse the canonical live-age gate.
        let sql = scoped_sql(SQL, self.viewer_digest.as_ref(), 2);
        let mut tx = self.pool.begin_with(
            "BEGIN READ ONLY; SET LOCAL statement_timeout='300ms'; SET LOCAL lock_timeout='25ms'",
        ).await.map_err(|_| SearchError::Unavailable)?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql.into_owned()))
            .bind(ids)
            .bind(self.viewer_digest.as_ref().map(|v| v.as_slice()))
            .fetch_all(&mut *tx).await.map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        rows.into_iter().map(|row| {
            let id: i64 = row.try_get("id").map_err(|_| SearchError::Unavailable)?;
            let chapter_count: i64 = row.try_get("chapter_count").map_err(|_| SearchError::Unavailable)?;
            let read_count: i64 = row.try_get("read_count").map_err(|_| SearchError::Unavailable)?;
            let new_chapters: i64 = row.try_get("new_chapters").map_err(|_| SearchError::Unavailable)?;
            let count = |n: i64| u64::try_from(n).map_err(|_| SearchError::Unavailable);
            Ok((count(id)?, CatalogCardDetails {
                access_level: row.try_get("access_level").map_err(|_| SearchError::Unavailable)?,
                translator: row.try_get("translator").map_err(|_| SearchError::Unavailable)?,
                original_title: row.try_get("original_title").map_err(|_| SearchError::Unavailable)?,
                original_language: row.try_get("original_language").map_err(|_| SearchError::Unavailable)?,
                description: row.try_get("description").map_err(|_| SearchError::Unavailable)?,
                project_status: row.try_get("project_status").map_err(|_| SearchError::Unavailable)?,
                work_rating: row.try_get("work_rating").map_err(|_| SearchError::Unavailable)?,
                chapter_count: count(chapter_count)?,
                paid: row.try_get("paid").map_err(|_| SearchError::Unavailable)?,
                saved: row.try_get("saved").map_err(|_| SearchError::Unavailable)?,
                read_count: count(read_count)?,
                reading: row.try_get("reading").map_err(|_| SearchError::Unavailable)?,
                new_chapters: count(new_chapters)?,
            }))
        }).collect()
    }
}
