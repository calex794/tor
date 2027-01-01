//! S060. Bounded aggregate observations, never a public authorization decision.
use super::{
    seo_chapter_candidates::live_guest_chapter_from, seo_chapter_evidence::verified_from,
    seo_public_from, PgSearch, SearchError, SEO_PUBLIC_FREE_GATE,
};

#[derive(Debug, sqlx::FromRow)]
pub struct SeoPass {
    pub slot: i32,
    pub generation: i64,
    pub revision: i64,
    pub started: String,
    pub observed: String,
    pub age_seconds: i64,
    pub books: i64,
    pub book_candidates: i64,
    pub published: i64,
    pub free: i64,
    pub guest_full: i64,
    pub eligible: i64,
    pub verified: i64,
}

fn unavailable(_: sqlx::Error) -> SearchError {
    SearchError::Unavailable
}

impl PgSearch {
    fn monitor_scope(&self) -> Result<(), SearchError> {
        if self.viewer_digest.is_some()
            || self.catalog_age.is_some()
            || self.catalog_extra_json.is_some()
        {
            return Err(SearchError::Invalid);
        }
        Ok(())
    }

    pub async fn seo_passes(&self) -> Result<Vec<SeoPass>, SearchError> {
        self.monitor_scope()?;
        sqlx::query_as(
            "SELECT slot,generation,revision,
                    to_char(started_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') AS started,
                    to_char(observed_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') AS observed,
                    floor(extract(epoch FROM now()-observed_at))::bigint AS age_seconds,
                    books,book_candidates,published,free,guest_full,eligible,verified
             FROM seo_monitor ORDER BY slot LIMIT 3",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(unavailable)
    }

    /// The existing chapter worker is the sole scheduler. A cancelled transaction
    /// leaves the prior cursor and both completed observations intact.
    pub async fn advance_seo_monitor(&self, configured: i64) -> Result<bool, SearchError> {
        self.monitor_scope()?;
        if configured <= 0 {
            return Err(SearchError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        for setting in [
            "SET LOCAL statement_timeout = '350ms'",
            "SET LOCAL jit = off",
        ] {
            sqlx::query(setting)
                .execute(&mut *tx)
                .await
                .map_err(unavailable)?;
        }
        let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(601, 1180)")
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        if !acquired {
            return Ok(false);
        }
        let (generation, revision): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(active_generation,$1),COALESCE(revision,0)
             FROM (VALUES (true)) s(singleton) LEFT JOIN seo_chapter_rollout USING(singleton)",
        )
        .bind(configured)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        sqlx::query("DELETE FROM seo_monitor WHERE slot=0 AND (generation<>$1 OR revision<>$2)")
            .bind(generation)
            .bind(revision)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        sqlx::query(
            "INSERT INTO seo_monitor
                (slot,generation,revision,started_at,observed_at,chapter_end,book_end)
             SELECT 0,$1,$2,now(),now(),COALESCE((SELECT max(id) FROM chapters),0),
                    COALESCE((SELECT max(id) FROM books),0)
             WHERE NOT EXISTS (SELECT 1 FROM seo_monitor WHERE slot=0 OR
                (slot=1 AND generation=$1 AND revision=$2
                 AND observed_at>now()-interval '15 minutes'))",
        )
        .bind(generation)
        .bind(revision)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        let bounds: Option<(i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT chapter_cursor,chapter_end,book_cursor,book_end FROM seo_monitor WHERE slot=0",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        let Some((after, through, book, end)) = bounds else {
            tx.commit().await.map_err(unavailable)?;
            return Ok(false);
        };
        let sql = include_str!("step.sql")
            .replace("{books}", &seo_public_from())
            .replace("{free}", SEO_PUBLIC_FREE_GATE)
            .replace("{eligible}", &live_guest_chapter_from(""))
            .replace("{verified}", &verified_from("$5"));
        let done: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(after)
            .bind(through)
            .bind(book)
            .bind(end)
            .bind(generation)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        if done {
            for statement in [
                "DELETE FROM seo_monitor WHERE slot=2",
                "UPDATE seo_monitor SET slot=2 WHERE slot=1",
                "UPDATE seo_monitor SET slot=1 WHERE slot=0",
            ] {
                sqlx::query(statement)
                    .execute(&mut *tx)
                    .await
                    .map_err(unavailable)?;
            }
        }
        tx.commit().await.map_err(unavailable)?;
        Ok(done)
    }
}
