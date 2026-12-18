//! One opt-in per render. An offer is not an entitlement. The database
//! checks the live publication and login even on idempotent retries.
use super::{
    clock, epoch_fence, fixed, restore_grant, unsigned, ExposureError, GrantKeyring, PgFlowEngine,
    PgRow, Postgres, Row, Scope, Sha256, Tag, Transaction,
};
use crate::domain::flow_engine::reading_session::grant::{GrantReply, GrantRequest};
use sha2::Digest;

const RENEW_BEFORE: u64 = 120;

async fn latest(
    tx: &mut Transaction<'_, Postgres>,
    sid: i64,
) -> Result<Option<PgRow>, ExposureError> {
    Ok(sqlx::query(
        "SELECT g.sid,g.edition,g.digest,g.key_id,g.issued_at,g.expires_at,
                s.epoch,s.started_at,s.last_seen,s.closed_at,s.due_at
         FROM public.flow_reading_sessions s
         JOIN public.flow_reading_grants g ON g.sid=s.sid
         WHERE s.sid=$1 ORDER BY g.ordinal DESC LIMIT 1",
    )
    .bind(sid)
    .fetch_optional(&mut **tx)
    .await?)
}

async fn lock_grant(
    tx: &mut Transaction<'_, Postgres>,
    keys: &GrantKeyring,
    binding: Tag,
    tag: Tag,
) -> Result<PgRow, ExposureError> {
    let digest = Sha256::digest(tag).to_vec();
    let sid: i64 = sqlx::query_scalar(
        "SELECT sid FROM public.flow_reading_sessions
         WHERE sid=(SELECT sid FROM public.flow_reading_grants WHERE digest=$1)
           AND issuance_slot IS NOT NULL FOR UPDATE",
    )
    .bind(&digest)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ExposureError::Forbidden)?;
    let row = sqlx::query(
        "SELECT g.sid,g.edition,g.key_id,g.issued_at,g.expires_at,s.epoch,s.started_at
         FROM public.flow_reading_sessions s
         JOIN public.flow_reading_grants g ON g.sid=s.sid
         WHERE s.sid=$1 AND g.digest=$2",
    )
    .bind(sid)
    .bind(digest)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ExposureError::Forbidden)?;
    let grant = restore_grant(&row, row.try_get("epoch")?, binding)?;
    keys.authenticate(grant, &tag)
        .ok_or(ExposureError::Forbidden)?;
    Ok(row)
}

impl PgFlowEngine {
    pub async fn reading_permission(
        &self,
        keys: &GrantKeyring,
        binding: Tag,
        epoch: Option<i64>,
        request: GrantRequest,
    ) -> Result<Option<GrantReply>, ExposureError> {
        let mut tx = self.transaction().await?;
        // A retired epoch or expired grant may not block withdrawal.
        if let GrantRequest::Forget(tag) = request {
            lock_grant(&mut tx, keys, binding, tag).await?;
            let erased: bool = sqlx::query_scalar("SELECT public.flow_reading_forget($1)")
                .bind(Sha256::digest(tag).to_vec())
                .fetch_one(&mut *tx)
                .await?;
            if !erased {
                return Err(ExposureError::Forbidden);
            }
            tx.commit().await?;
            return Ok(None);
        }
        let epoch = epoch.ok_or(ExposureError::Unavailable)?;
        epoch_fence(&mut tx, Some(epoch), false).await?;
        let (sid, edition, initial) = match request {
            GrantRequest::Start(offer) => {
                let now = clock(&mut tx).await? / 1000;
                let (sid, edition) = keys
                    .verify_offer(&offer, epoch, binding, now)
                    .ok_or(ExposureError::Forbidden)?;
                // Serialize duplicate starts even before the parent exists.
                sqlx::query("SELECT pg_advisory_xact_lock($1::bigint)")
                    .bind(-sid)
                    .execute(&mut *tx)
                    .await?;
                let initial = sqlx::query_scalar::<_, i64>(
                    "SELECT sid FROM public.flow_reading_sessions WHERE sid=$1 FOR UPDATE",
                )
                .bind(sid)
                .fetch_optional(&mut *tx)
                .await?
                .is_none();
                (sid, edition, initial)
            }
            GrantRequest::Renew(tag) => {
                let row = lock_grant(&mut tx, keys, binding, tag).await?;
                if row.try_get::<i64, _>("epoch")? != epoch {
                    return Err(ExposureError::Forbidden);
                }
                let now = clock(&mut tx).await? / 1000;
                if now >= row.try_get::<i64, _>("expires_at")? {
                    return Err(ExposureError::Expired);
                }
                (row.try_get("sid")?, row.try_get("edition")?, false)
            }
            GrantRequest::Forget(_) => return Err(ExposureError::Invalid),
        };
        let now = clock(&mut tx).await? / 1000;
        let mut prior = None;
        let (tag, grant) = if initial {
            let scope = Scope {
                session_id: unsigned(sid)?,
                edition_id: unsigned(edition)?,
                epoch: unsigned(epoch)?,
                binding,
                session_started_at: unsigned(now)?,
            };
            keys.issue(scope, unsigned(now)?)
                .ok_or(ExposureError::Forbidden)?
        } else {
            let row = latest(&mut tx, sid)
                .await?
                .ok_or(ExposureError::Forbidden)?;
            if row.try_get::<i64, _>("epoch")? != epoch
                || row.try_get::<i64, _>("edition")? != edition
            {
                return Err(ExposureError::Forbidden);
            }
            let old = restore_grant(&row, epoch, binding)?;
            let previous_tag = keys.reproduce(old).ok_or(ExposureError::Forbidden)?;
            let digest: Tag = fixed(&row, "digest")?;
            if Sha256::digest(previous_tag)[..] != digest {
                return Err(ExposureError::Forbidden);
            }
            prior = Some(digest.to_vec());
            let record = old.record();
            let now = unsigned(now)?;
            if !(record.issued_at..record.expires_at).contains(&now) {
                return Err(ExposureError::Expired);
            }
            if record.expires_at - now > RENEW_BEFORE
                || record.expires_at == record.scope.session_started_at + 86400
            {
                (previous_tag, old)
            } else {
                keys.issue(record.scope, now)
                    .ok_or(ExposureError::Forbidden)?
            }
        };
        let record = grant.record();
        let status: i32 =
            sqlx::query_scalar("SELECT public.flow_reading_issue($1,$2,$3,$4,$5,$6,$7,$8,$9)")
                .bind(sid)
                .bind(epoch)
                .bind(edition)
                .bind(binding.as_slice())
                .bind(prior)
                .bind(Sha256::digest(tag).to_vec())
                .bind(i64::from(record.key_id))
                .bind(i64::try_from(record.issued_at).map_err(|_| ExposureError::Unavailable)?)
                .bind(i64::try_from(record.expires_at).map_err(|_| ExposureError::Unavailable)?)
                .fetch_one(&mut *tx)
                .await?;
        match status {
            1 => {}
            -1 => return Err(ExposureError::Capacity),
            -2 => return Err(ExposureError::Expired),
            _ => return Err(ExposureError::Forbidden),
        }
        epoch_fence(&mut tx, Some(epoch), true).await?;
        tx.commit().await?;
        Ok(Some(GrantReply {
            tag,
            issued_at: record.issued_at,
            expires_at: record.expires_at,
        }))
    }
}
