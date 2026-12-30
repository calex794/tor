//! Group claims per session/window and session/edition under the parent locks.
use super::{Claim, ExposureError, Postgres, Transaction};

pub(super) async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    claims: &[Claim],
    now: i64,
) -> Result<(u64, u64), ExposureError> {
    let sid: Vec<_> = claims.iter().map(|c| c.sid).collect();
    let window: Vec<_> = claims.iter().map(|c| c.window).collect();
    let edition: Vec<_> = claims.iter().map(|c| c.edition).collect();
    let foreground: Vec<_> = claims.iter().map(|c| c.foreground).collect();
    let engaged: Vec<_> = claims.iter().map(|c| c.engaged).collect();
    let segments: Vec<_> = claims.iter().map(|c| c.segments).collect();
    // Count distinct *new* editions over the entire batch before any upsert.
    // At capacity an existing edition may still receive more coverage.
    if segments.iter().any(|bits| *bits != 0) {
        let full: bool = sqlx::query_scalar(
            "WITH extra AS (
               SELECT DISTINCT sid,edition FROM unnest($1::bigint[],$2::bigint[],$3::integer[])
                 AS src(sid,edition,segments)
               WHERE segments<>0 AND NOT EXISTS (
                 SELECT 1 FROM public.flow_reading_editions e
                 WHERE e.sid=src.sid AND e.edition=src.edition)
             ) SELECT EXISTS(
               SELECT 1 FROM extra x GROUP BY x.sid
               HAVING count(*)+(SELECT count(*) FROM public.flow_reading_editions e
                                 WHERE e.sid=x.sid)>512)",
        )
        .bind(&sid)
        .bind(&edition)
        .bind(&segments)
        .fetch_one(&mut **tx)
        .await?;
        if full {
            return Err(ExposureError::Capacity);
        }
    }
    let (time, progress): (i64, i64) = sqlx::query_as(
        "WITH t AS (
           INSERT INTO public.flow_reading_time AS prev(sid,window_slot,foreground,engaged)
           SELECT sid,window_slot,bit_or(foreground),bit_or(engaged)
           FROM unnest($1::bigint[],$2::bigint[],$3::integer[],$4::integer[])
             AS src(sid,window_slot,foreground,engaged)
           WHERE foreground<>0 GROUP BY sid,window_slot ORDER BY sid,window_slot
           ON CONFLICT(sid,window_slot) DO UPDATE SET
             foreground=prev.foreground | EXCLUDED.foreground,
             engaged=prev.engaged | EXCLUDED.engaged
           WHERE (EXCLUDED.foreground & ~prev.foreground)<>0
              OR (EXCLUDED.engaged & ~prev.engaged)<>0
           RETURNING sid
         ), p AS (
           INSERT INTO public.flow_reading_editions AS prev(sid,edition,segments)
           SELECT sid,edition,bit_or(segments)
           FROM unnest($1::bigint[],$5::bigint[],$6::integer[])
             AS src(sid,edition,segments)
           WHERE segments<>0 GROUP BY sid,edition ORDER BY sid,edition
           ON CONFLICT(sid,edition) DO UPDATE SET segments=prev.segments | EXCLUDED.segments
           WHERE (EXCLUDED.segments & ~prev.segments)<>0
           RETURNING sid
         ), touched AS (
           UPDATE public.flow_reading_sessions SET last_seen=$7
           WHERE sid IN (SELECT sid FROM t UNION SELECT sid FROM p) AND last_seen<$7
         ) SELECT (SELECT count(*) FROM t), (SELECT count(*) FROM p)",
    )
    .bind(&sid)
    .bind(&window)
    .bind(&foreground)
    .bind(&engaged)
    .bind(&edition)
    .bind(&segments)
    .bind(now)
    .fetch_one(&mut **tx)
    .await?;
    Ok((super::unsigned(time)?, super::unsigned(progress)?))
}
