//! Authenticated FLOW V3 admission. The issuer alone creates sessions and
//! grants. Neither a client tag nor a login alone can create a reading scope.
use super::{clock, epoch_fence, fixed, ExposureError, PgFlowEngine, PgRow, Postgres, Transaction};
use crate::domain::flow_engine::reading_session::{
    grant::{Grant, GrantKeyring, GrantRecord, ReadingSource, Scope, Tag},
    transport::SignedFrame,
    FRAME_BYTES,
};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::collections::{BTreeMap, BTreeSet};

mod catalog_snapshot;
pub use catalog_snapshot::ReadingCatalogueSnapshot;
mod duration;
pub use duration::{
    BookReadingReport, DurationCounts, DurationFilter, DurationItem, DurationReport, DurationView,
    ReadingPresence,
};
mod home_presence;
mod issuer;
mod lifecycle;
mod project;
mod quality;
mod report;
pub use report::{ReadingSessionDay, ReadingSessionReport};

const MAX_BATCH: usize = 256;
const MAX_RECEIPTS: usize = 64;

struct Admission {
    sid: i64,
    edition: i64,
    grant: Grant,
    source: ReadingSource,
    installed: bool,
    receipts: Vec<u8>,
    dirty: bool,
}

struct Claim {
    sid: i64,
    edition: i64,
    window: i64,
    foreground: i32,
    engaged: i32,
    segments: i32,
}

// Only a lock timeout before the first write is automatically retryable.
// Never infer rollback from a failed commit or a transport timeout.
fn session_lock_error(error: sqlx::Error) -> ExposureError {
    if error
        .as_database_error()
        .and_then(|database| database.code())
        .as_deref()
        == Some("55P03")
    {
        ExposureError::Contended
    } else {
        ExposureError::Unavailable
    }
}

fn unsigned(value: i64) -> Result<u64, ExposureError> {
    u64::try_from(value).map_err(|_| ExposureError::Unavailable)
}

fn row_source(row: &PgRow) -> Result<ReadingSource, ExposureError> {
    ReadingSource::from_code(row.try_get("source")?).ok_or(ExposureError::Forbidden)
}

fn restore_grant(row: &PgRow, epoch: i64, binding: Tag) -> Result<Grant, ExposureError> {
    let sid = row.try_get("sid")?;
    let edition = row.try_get("edition")?;
    // Never store the binding. A different live login reconstructs
    // different HMAC input and cannot authenticate even an exact replay.
    let scope = Scope {
        session_id: unsigned(sid)?,
        edition_id: unsigned(edition)?,
        epoch: unsigned(epoch)?,
        binding: row_source(row)?.binding(binding),
        session_started_at: unsigned(row.try_get("started_at")?)?,
    };
    Grant::restore(GrantRecord {
        scope,
        key_id: u32::try_from(row.try_get::<i64, _>("key_id")?)
            .map_err(|_| ExposureError::Unavailable)?,
        issued_at: unsigned(row.try_get("issued_at")?)?,
        expires_at: unsigned(row.try_get("expires_at")?)?,
    })
    .ok_or(ExposureError::Forbidden)
}

impl Admission {
    fn restore(
        row: &PgRow,
        epoch: i64,
        binding: Tag,
        now: i64,
        guest: bool,
    ) -> Result<Self, ExposureError> {
        let source = row_source(row)?;
        if source.guest() != guest || row.try_get::<bool, _>("guest")? != guest {
            return Err(ExposureError::Forbidden);
        }
        if row.try_get::<i64, _>("epoch")? != epoch {
            return Err(ExposureError::Forbidden);
        }
        if row.try_get::<Option<i64>, _>("closed_at")?.is_some()
            || now >= row.try_get::<i64, _>("due_at")?
        {
            return Err(ExposureError::Expired);
        }
        if now < row.try_get::<i64, _>("last_seen")? {
            return Err(ExposureError::TooEarly);
        }
        let sid = row.try_get("sid")?;
        let edition = row.try_get("edition")?;
        let grant = restore_grant(row, epoch, binding)?;
        Ok(Self {
            sid,
            edition,
            grant,
            source,
            installed: row.try_get("installed")?,
            receipts: row
                .try_get::<Option<Vec<u8>>, _>("frames")?
                .unwrap_or_default(),
            dirty: false,
        })
    }

    fn accept(
        &mut self,
        keys: &GrantKeyring,
        packet: &SignedFrame,
        now: u64,
    ) -> Result<Option<Claim>, ExposureError> {
        let bytes = packet.frame.encode();
        let (saved, remainder) = self.receipts.as_chunks::<FRAME_BYTES>();
        if !remainder.is_empty() {
            return Err(ExposureError::Unavailable);
        }
        if saved.contains(&bytes) {
            keys.authenticate(self.grant, &packet.tag)
                .ok_or(ExposureError::Forbidden)?;
            return Ok(None);
        }
        if now >= self.grant.expires_at() {
            return Err(ExposureError::Expired);
        }
        let frame = keys
            .admit(
                self.grant,
                &packet.tag,
                self.grant.record().scope,
                now,
                &bytes,
            )
            .ok_or(ExposureError::Forbidden)?;
        if self.receipts.len() >= MAX_RECEIPTS * FRAME_BYTES {
            return Err(ExposureError::Capacity);
        }
        self.receipts.extend_from_slice(&bytes);
        self.dirty = true;
        let (window, foreground, engaged, segments) = frame.parts();
        Ok(Some(Claim {
            sid: self.sid,
            edition: self.edition,
            window: i64::try_from(window).map_err(|_| ExposureError::Invalid)?,
            foreground: i32::try_from(foreground).map_err(|_| ExposureError::Invalid)?,
            engaged: i32::try_from(engaged).map_err(|_| ExposureError::Invalid)?,
            segments: i32::from(segments),
        }))
    }
}

