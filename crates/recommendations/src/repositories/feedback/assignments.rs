use super::discovery::ACTOR_DISCOVERY_CTE;
use super::*;
use crate::domain::feedback::{book_id, token_digest, Feed, Surface, MAX_ITEMS};
use crate::services::feedback::{new_ticket, validate_actor};
use sqlx::Row;

impl PgRecommendations {
    /// Session-bound, opaque server assignments; a token never grants reading rights.
    pub async fn issue_tickets(
        &self,
        actor: i64,
        session: &[u8; 32],
        surface: Surface,
        mut feed: Feed,
    ) -> Result<Feed, FeedbackError> {
        validate_actor(actor)?;
        if feed.items.len() > MAX_ITEMS {
            return Err(FeedbackError::Invalid);
        }
        if feed.items.is_empty() {
            return Ok(feed);
        }
        let mut tx = self.pool.begin().await?;
        let subject = lock_subject(&mut tx, actor).await?;
        let used: i64 = sqlx::query_scalar("SELECT count(*) FROM rec_assignments WHERE subject_id=$1::uuid AND created_at>now()-interval '1 day'")
            .bind(&subject).fetch_one(&mut *tx).await?;
        crate::domain::feedback::check_daily_assignment_budget(used, feed.items.len())?;
        let mut kept = Vec::with_capacity(feed.items.len());
        for (index, mut item) in feed.items.into_iter().enumerate() {
            let position = i16::try_from(index + 1).map_err(|_| FeedbackError::Invalid)?;
            let book = book_id(&item.book_id)?;
            let ticket = new_ticket()?;
            let digest = token_digest(&ticket)?;
            let sql = format!(
                "{ACTOR_DISCOVERY_CTE} INSERT INTO rec_assignments(
                    subject_id,session_digest,ticket_digest,book_id,surface,source,reason,
                    position,generation_id,algorithm_version)
                 SELECT $2::uuid,$3,$4,$5,$6,$7,$8,$9,$10::uuid,$11
                 WHERE EXISTS(SELECT 1 FROM rec_actor_books WHERE id=$5)
                   AND NOT EXISTS(SELECT 1 FROM rec_book_preferences WHERE user_id=$1 AND book_id=$5 AND hidden AND expires_at>now())
                 RETURNING id::text"
            );
            // SQL text interpolates only the static ACTOR_DISCOVERY_CTE; values stay bound.
            let inserted: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .bind(actor)
                .bind(&subject)
                .bind(session.as_slice())
                .bind(digest.as_slice())
                .bind(book)
                .bind(surface.as_str())
                .bind(&item.source)
                .bind(&item.reason)
                .bind(position)
                .bind(feed.generation_id.as_deref())
                .bind(item.algorithm_version)
                .fetch_optional(&mut *tx)
                .await?;
            if inserted.is_some() {
                item.ticket = Some(ticket);
                kept.push(item);
            }
        }
        feed.items = kept;
        tx.commit().await?;
        Ok(feed)
    }

    pub async fn activate(
        &self,
        actor: i64,
        session: &[u8; 32],
        ticket: &str,
    ) -> Result<i64, FeedbackError> {
        validate_actor(actor)?;
        let digest = token_digest(ticket)?;
        let mut tx = self.pool.begin().await?;
        let subject = lock_subject(&mut tx, actor).await?;
        let sql = format!(
            "{ACTOR_DISCOVERY_CTE} UPDATE rec_assignments a SET clicked_at=COALESCE(a.clicked_at,now())
             WHERE a.ticket_digest=$2 AND a.subject_id=$3::uuid AND a.session_digest=$4
               AND a.expires_at>now()
               AND EXISTS(SELECT 1 FROM rec_actor_books b WHERE b.id=a.book_id)
               AND NOT EXISTS(SELECT 1 FROM rec_book_preferences f WHERE f.user_id=$1 AND f.book_id=a.book_id AND f.hidden AND f.expires_at>now())
             RETURNING a.id::text,a.book_id"
        );
        // SQL text interpolates only the static ACTOR_DISCOVERY_CTE; values stay bound.
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(actor)
            .bind(digest.as_slice())
            .bind(&subject)
            .bind(session.as_slice())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(FeedbackError::NotFound)?;
        let assignment: String = row.try_get("id")?;
        let book: i64 = row.try_get("book_id")?;
        sqlx::query("INSERT INTO rec_attribution_events(assignment_id,kind,occurred_at,trust) SELECT id,'click',clicked_at,'server_navigation' FROM rec_assignments WHERE id=$1::uuid ON CONFLICT(assignment_id,kind) DO NOTHING")
            .bind(&assignment).execute(&mut *tx).await?;
        dirty(&mut tx, &assignment).await?;
        tx.commit().await?;
        Ok(book)
    }

    /// Called ONLY after the public book handler resolved the actual book (200).
    pub async fn record_book_open(
        &self,
        actor: i64,
        session: &[u8; 32],
        book: i64,
    ) -> Result<(), FeedbackError> {
        self.record_book_open_with_flow(actor, session, book)
            .await?;
        Ok(())
    }

    /// Returns only the proof from the actual session-bound navigation write.
    /// FLOW rechecks its subject, book, click time and current consent epoch.
    pub async fn record_book_open_with_flow(
        &self,
        actor: i64,
        session: &[u8; 32],
        book: i64,
    ) -> Result<Option<String>, FeedbackError> {
        validate_actor(actor)?;
        validate_actor(book)?;
        let mut tx = self.pool.begin().await?;
        let subject = lock_subject(&mut tx, actor).await?;
        let sql = format!(
            "{ACTOR_DISCOVERY_CTE} SELECT id::text FROM rec_assignments
             WHERE subject_id=$2::uuid AND session_digest=$3 AND book_id=$4
               AND clicked_at>now()-interval '15 minutes'
               AND EXISTS(SELECT 1 FROM rec_actor_books WHERE id=$4)
             ORDER BY clicked_at DESC,id ASC LIMIT 1 FOR UPDATE"
        );
        // SQL text interpolates only the static ACTOR_DISCOVERY_CTE; values stay bound.
        let id: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(actor)
            .bind(&subject)
            .bind(session.as_slice())
            .bind(book)
            .fetch_optional(&mut *tx)
            .await?;
        if let Some(id) = id.as_deref() {
            sqlx::query("UPDATE rec_assignments SET book_opened_at=COALESCE(book_opened_at,now()) WHERE id=$1::uuid")
                .bind(id).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO rec_attribution_events(assignment_id,kind,occurred_at,trust) SELECT id,'book_opened',book_opened_at,'server_navigation' FROM rec_assignments WHERE id=$1::uuid ON CONFLICT(assignment_id,kind) DO NOTHING")
                .bind(id).execute(&mut *tx).await?;
            dirty(&mut tx, id).await?;
        }
        let proof = if let Some(id) = id.as_deref() {
            sqlx::query_scalar(
                "SELECT a.id::text FROM rec_assignments a JOIN rec_subjects s ON s.subject_id=a.subject_id
                 WHERE a.id=$1::uuid AND s.flow_epoch IS NOT NULL AND a.clicked_at>=s.flow_enabled_at",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
        } else {
            None
        };
        tx.commit().await?;
        Ok(proof)
    }
}
