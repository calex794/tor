//! Close idle/hard-expired sessions once. The existing compact worker also
//! deletes bounded batches of raw evidence 72 hours after finalization.
use super::{clock, ExposureError, PgFlowEngine};

const BATCH: i64 = 32;
const DETAIL_SECONDS: i64 = 72 * 3600;

impl PgFlowEngine {
    pub async fn reading_available(&self) -> bool {
        let probe = sqlx::query_scalar::<_, bool>(
            "SELECT to_regclass('public.flow_reading_live') IS NOT NULL
             AND to_regprocedure('public.flow_reading_current_free(bigint,bytea)') IS NOT NULL
             AND to_regprocedure('public.flow_reading_scope(bigint,bytea,smallint)') IS NOT NULL
             AND (SELECT count(*)=5 FROM public._sqlx_migrations
                  WHERE version BETWEEN 202999212255 AND 202999212259 AND success)",
        )
        .fetch_one(&self.pool);
        matches!(
            tokio::time::timeout(std::time::Duration::from_millis(300), probe).await,
            Ok(Ok(true))
        )
    }

    /// Returns counts of closed sessions and erased detail trees. A locked
    /// row is skipped until a later sweep. Empty work is not a drain proof.
    pub async fn maintain_reading_sessions(&self) -> Result<(u64, u64), ExposureError> {
        let mut tx = self.transaction().await?;
        let now = clock(&mut tx).await? / 1000;
        // A separate statement gives the rollup a fresh snapshot after
        // locking, including masks from a writer that just committed.
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT sid FROM public.flow_reading_sessions
             WHERE closed_at IS NULL AND due_at <= $1
             ORDER BY due_at,sid LIMIT $2 FOR UPDATE SKIP LOCKED",
        )
        .bind(now)
        .bind(BATCH)
        .fetch_all(&mut *tx)
        .await?;
        let mut closed = 0;
        if !ids.is_empty() {
            closed = sqlx::query_scalar(
                "WITH closed AS (
                   UPDATE public.flow_reading_sessions SET closed_at=$1,quality_pending=true
                   WHERE sid=ANY($2::bigint[]) RETURNING sid,closed_at,guest
                 ), rollup AS (
                   INSERT INTO public.flow_reading_daily AS prev
                     (close_day,sessions,foreground_slots,engaged_slots,edition_count,segment_bits,
                      guest_sessions,guest_foreground_slots,guest_engaged_slots,guest_edition_count,guest_segment_bits)
                   SELECT closed_at/86400,count(*),
                     coalesce(sum(t.foreground),0)::bigint,coalesce(sum(t.engaged),0)::bigint,
                     coalesce(sum(p.editions),0)::bigint,coalesce(sum(p.segments),0)::bigint,
                     count(*) FILTER (WHERE c.guest),
                     coalesce(sum(t.foreground) FILTER (WHERE c.guest),0)::bigint,
                     coalesce(sum(t.engaged) FILTER (WHERE c.guest),0)::bigint,
                     coalesce(sum(p.editions) FILTER (WHERE c.guest),0)::bigint,
                     coalesce(sum(p.segments) FILTER (WHERE c.guest),0)::bigint
                   FROM closed c
                   LEFT JOIN LATERAL (
                     SELECT sum(bit_count(foreground::bit(32))) AS foreground,
                            sum(bit_count(engaged::bit(32))) AS engaged
                     FROM public.flow_reading_time WHERE sid=c.sid
                   ) t ON true
                   LEFT JOIN LATERAL (
                     SELECT count(*) AS editions,sum(bit_count(segments::bit(32))) AS segments
                     FROM public.flow_reading_editions WHERE sid=c.sid
                   ) p ON true
                   GROUP BY closed_at/86400
                   ON CONFLICT(close_day) DO UPDATE SET
                     sessions=prev.sessions+EXCLUDED.sessions,
                     foreground_slots=prev.foreground_slots+EXCLUDED.foreground_slots,
                     engaged_slots=prev.engaged_slots+EXCLUDED.engaged_slots,
                     edition_count=prev.edition_count+EXCLUDED.edition_count,
                     segment_bits=prev.segment_bits+EXCLUDED.segment_bits,
                     guest_sessions=prev.guest_sessions+EXCLUDED.guest_sessions,
                     guest_foreground_slots=prev.guest_foreground_slots+EXCLUDED.guest_foreground_slots,
                     guest_engaged_slots=prev.guest_engaged_slots+EXCLUDED.guest_engaged_slots,
                     guest_edition_count=prev.guest_edition_count+EXCLUDED.guest_edition_count,
                     guest_segment_bits=prev.guest_segment_bits+EXCLUDED.guest_segment_bits
                 ) SELECT count(*) FROM closed",
            )
            .bind(now)
            .bind(&ids)
            .fetch_one(&mut *tx)
            .await?;
        }
        // A closed link rejects outstanding render offers for their 120s
        // lifetime. Erase it separately from the retained anonymous detail.
        sqlx::query(
            "DELETE FROM public.flow_reading_live WHERE sid IN
               (SELECT sid FROM public.flow_reading_live WHERE unlink_at <= $1
                ORDER BY unlink_at,sid LIMIT $2 FOR UPDATE SKIP LOCKED)",
        )
        .bind(now)
        .bind(BATCH)
        .execute(&mut *tx)
        .await?;
        let removed = sqlx::query(
            "WITH candidates AS (
               SELECT sid FROM public.flow_reading_sessions
               WHERE closed_at <= $1 ORDER BY closed_at,sid
               LIMIT $2 FOR UPDATE SKIP LOCKED
             ) DELETE FROM public.flow_reading_sessions s USING candidates c WHERE s.sid=c.sid",
        )
        .bind(now - DETAIL_SECONDS)
        .bind(BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok((super::unsigned(closed)?, removed))
    }
}
