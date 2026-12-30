//! AUTH-READ-02c2a: bounded B event producer and exact G claim fence.
//! This is an internal queue contract, never a public reading capability.
use super::{GuestPrefixTarget, PgGuestPrefix};
use crate::services::authoring::AuthorError;
use serde::Deserialize;
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use tor_contracts::guest_prefix::GUEST_PREFIX_ALGORITHM;

mod producer;
mod source;
pub(crate) use producer::{enqueue_published_guest_prefix, enqueue_published_guest_prefixes};
pub use source::{GuestPrefixSource, GuestPrefixStoredSource};

pub const GUEST_PREFIX_EVENT: &str = "GuestPrefixPrepare";
pub const GUEST_PREFIX_CONSUMER: &str = "guest_prefix_prepare_v1";
const REPAIR_SUFFIX: &str = ":repair:1";

#[derive(Debug, Eq, PartialEq)]
pub struct GuestPrefixQueuedPage {
    pub enqueued: u64,
    pub next_after_chapter_no: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    book_id: i64,
    chapter_id: i64,
    version_id: i64,
    policy_revision: i64,
    algorithm_version: String,
    source_sha256: Option<String>,
}

/// Constructed only from a real, currently leased, exact event in PG.
/// Contains metadata, never source text or a storage credential.
#[derive(Debug)]
pub struct GuestPrefixJob {
    event_id: String,
    epoch: i64,
    target: GuestPrefixTarget,
    payload: Value,
    key: String,
}

impl GuestPrefixJob {
    pub fn target(&self) -> GuestPrefixTarget {
        self.target
    }
}

fn dedupe_key(target: GuestPrefixTarget) -> String {
    format!(
        "guest-prefix:{}:{}:{}:{}:{}",
        target.book_id,
        target.chapter_id,
        target.version_id,
        target.policy_revision,
        GUEST_PREFIX_ALGORITHM
    )
}

fn valid_event_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, ch)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                ch == b'-'
            } else {
                ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()
            }
        })
}

impl PgGuestPrefix {
    /// One bounded advisory sweep page, followed by one bounded insert.
    /// This does not read a body, call S3, claim an event or activate a mode.
    /// Recheck live eligibility before enqueue; the worker checks again.
    /// A valid terminal original may have one separate repair generation.
    pub async fn enqueue_missing_page(
        &self,
        book_id: i64,
        policy_revision: i64,
        after_chapter_no: i32,
        limit: i64,
    ) -> Result<GuestPrefixQueuedPage, AuthorError> {
        let page = self
            .missing_page(book_id, policy_revision, after_chapter_no, limit)
            .await?;
        let chapters: Vec<i64> = page
            .targets
            .iter()
            .map(|target| target.chapter_id)
            .collect();
        let versions: Vec<i64> = page
            .targets
            .iter()
            .map(|target| target.version_id)
            .collect();
        let enqueued = producer::enqueue_targets(
            &self.pool,
            book_id,
            Some(policy_revision),
            &chapters,
            &versions,
            true,
        )
        .await?;
        Ok(GuestPrefixQueuedPage {
            enqueued,
            next_after_chapter_no: page.next_after_chapter_no,
        })
    }

