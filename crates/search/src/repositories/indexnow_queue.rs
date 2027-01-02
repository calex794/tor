//! F-08/S060. Durable URL dedupe, lease fencing and live SEO eligibility.
//! No request session, text, provider token or remote call is stored here.
use super::{
    seo_chapter_candidates::live_guest_chapter_from, seo_chapter_evidence::active_verified_from,
    seo_public_from, PgSearch, SearchError,
};
use crate::domain::{
    indexnow::{IndexNowPath, IndexNowScope, MAX_BATCH},
    seo_urls::{BookUrl, CatalogTopic, ChapterUrl},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexNowClaim {
    pub path: IndexNowPath,
    pub revision: i64,
    pub lease_epoch: i64,
    pub attempts: i64,
    pub public: bool,
}

// Common atomic observation semantics for trusted producers. Baseline
// inserts never overwrite a pending change; identical fingerprints do not
// enqueue on refresh, nor clear an in-flight notification.
pub(super) const UPSERT_PUBLIC: &str = "ON CONFLICT(path) DO UPDATE SET
    public_fingerprint=EXCLUDED.public_fingerprint,
    last_modified_at=EXCLUDED.last_modified_at,
    revision=seo_indexnow_urls.revision+1,
    pending=true,next_attempt_at=clock_timestamp(),attempts=0,lease_until=NULL
    WHERE EXCLUDED.pending AND seo_indexnow_urls.public_fingerprint
                              IS DISTINCT FROM EXCLUDED.public_fingerprint";

struct Gate {
    sql: String,
    id: i64,
    kind: String,
    name: String,
}

fn gate(path: &IndexNowPath, require_evidence: bool) -> Result<Gate, SearchError> {
    let path = path.as_str();
    if let Some(book) = BookUrl::from_exact_path(path) {
        Ok(Gate {
            sql: format!("EXISTS(SELECT 1 {} AND b.id=input.id)", seo_public_from()),
            id: i64::try_from(book.id()).map_err(|_| SearchError::Invalid)?,
            kind: String::new(),
            name: String::new(),
        })
    } else if let Some(chapter) = ChapterUrl::from_exact_path(path) {
        let from = if require_evidence {
            active_verified_from("input.generation")
        } else {
            live_guest_chapter_from("")
        };
        Ok(Gate {
            sql: format!("EXISTS(SELECT 1 {from} AND c.id=input.id)"),
            id: i64::try_from(chapter.id()).map_err(|_| SearchError::Invalid)?,
            kind: String::new(),
            name: String::new(),
        })
    } else {
        let topic = CatalogTopic::from_exact_path(path).ok_or(SearchError::Invalid)?;
        Ok(Gate {
            sql: "public.flow_seo_topic_live(input.kind,input.name)".to_owned(),
            id: 0,
            kind: topic.kind().key().to_owned(),
            name: topic.name().to_owned(),
        })
    }
}

struct CurrentInput<'a> {
    index: usize,
    claim: &'a IndexNowClaim,
    id: i64,
    kind: String,
    name: String,
}

fn valid_batch(claims: &[IndexNowClaim]) -> bool {
    claims.len() <= MAX_BATCH
        && claims
            .iter()
            .map(|claim| claim.path.as_str())
            .collect::<BTreeSet<_>>()
            .len()
            == claims.len()
}

