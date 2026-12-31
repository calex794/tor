//! Durable recipient-scoped team notices, committed with the admission fact.
use super::{TeamError, db_error};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};

pub(super) fn invite_reference(hash: &[u8]) -> String {
    format!("{:x}", Sha256::digest(hash))
}

/// No email, team name, raw invite token, or original token digest is queued.
/// Repeated requests for the same source fact do not produce new bells.
pub(super) async fn queue(
    tx: &mut Transaction<'_, Postgres>,
    kind: &str,
    team: i64,
    actor: i64,
    recipient: i64,
    source_ref: &str,
) -> Result<(), TeamError> {
    sqlx::query(
        "INSERT INTO outbox_events
         (event_type,schema_version,aggregate_kind,aggregate_id,dedupe_key,payload,required_consumers)
         VALUES($1,1,'translation_team',$2,
                'tor-team:' || $1 || ':' || $2::text || ':' || $5,
                jsonb_build_object('actor_user_id',$3::bigint,'recipient_user_id',$4::bigint,
                                   'object_id',$2::bigint,'source_ref',$5::text),
                ARRAY['user_notifications']::text[])
         ON CONFLICT(dedupe_key) DO NOTHING",
    )
    .bind(kind)
    .bind(team)
    .bind(actor)
    .bind(recipient)
    .bind(source_ref)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}
