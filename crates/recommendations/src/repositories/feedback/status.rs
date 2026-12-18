use super::*;
use sqlx::Row;

impl PgRecommendations {
    pub async fn recent_generations(&self) -> Result<Vec<(String, String, i64)>, FeedbackError> {
        let rows=sqlx::query("SELECT g.id::text,g.status,(SELECT count(*) FROM rec_candidate_edges e WHERE e.generation_id=g.id)::bigint AS edges FROM rec_generations g ORDER BY g.created_at DESC,g.id LIMIT 10")
            .fetch_all(&self.pool).await?;
        rows.into_iter()
            .map(|r| Ok((r.try_get("id")?, r.try_get("status")?, r.try_get("edges")?)))
            .collect()
    }
    /// A public book ID only; no chapter text, rights or storage metadata.
    pub async fn seed_for_chapter(&self, chapter: i64) -> Result<Option<i64>, FeedbackError> {
        if chapter <= 0 {
            return Err(FeedbackError::Invalid);
        }
        // A security-barrier join through rec_public_chapter_links can scan
        // the entire catalogue even for one chapter. Resolve its PK first,
        // then probe the identical public Book authority by the selected ID.
        // Keep the chapter/publication and Book predicates in one snapshot.
        let work = async {
            let mut tx = self
                .pool
                .begin_with(
                    "BEGIN READ ONLY;
                     SET LOCAL statement_timeout='200ms';
                     SET LOCAL lock_timeout='25ms'",
                )
                .await?;
            let book = sqlx::query_scalar(
                "WITH target AS MATERIALIZED (
                   SELECT c.book_id FROM chapters c
                   JOIN chapter_publications p ON p.chapter_id=c.id
                   WHERE c.id=$1 AND c.visibility='public'
                     AND NOT c.admin_hold AND NOT c.is_deleted
                     AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                 )
                 SELECT target.book_id FROM target
                 JOIN LATERAL (
                   SELECT b.id FROM rec_public_books b
                   WHERE b.id=target.book_id OFFSET 0
                 ) visible ON true",
            )
            .bind(chapter)
            .fetch_optional(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok::<_, FeedbackError>(book)
        };
        tokio::time::timeout(std::time::Duration::from_millis(300), work)
            .await
            .map_err(|_| FeedbackError::Unavailable)?
    }
    /// One background refresh per hour at most, retaining the last active generation.
    pub async fn schedule_due_refresh(&self) -> Result<(), FeedbackError> {
        let due:bool=sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM rec_generations WHERE status='building' OR created_at>now()-interval '1 hour')")
            .fetch_one(&self.pool).await?;
        if due {
            self.request_refresh().await?;
        }
        Ok(())
    }
}