impl PgSearch {
    /// An actual public content fingerprint (not renderer generation,
    /// verified_at, access counters or physical S3 placement) and optional
    /// authoritative change time are supplied by the owning projection.
    /// Baseline observations insert silently; they never overwrite a change.
    /// Newly observed changes become pending only after the live gate passes.
    pub async fn indexnow_observe_public(
        &self,
        path: &IndexNowPath,
        generation: i64,
        fingerprint: [u8; 32],
        modified_epoch: Option<i64>,
        notify: bool,
    ) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some()
            || generation <= 0
            || fingerprint == [0; 32]
            || modified_epoch.is_some_and(|epoch| !(1..=253_402_300_799).contains(&epoch))
        {
            return Err(SearchError::Invalid);
        }
        let gate = gate(path, true)?;
        let sql = format!(
            "WITH input AS (
                SELECT $1::text AS path,$2::bytea AS fingerprint,
                       to_timestamp($3::bigint::double precision) AS modified,
                       $4::bigint AS id,$5::bigint AS generation,
                       $6::text AS kind,$7::text AS name
             )
             INSERT INTO seo_indexnow_urls(path,public_fingerprint,last_modified_at,pending)
             SELECT input.path,input.fingerprint,input.modified,$8
             FROM input WHERE ({}) AND (input.modified IS NULL OR input.modified<=now())
             {UPSERT_PUBLIC}",
            gate.sql
        );
        let result = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(path.as_str())
            .bind(fingerprint.as_slice())
            .bind(modified_epoch)
            .bind(gate.id)
            .bind(generation)
            .bind(gate.kind)
            .bind(gate.name)
            .bind(notify)
            .execute(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }

    /// Only a formerly public URL can become a withdrawal notification.
    /// Loss of a time-limited SSR receipt alone is not a content withdrawal.
    pub async fn indexnow_withdraw(
        &self,
        path: &IndexNowPath,
        generation: i64,
    ) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() || generation <= 0 {
            return Err(SearchError::Invalid);
        }
        let gate = gate(path, false)?;
        let sql = format!(
            "WITH input AS (
                SELECT $1::text AS path,$2::bigint AS id,$3::bigint AS generation,
                       $4::text AS kind,$5::text AS name
             )
             UPDATE seo_indexnow_urls state
             SET public_fingerprint=NULL,last_modified_at=NULL,revision=revision+1,
                 pending=true,next_attempt_at=clock_timestamp(),attempts=0,lease_until=NULL
             FROM input WHERE state.path=input.path AND state.public_fingerprint IS NOT NULL
                 AND NOT ({})",
            gate.sql
        );
        let result = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(path.as_str())
            .bind(gate.id)
            .bind(generation)
            .bind(gate.kind)
            .bind(gate.name)
            .execute(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }

    /// A lease is committed before any network I/O; no held transaction.
    pub async fn indexnow_claim(
        &self,
        scope: IndexNowScope,
        sender_epoch: i64,
        limit: usize,
    ) -> Result<Vec<IndexNowClaim>, SearchError> {
        if self.viewer_digest.is_some()
            || !scope.books_enabled()
            || sender_epoch <= 0
            || !(1..=MAX_BATCH).contains(&limit)
        {
            return Err(SearchError::Invalid);
        }
        let rows: Vec<(String, i64, i64, i64, bool)> = sqlx::query_as(
            "WITH due AS MATERIALIZED (
                SELECT path FROM seo_indexnow_urls
                WHERE pending AND next_attempt_at<=clock_timestamp()
                  AND (lease_until IS NULL OR lease_until<=clock_timestamp())
                  AND ((path LIKE '/books/%' AND $2)
                    OR (path LIKE '/reader/%' AND $3)
                    OR (path LIKE '/catalog?%' AND $4))
                  AND EXISTS(SELECT 1 FROM seo_indexnow_sender
                    WHERE singleton AND lease_epoch=$5 AND lease_until>clock_timestamp())
                ORDER BY next_attempt_at,path LIMIT $1 FOR UPDATE SKIP LOCKED
             )
             UPDATE seo_indexnow_urls state
             SET lease_epoch=lease_epoch+1,attempts=attempts+1,
                 lease_until=clock_timestamp()+interval '60 seconds'
             FROM due WHERE state.path=due.path
             RETURNING state.path,state.revision,state.lease_epoch,state.attempts,
                       state.public_fingerprint IS NOT NULL",
        )
        .bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?)
        .bind(scope.books_enabled())
        .bind(scope.chapter_generation().is_some())
        .bind(scope.topics_enabled())
        .bind(sender_epoch)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter()
            .map(|(path, revision, lease_epoch, attempts, public)| {
                Ok(IndexNowClaim {
                    path: IndexNowPath::parse(&path).ok_or(SearchError::Unavailable)?,
                    revision,
                    lease_epoch,
                    attempts,
                    public,
                })
            })
            .collect()
    }

    /// Single-claim compatibility path shares the batch's live authority.
    pub async fn indexnow_claim_current(
        &self,
        claim: &IndexNowClaim,
        scope: IndexNowScope,
        sender_epoch: i64,
    ) -> Result<bool, SearchError> {
        self.indexnow_claims_current(std::slice::from_ref(claim), scope, sender_epoch)
            .await?
            .pop()
            .ok_or(SearchError::Unavailable)
    }

    /// Check exact leased revisions immediately before submission. At most
    /// four trusted SQL gate shapes (book, verified chapter, withdrawn
    /// chapter, topic), independent of the number of claims in each group.
    /// Results align with input order; a missing or out-of-scope row is false.
    pub async fn indexnow_claims_current(
        &self,
        claims: &[IndexNowClaim],
        scope: IndexNowScope,
        sender_epoch: i64,
    ) -> Result<Vec<bool>, SearchError> {
        if self.viewer_digest.is_some() || sender_epoch <= 0 || !valid_batch(claims) {
            return Err(SearchError::Invalid);
        }
        let mut groups: BTreeMap<String, Vec<CurrentInput<'_>>> = BTreeMap::new();
        let mut current = vec![false; claims.len()];
        for (index, claim) in claims.iter().enumerate() {
            if !scope.allows(&claim.path) {
                continue;
            }
            let gate = gate(&claim.path, claim.public)?;
            groups.entry(gate.sql).or_default().push(CurrentInput {
                index,
                claim,
                id: gate.id,
                kind: gate.kind,
                name: gate.name,
            });
        }
        let generation = scope.chapter_generation().unwrap_or(1);
        for (gate_sql, inputs) in groups {
            let paths: Vec<_> = inputs.iter().map(|row| row.claim.path.as_str()).collect();
            let ids: Vec<_> = inputs.iter().map(|row| row.id).collect();
            let kinds: Vec<_> = inputs.iter().map(|row| row.kind.as_str()).collect();
            let names: Vec<_> = inputs.iter().map(|row| row.name.as_str()).collect();
            let revisions: Vec<_> = inputs.iter().map(|row| row.claim.revision).collect();
            let epochs: Vec<_> = inputs.iter().map(|row| row.claim.lease_epoch).collect();
            let public: Vec<_> = inputs.iter().map(|row| row.claim.public).collect();
            // The SQL fragment comes only from gate(); every identity and
            // fencing value remains a parameter, never interpolated text.
            let sql = format!(
                "WITH input AS (
                    SELECT item.*,$8::bigint AS generation
                    FROM unnest($1::text[],$2::bigint[],$3::text[],$4::text[],
                                $5::bigint[],$6::bigint[],$7::boolean[]) WITH ORDINALITY
                         AS item(path,id,kind,name,revision,lease_epoch,is_public,ordinal)
                 )
                 SELECT input.ordinal FROM input JOIN seo_indexnow_urls state
                   ON state.path=input.path AND state.revision=input.revision
                     AND state.lease_epoch=input.lease_epoch
                 WHERE state.pending AND state.lease_until>clock_timestamp()
                   AND (state.public_fingerprint IS NOT NULL)=input.is_public
                   AND EXISTS(SELECT 1 FROM seo_indexnow_sender
                     WHERE singleton AND lease_epoch=$9 AND lease_until>clock_timestamp())
                   AND ({gate_sql})=input.is_public"
            );
            let ordinals: Vec<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .bind(&paths)
                .bind(&ids)
                .bind(&kinds)
                .bind(&names)
                .bind(&revisions)
                .bind(&epochs)
                .bind(&public)
                .bind(generation)
                .bind(sender_epoch)
                .fetch_all(&self.pool)
                .await
                .map_err(|_| SearchError::Unavailable)?;
            for ordinal in ordinals {
                let input = ordinal
                    .checked_sub(1)
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| inputs.get(index))
                    .ok_or(SearchError::Unavailable)?;
                current[input.index] = true;
            }
        }
        Ok(current)
    }

    /// None means accepted by the provider, NOT indexed.
    pub async fn indexnow_finish(
        &self,
        claim: &IndexNowClaim,
        retry_seconds: Option<i64>,
    ) -> Result<bool, SearchError> {
        Ok(self
            .indexnow_finish_batch(std::slice::from_ref(claim), retry_seconds)
            .await?
            == 1)
    }

    /// Atomically settle matching rows only. A stale revision/expired lease
    /// cannot clear new work. The sender pause is committed independently
    /// before the submitted batch is acknowledged.
    pub async fn indexnow_finish_batch(
        &self,
        claims: &[IndexNowClaim],
        retry_seconds: Option<i64>,
    ) -> Result<usize, SearchError> {
        if self.viewer_digest.is_some()
            || retry_seconds.is_some_and(|seconds| !(60..=86_400).contains(&seconds))
            || !valid_batch(claims)
        {
            return Err(SearchError::Invalid);
        }
        if claims.is_empty() {
            return Ok(0);
        }
        let paths: Vec<_> = claims.iter().map(|claim| claim.path.as_str()).collect();
        let revisions: Vec<_> = claims.iter().map(|claim| claim.revision).collect();
        let epochs: Vec<_> = claims.iter().map(|claim| claim.lease_epoch).collect();
        let result = sqlx::query(
            "UPDATE seo_indexnow_urls state
             SET pending=($4::bigint IS NOT NULL),lease_until=NULL,
                 next_attempt_at=clock_timestamp()+COALESCE($4,0)*interval '1 second',
                 accepted_at=CASE WHEN $4 IS NULL THEN clock_timestamp() ELSE accepted_at END
             FROM unnest($1::text[],$2::bigint[],$3::bigint[])
                  AS input(path,revision,lease_epoch)
             WHERE state.path=input.path AND state.revision=input.revision
               AND state.lease_epoch=input.lease_epoch AND state.pending
               AND state.lease_until>clock_timestamp()",
        )
        .bind(&paths)
        .bind(&revisions)
        .bind(&epochs)
        .bind(retry_seconds)
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let settled =
            usize::try_from(result.rows_affected()).map_err(|_| SearchError::Unavailable)?;
        if settled > claims.len() {
            return Err(SearchError::Unavailable);
        }
        Ok(settled)
    }
}