impl PgFlowEngine {
    /// All-or-nothing for already authenticated callers sharing one live
    /// binding. Returns changed time and edition rows, not a count of reads.
    pub async fn append_reading_batch(
        &self,
        keys: &GrantKeyring,
        binding: Tag,
        epoch: i64,
        packets: &[SignedFrame],
    ) -> Result<(u64, u64), ExposureError> {
        self.append_scoped_reading_batch(keys, binding, epoch, packets, false)
            .await
    }

    pub async fn append_scoped_reading_batch(
        &self,
        keys: &GrantKeyring,
        binding: Tag,
        epoch: i64,
        packets: &[SignedFrame],
        guest: bool,
    ) -> Result<(u64, u64), ExposureError> {
        if packets.is_empty() || packets.len() > MAX_BATCH {
            return Err(ExposureError::Invalid);
        }
        let digests: Vec<Vec<u8>> = packets
            .iter()
            .map(|p| Sha256::digest(p.tag).to_vec())
            .collect();
        let mut tx = self.transaction().await?;
        epoch_fence(&mut tx, Some(epoch), false).await?;
        // Issuance, revocation, writers and the closer serialize on these
        // rows. Read immutable grants again with a fresh READ COMMITTED
        // snapshot after the locks, limited to exactly the locked parents.
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT sid FROM public.flow_reading_sessions WHERE sid IN
              (SELECT sid FROM public.flow_reading_grants WHERE digest=ANY($1::bytea[]))
             ORDER BY sid FOR UPDATE",
        )
        .bind(&digests)
        .fetch_all(&mut *tx)
        .await
        .map_err(session_lock_error)?;
        if ids.is_empty() {
            return Err(ExposureError::Forbidden);
        }
        let rows = sqlx::query(
            "SELECT g.digest,g.sid,g.edition,g.key_id,g.issued_at,g.expires_at,
                    s.epoch,s.started_at,s.last_seen,s.due_at,s.closed_at,r.frames,g.source,s.guest,
                    s.issuance_slot IS NOT NULL AS installed
             FROM public.flow_reading_grants g
             JOIN public.flow_reading_sessions s ON s.sid=g.sid
             LEFT JOIN public.flow_reading_receipts r ON r.digest=g.digest
             WHERE g.digest=ANY($1::bytea[]) AND g.sid=ANY($2::bigint[])",
        )
        .bind(&digests)
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await?;
        let now = clock(&mut tx).await? / 1000;
        let mut grants = BTreeMap::<Tag, Admission>::new();
        for row in rows {
            grants.insert(
                fixed(&row, "digest")?,
                Admission::restore(&row, epoch, binding, now, guest)?,
            );
        }
        let mut claims = Vec::with_capacity(packets.len());
        let mut scopes = BTreeSet::new();
        for (packet, digest) in packets.iter().zip(&digests) {
            let grant = grants
                .get_mut(digest.as_slice())
                .ok_or(ExposureError::Forbidden)?;
            if let Some(claim) = grant.accept(keys, packet, unsigned(now)?)? {
                if grant.installed {
                    scopes.insert((claim.edition, grant.source.code()));
                }
                claims.push(claim);
            }
        }
        // Reauthorize every distinct newly claimed current edition before
        // changing masks or receipts, even during a still-valid grant.
        // Exact committed replays need no new publication authority. The
        // non-issued rows exist only in the privileged storage fixtures;
        // the application role cannot create such a session or grant.
        if !scopes.is_empty() {
            let (editions, sources): (Vec<i64>, Vec<i16>) = scopes.into_iter().unzip();
            let allowed: bool = sqlx::query_scalar(
                "SELECT coalesce(bool_and(public.flow_reading_scope(edition,$3,source)),false)
                 FROM unnest($1::bigint[],$2::smallint[]) AS e(edition,source)",
            )
            .bind(editions)
            .bind(sources)
            .bind(binding.as_slice())
            .fetch_one(&mut *tx)
            .await?;
            if !allowed {
                return Err(ExposureError::Forbidden);
            }
        }
        let mut changed = (0, 0);
        if !claims.is_empty() {
            changed = project::apply(&mut tx, &claims, now).await?;
            save_receipts(&mut tx, grants).await?;
        }
        epoch_fence(&mut tx, Some(epoch), true).await?;
        tx.commit().await?;
        Ok(changed)
    }
}

async fn save_receipts(
    tx: &mut Transaction<'_, Postgres>,
    grants: BTreeMap<Tag, Admission>,
) -> Result<(), ExposureError> {
    let (keys, frames): (Vec<_>, Vec<_>) = grants
        .into_iter()
        .filter(|(_, g)| g.dirty)
        .map(|(key, g)| (key.to_vec(), g.receipts))
        .unzip();
    sqlx::query(
        "INSERT INTO public.flow_reading_receipts(digest,frames)
         SELECT * FROM unnest($1::bytea[], $2::bytea[])
         ON CONFLICT(digest) DO UPDATE SET frames=EXCLUDED.frames",
    )
    .bind(keys)
    .bind(frames)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
