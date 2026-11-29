//! Durable, single-catalog sweep cursor. A lost lease cannot advance it.
use super::{GuestPrefixSweepCursor, PgGuestPrefix};
use crate::services::authoring::AuthorError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuestPrefixCheckpointOutcome {
    Idle,
    Advanced { enqueued: u64, pass_complete: bool },
    Stale,
}

impl PgGuestPrefix {
    pub async fn probe_sweep_checkpoint(&self) -> Result<(), AuthorError> {
        let present: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM guest_prefix_sweep_checkpoint WHERE singleton)",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if !present {
            return Err(AuthorError::Unavailable);
        }
        Ok(())
    }

    /// The checkpoint transaction ends before discovery or enqueue. A crash
    /// after enqueue but before advancing repeats the same deduplicated page.
    /// No connection is held between operations or during S3 work.
    pub async fn checkpoint_sweep_step(
        &self,
    ) -> Result<GuestPrefixCheckpointOutcome, AuthorError> {
        let claim: Option<(i64, i64, i32, i64)> = sqlx::query_as(
            "UPDATE guest_prefix_sweep_checkpoint
             SET lease_epoch=lease_epoch+1,
                 lease_until=clock_timestamp()+interval '30 seconds'
             WHERE singleton AND next_step_at<=clock_timestamp()
               AND (lease_until IS NULL OR lease_until<=clock_timestamp())
             RETURNING book_id,policy_revision,after_chapter_no,lease_epoch",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let Some((book_id, revision, after_chapter_no, epoch)) = claim else {
            return Ok(GuestPrefixCheckpointOutcome::Idle);
        };
        let cursor = if revision == 0 {
            GuestPrefixSweepCursor::Books {
                after_book_id: book_id,
            }
        } else {
            GuestPrefixSweepCursor::Chapters {
                book_id,
                policy_revision: revision,
                after_chapter_no,
            }
        };
        // Any failure preserves the previous cursor; the lease expires.
        let step = self.sweep_step(cursor).await?;
        let (book, revision, chapter, pass_complete) = match step.next {
            Some(GuestPrefixSweepCursor::Books { after_book_id }) => {
                (after_book_id, 0, 0, false)
            }
            Some(GuestPrefixSweepCursor::Chapters {
                book_id,
                policy_revision,
                after_chapter_no,
            }) => (book_id, policy_revision, after_chapter_no, false),
            None => (0, 0, 0, true),
        };
        let changed = sqlx::query(
            "UPDATE guest_prefix_sweep_checkpoint
             SET book_id=$2,policy_revision=$3,after_chapter_no=$4,lease_until=NULL,
                 next_step_at=clock_timestamp()+CASE WHEN $5
                     THEN interval '60 seconds' ELSE interval '1 second' END
             WHERE singleton AND lease_epoch=$1 AND lease_until>clock_timestamp()",
        )
        .bind(epoch)
        .bind(book)
        .bind(revision)
        .bind(chapter)
        .bind(pass_complete)
        .execute(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if changed.rows_affected() != 1 {
            return Ok(GuestPrefixCheckpointOutcome::Stale);
        }
        Ok(GuestPrefixCheckpointOutcome::Advanced {
            enqueued: step.enqueued,
            pass_complete,
        })
    }
}
