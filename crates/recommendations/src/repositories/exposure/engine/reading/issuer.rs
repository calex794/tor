//! One active session per login and epoch. An offer is not an entitlement. The database
//! checks the live publication and login even on idempotent retries.
use super::{
    clock, epoch_fence, fixed, restore_grant, row_source, unsigned, ExposureError, GrantKeyring,
    PgFlowEngine, PgRow, Postgres, Row, Scope, Sha256, Tag, Transaction,
};
use crate::domain::flow_engine::reading_session::grant::{GrantReply, GrantRequest, ReadingSource};
use sha2::Digest;

mod link;

const RENEW_BEFORE: u64 = 120;

async fn latest(
    tx: &mut Transaction<'_, Postgres>,
    sid: i64,
    edition: i64,
    source: ReadingSource,
) -> Result<Option<PgRow>, ExposureError> {
    Ok(sqlx::query(
        "SELECT g.sid,g.edition,g.digest,g.key_id,g.issued_at,g.expires_at,
                s.epoch,s.started_at,s.last_seen,s.closed_at,s.due_at,g.source,s.guest
         FROM public.flow_reading_sessions s
         JOIN public.flow_reading_grants g ON g.sid=s.sid
         WHERE s.sid=$1 ORDER BY (g.edition=$2 AND g.source=$3) DESC,g.ordinal DESC LIMIT 1",
    )
    .bind(sid)
    .bind(edition)
    .bind(source.code())
    .fetch_optional(&mut **tx)
    .await?)
}

async fn lock_grant(
    tx: &mut Transaction<'_, Postgres>,
    keys: &GrantKeyring,
    binding: Tag,
    tag: Tag,
    guest: bool,
) -> Result<PgRow, ExposureError> {
    let digest = Sha256::digest(tag).to_vec();
    let sid: i64 = sqlx::query_scalar(
        "SELECT sid FROM public.flow_reading_sessions
         WHERE sid=(SELECT sid FROM public.flow_reading_grants WHERE digest=$1)
           AND issuance_slot IS NOT NULL FOR UPDATE",
    )
    .bind(&digest)
    .fetch_optional(&mut **tx)
    .await
    .map_err(super::session_lock_error)?
    .ok_or(ExposureError::Forbidden)?;
    let row = sqlx::query(
        "SELECT g.sid,g.edition,g.key_id,g.issued_at,g.expires_at,s.epoch,s.started_at,g.source,s.guest
         FROM public.flow_reading_sessions s
         JOIN public.flow_reading_grants g ON g.sid=s.sid
         WHERE s.sid=$1 AND g.digest=$2",
    )
    .bind(sid)
    .bind(digest)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(ExposureError::Forbidden)?;
    if row_source(&row)?.guest() != guest || row.try_get::<bool, _>("guest")? != guest {
        return Err(ExposureError::Forbidden);
    }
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
        self.reading_permission_scoped(keys, binding, epoch, request, false)
            .await
    }

    pub async fn reading_permission_scoped(
        &self,
        keys: &GrantKeyring,
        binding: Tag,
        epoch: Option<i64>,
        request: GrantRequest,
        guest: bool,
    ) -> Result<Option<GrantReply>, ExposureError> {
        let mut tx = self.transaction().await?;
        // A retired epoch or expired grant may not block withdrawal.
        if let GrantRequest::Forget(tag) = request {
            lock_grant(&mut tx, keys, binding, tag, guest).await?;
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
        let (sid, edition, source, new_link) = match request {
            GrantRequest::Start(offer) => {
                let now = clock(&mut tx).await? / 1000;
                let (nonce, edition, rendered, source) = keys
                    .verify_offer_for(&offer, epoch, binding, now, guest)
                    .ok_or(ExposureError::Forbidden)?;
                let key = keys
                    .reading_link(binding, epoch)
                    .ok_or(ExposureError::Unavailable)?;
                let (sid, link) = link::open(&mut tx, key, nonce, rendered).await?;
                (sid, edition, source, link)
            }
            GrantRequest::Renew(tag) => {
                let row = lock_grant(&mut tx, keys, binding, tag, guest).await?;
                if row.try_get::<i64, _>("epoch")? != epoch {
                    return Err(ExposureError::Forbidden);
                }
                let now = clock(&mut tx).await? / 1000;
                if now >= row.try_get::<i64, _>("expires_at")? {
                    return Err(ExposureError::Expired);
                }
                (
                    row.try_get("sid")?,
                    row.try_get("edition")?,
                    row_source(&row)?,
                    None,
                )
            }
            GrantRequest::Forget(_) => return Err(ExposureError::Invalid),
        };
        let server_time_ms = clock(&mut tx).await?;
        let now = server_time_ms / 1000;
        let mut prior = None;
        let (tag, grant) = if new_link.is_some() {
            let scope = Scope {
                session_id: unsigned(sid)?,
                edition_id: unsigned(edition)?,
                epoch: unsigned(epoch)?,
                binding: source.binding(binding),
                session_started_at: unsigned(now)?,
            };
            keys.issue(scope, unsigned(now)?)
                .ok_or(ExposureError::Forbidden)?
        } else {
            let row = latest(&mut tx, sid, edition, source)
                .await?
                .ok_or(ExposureError::Forbidden)?;
            if row.try_get::<i64, _>("epoch")? != epoch {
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
            let target = unsigned(edition)?;
            if now < record.issued_at {
                return Err(ExposureError::TooEarly);
            }
            if record.scope.edition_id == target
                && row_source(&row)? == source
                && now < record.expires_at
                && (record.expires_at - now > RENEW_BEFORE
                    || record.expires_at == record.scope.session_started_at + 86400)
            {
                (previous_tag, old)
            } else {
                let scope = Scope {
                    edition_id: target,
                    binding: source.binding(binding),
                    ..record.scope
                };
                keys.issue(scope, now).ok_or(ExposureError::Expired)?
            }
        };
        let record = grant.record();
        let status: i32 = sqlx::query_scalar(
            "SELECT public.flow_reading_issue_scoped($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
        )
        .bind(sid)
        .bind(epoch)
        .bind(edition)
        .bind(binding.as_slice())
        .bind(prior)
        .bind(Sha256::digest(tag).to_vec())
        .bind(i64::from(record.key_id))
        .bind(i64::try_from(record.issued_at).map_err(|_| ExposureError::Unavailable)?)
        .bind(i64::try_from(record.expires_at).map_err(|_| ExposureError::Unavailable)?)
        .bind(source.code())
        .fetch_one(&mut *tx)
        .await?;
        match status {
            1 => {}
            -1 => return Err(ExposureError::Capacity),
            -2 => return Err(ExposureError::Expired),
            _ => return Err(ExposureError::Forbidden),
        }
        if let Some(link) = new_link {
            link.save(&mut tx, sid).await?;
        }
        epoch_fence(&mut tx, Some(epoch), true).await?;
        tx.commit().await?;
        Ok(Some(GrantReply {
            server_time_ms: unsigned(server_time_ms)?,
            tag,
            issued_at: record.issued_at,
            expires_at: record.expires_at,
        }))
    }
}
