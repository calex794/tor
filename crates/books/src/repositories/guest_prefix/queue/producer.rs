//! Shared bounded producer for exact publications and catalog reconciliation.
use super::{GUEST_PREFIX_CONSUMER, GUEST_PREFIX_EVENT, REPAIR_SUFFIX};
use crate::services::authoring::AuthorError;
use sqlx::{PgExecutor, Postgres, Transaction};
use tor_contracts::guest_prefix::GUEST_PREFIX_ALGORITHM;

/// Called after the current FREE publication becomes visible, inside its
/// existing B transaction. No worker, source read, or secondary connection.
pub(crate) async fn enqueue_published_guest_prefix(
    tx: &mut Transaction<'_, Postgres>,
    book_id: i64,
    chapter_id: i64,
    version_id: i64,
) -> Result<(), AuthorError> {
    enqueue_published_guest_prefixes(tx, book_id, &[chapter_id], &[version_id]).await
}

/// The same live eligibility checks for one bounded import batch.
pub(crate) async fn enqueue_published_guest_prefixes(
    tx: &mut Transaction<'_, Postgres>,
    book_id: i64,
    chapters: &[i64],
    versions: &[i64],
) -> Result<(), AuthorError> {
    enqueue_targets(&mut **tx, book_id, None, chapters, versions, false).await?;
    Ok(())
}

/// The sweep supplies a captured policy revision and at most 64 targets.
/// A publication supplies exactly one target and the live revision.
/// Only the sweep may create a repair generation.
pub(super) async fn enqueue_targets<'e>(
    executor: impl PgExecutor<'e>,
    book_id: i64,
    policy_revision: Option<i64>,
    chapters: &[i64],
    versions: &[i64],
    allow_repair: bool,
) -> Result<u64, AuthorError> {
    if chapters.is_empty() {
        return Ok(0);
    }
    Ok(sqlx::query(
        "INSERT INTO outbox_events
               (event_type,schema_version,aggregate_kind,aggregate_id,
                dedupe_key,payload,required_consumers)
             SELECT $6,1,'chapter',c.id,
                CASE WHEN original.id IS NULL THEN candidate.event_key
                     ELSE candidate.event_key || $8::text END,
                candidate.payload,
                ARRAY[$7::text]
             FROM unnest($3::bigint[],$4::bigint[]) AS t(chapter_id,version_id)
             JOIN chapters c ON c.id=t.chapter_id
             JOIN books b ON b.id=c.book_id
             JOIN chapter_publications p ON p.chapter_id=c.id AND p.version_id=t.version_id
             JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
             LEFT JOIN chapter_version_guest_prefixes g
               ON g.chapter_id=c.id AND g.version_id=v.id AND g.algorithm_version=$5
             CROSS JOIN LATERAL (
                SELECT 'guest-prefix:' || b.id::text || ':' || c.id::text || ':' ||
                       v.id::text || ':' || b.guest_policy_revision::text || ':' ||
                       $5::text AS event_key,
                       jsonb_build_object(
                           'book_id',b.id,'chapter_id',c.id,'version_id',v.id,
                           'policy_revision',b.guest_policy_revision,
                           'algorithm_version',$5::text,
                           'source_sha256',encode(v.content_sha256,'hex')) AS payload
             ) candidate
             LEFT JOIN outbox_events original ON original.dedupe_key=candidate.event_key
             LEFT JOIN outbox_events repair
               ON repair.dedupe_key=candidate.event_key || $8::text
             WHERE b.id=$1 AND ($2::bigint IS NULL OR b.guest_policy_revision=$2)
               AND b.guest_policy_revision>0
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic' AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND c.chapter_no>b.guest_open_through_chapter_no
               AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL
                    OR c.reader_released_at<=clock_timestamp())
               AND g.version_id IS NULL AND repair.id IS NULL
               AND (
                   original.id IS NULL OR ($9::boolean AND
                       original.event_type=$6 AND original.schema_version=1
                       AND original.aggregate_kind='chapter' AND original.aggregate_id=c.id
                       AND original.required_consumers=ARRAY[$7::text]
                       AND original.lease_until IS NULL
                       AND (original.payload-'source_sha256')=
                           (candidate.payload-'source_sha256')
                       AND (jsonb_typeof(original.payload->'source_sha256')='null'
                            OR (jsonb_typeof(original.payload->'source_sha256')='string'
                                AND (original.payload->>'source_sha256') ~ '^[0-9a-f]{64}$'))
                       AND (
                           (original.delivered_at IS NULL AND original.attempts>=12
                            AND original.dead_at<=clock_timestamp()-interval '1 hour'
                            AND NOT EXISTS(SELECT 1 FROM event_deliveries d
                                           WHERE d.event_id=original.id))
                           OR
                           (original.dead_at IS NULL
                            AND original.delivered_at<=clock_timestamp()-interval '1 hour'
                            AND EXISTS(SELECT 1 FROM event_deliveries d
                                       WHERE d.event_id=original.id AND d.consumer=$7))
                       )
                   )
               )
             ON CONFLICT(dedupe_key) DO NOTHING",
    )
    .bind(book_id)
    .bind(policy_revision)
    .bind(chapters)
    .bind(versions)
    .bind(GUEST_PREFIX_ALGORITHM)
    .bind(GUEST_PREFIX_EVENT)
    .bind(GUEST_PREFIX_CONSUMER)
    .bind(REPAIR_SUFFIX)
    .bind(allow_repair)
    .execute(executor)
    .await
    .map_err(|_| AuthorError::Unavailable)?
    .rows_affected())
}