    /// Only a strictly newer book policy revision permanently supersedes
    /// this exact revision-bound event. Holds, unpublished chapters, missing
    /// storage and version-pointer changes are not permanent proof.
    /// The G acknowledgement still requires the live epoch independently.
    pub async fn claimed_policy_superseded(
        &self,
        job: &GuestPrefixJob,
    ) -> Result<bool, AuthorError> {
        sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM outbox_events e
                JOIN books b ON b.id=$6
                WHERE e.id=$1::uuid AND e.lease_epoch=$2 AND e.payload=$3
                  AND e.event_type=$4 AND e.required_consumers=ARRAY[$5::text]
                  AND e.schema_version=1 AND e.aggregate_kind='chapter'
                  AND e.aggregate_id=$7 AND e.dedupe_key=$8
                  AND e.lease_until>clock_timestamp()
                  AND e.delivered_at IS NULL AND e.dead_at IS NULL
                  AND NOT EXISTS(SELECT 1 FROM event_deliveries d
                                 WHERE d.event_id=e.id AND d.consumer=$5)
                  AND b.guest_policy_revision>$9
             )",
        )
        .bind(&job.event_id)
        .bind(job.epoch)
        .bind(&job.payload)
        .bind(GUEST_PREFIX_EVENT)
        .bind(GUEST_PREFIX_CONSUMER)
        .bind(job.target.book_id)
        .bind(job.target.chapter_id)
        .bind(&job.key)
        .bind(job.target.policy_revision)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// Resolve a claim returned by the existing G PgOutbox. This is not
    /// sufficient source authority: the next read must check live B facts.
    pub async fn claimed_job(
        &self,
        event_id: &str,
        epoch: i64,
    ) -> Result<Option<GuestPrefixJob>, AuthorError> {
        if !valid_event_id(event_id) || epoch <= 0 {
            return Err(AuthorError::Invalid);
        }
        let row: Option<(i64, String, Value)> = sqlx::query_as(
            "SELECT e.aggregate_id,e.dedupe_key,e.payload FROM outbox_events e
             WHERE e.id=$1::uuid AND e.lease_epoch=$2 AND e.lease_until>clock_timestamp()
               AND e.event_type=$3 AND e.schema_version=1 AND e.aggregate_kind='chapter'
               AND e.required_consumers=ARRAY[$4::text]
               AND e.delivered_at IS NULL AND e.dead_at IS NULL
               AND NOT EXISTS(SELECT 1 FROM event_deliveries d
                              WHERE d.event_id=e.id AND d.consumer=$4)",
        )
        .bind(event_id)
        .bind(epoch)
        .bind(GUEST_PREFIX_EVENT)
        .bind(GUEST_PREFIX_CONSUMER)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let Some((aggregate_id, key, payload)) = row else {
            return Ok(None);
        };
        // Require the nullable SHA field to be present, not silently omitted.
        if !payload
            .as_object()
            .is_some_and(|fields| fields.len() == 6 && fields.contains_key("source_sha256"))
        {
            return Err(AuthorError::Invalid);
        }
        let decoded: Payload =
            serde_json::from_value(payload.clone()).map_err(|_| AuthorError::Invalid)?;
        let target = GuestPrefixTarget {
            book_id: decoded.book_id,
            chapter_id: decoded.chapter_id,
            version_id: decoded.version_id,
            policy_revision: decoded.policy_revision,
        };
        let valid_hash = decoded.source_sha256.as_ref().is_none_or(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
        });
        let original_key = dedupe_key(target);
        let valid_key = key == original_key || key == format!("{original_key}{REPAIR_SUFFIX}");
        if target.book_id <= 0
            || target.chapter_id <= 0
            || target.version_id <= 0
            || target.policy_revision <= 0
            || target.chapter_id != aggregate_id
            || decoded.algorithm_version != GUEST_PREFIX_ALGORITHM
            || !valid_hash
            || !valid_key
        {
            return Err(AuthorError::Invalid);
        }
        Ok(Some(GuestPrefixJob {
            event_id: event_id.to_owned(),
            epoch,
            target,
            payload,
            key,
        }))
    }
}

/// Called after the book and exact publication locks, and again just before
/// COMMIT. While held, another G claim/retry/ack cannot change this epoch.
pub(super) async fn lock_live_claim(
    tx: &mut Transaction<'_, Postgres>,
    job: &GuestPrefixJob,
    source_hash: &[u8; 32],
) -> Result<(), AuthorError> {
    let current: Option<String> = sqlx::query_scalar(
        "SELECT e.id::text FROM outbox_events e
         WHERE e.id=$1::uuid AND e.lease_epoch=$2 AND e.payload=$3
           AND e.event_type=$4 AND e.required_consumers=ARRAY[$5::text]
           AND e.schema_version=1 AND e.aggregate_kind='chapter' AND e.aggregate_id=$6
           AND e.dedupe_key=$7 AND e.lease_until>clock_timestamp()
           AND e.delivered_at IS NULL AND e.dead_at IS NULL
           AND (e.payload->>'source_sha256' IS NULL
                OR e.payload->>'source_sha256'=encode($8::bytea,'hex'))
           AND NOT EXISTS(SELECT 1 FROM event_deliveries d
                          WHERE d.event_id=e.id AND d.consumer=$5)
         FOR UPDATE",
    )
    .bind(&job.event_id)
    .bind(job.epoch)
    .bind(&job.payload)
    .bind(GUEST_PREFIX_EVENT)
    .bind(GUEST_PREFIX_CONSUMER)
    .bind(job.target.chapter_id)
    .bind(&job.key)
    .bind(source_hash.as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if current.is_none() {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}
