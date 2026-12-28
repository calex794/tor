//! Recent per-edition admitted evidence; never infer book activity from
//! session-wide last_seen or grant issuance alone.
use super::{ExposureError, PgFlowEngine};
use crate::domain::flow_engine::reading_session::{ReadingFrame, FRAME_BYTES};
use std::collections::{BTreeMap, BTreeSet};

const MAX_RECEIPTS: usize = 4096;

fn engaged_in_window(bytes: &[u8], until_slot: u64) -> Result<bool, ExposureError> {
    let (frames, tail) = bytes.as_chunks::<FRAME_BYTES>();
    if !tail.is_empty() || frames.len() > 64 {
        return Err(ExposureError::Unavailable);
    }
    let lower = until_slot.saturating_sub(10);
    let mut engaged = false;
    for bytes in frames {
        let frame = ReadingFrame::decode(bytes).ok_or(ExposureError::Unavailable)?;
        let (start, _, mask, _) = frame.parts();
        for bit in 0..30 {
            if mask & (1_u32 << bit) != 0 && (lower..until_slot).contains(&(start + bit)) {
                engaged = true;
            }
        }
    }
    Ok(engaged)
}

impl PgFlowEngine {
    /// Background-only, exact counts of distinct *observed sessions*, not
    /// unique people. Five minutes of completed 30s slots. Retains no
    /// account, login, grant or session identifiers in the returned snapshot.
    pub async fn home_active_sessions(&self) -> Result<Vec<(u64, u64)>, ExposureError> {
        tokio::time::timeout(std::time::Duration::from_secs(2), self.home_active_inner())
            .await
            .map_err(|_| ExposureError::Unavailable)?
    }

    async fn home_active_inner(&self) -> Result<Vec<(u64, u64)>, ExposureError> {
        let mut tx = self.transaction().await?;
        let now = super::clock(&mut tx).await? / 1000;
        let until_slot = u64::try_from(now / 30).map_err(|_| ExposureError::Unavailable)?;
        let rows: Vec<(i64, i64, Vec<u8>)> = sqlx::query_as(
            "SELECT c.book_id,s.sid,r.frames
             FROM public.flow_reading_sessions s
             JOIN public.flow_observation_epochs epoch ON epoch.epoch=s.epoch
             JOIN public.flow_reading_grants g ON g.sid=s.sid
             JOIN public.flow_reading_receipts r ON r.digest=g.digest
             JOIN chapter_versions v ON v.id=g.edition
             JOIN chapters c ON c.id=v.chapter_id
             JOIN chapter_publications p ON p.chapter_id=c.id AND p.version_id=v.id
             JOIN books b ON b.id=c.book_id
             WHERE s.closed_at IS NULL AND s.last_seen >= $1-330 AND s.due_at>$1
               AND NOT epoch.retired AND epoch.lease_until_ms>$1*1000
               AND epoch.confirmed_ms >= $1*1000-120000
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             LIMIT $2",
        )
        .bind(now)
        .bind((MAX_RECEIPTS + 1) as i64)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        if rows.len() > MAX_RECEIPTS {
            return Err(ExposureError::Capacity);
        }
        let mut seen = BTreeSet::new();
        let mut counts = BTreeMap::<u64, u64>::new();
        for (book, session, frames) in rows {
            if engaged_in_window(&frames, until_slot)? && seen.insert((book, session)) {
                let book = u64::try_from(book).map_err(|_| ExposureError::Unavailable)?;
                *counts.entry(book).or_default() += 1;
            }
        }
        let mut result = counts.into_iter().collect::<Vec<_>>();
        result.sort_unstable_by_key(|&(book, count)| std::cmp::Reverse((count, book)));
        result.truncate(512);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_completed_engaged_slots_in_window_count() {
        let bytes = ReadingFrame::new(30, 1 << 19, 1 << 19, 0).unwrap().encode();
        assert!(!engaged_in_window(&bytes, 49).unwrap());
        assert!(engaged_in_window(&bytes, 50).unwrap());
        assert!(engaged_in_window(&bytes, 59).unwrap());
        assert!(!engaged_in_window(&bytes, 60).unwrap());
        let idle = ReadingFrame::new(30, 1 << 19, 0, 0).unwrap().encode();
        assert!(!engaged_in_window(&idle, 50).unwrap());
        assert!(engaged_in_window(&bytes[..18], 50).is_err());
    }
}
