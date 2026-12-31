//! AUTH-READ-04c2a: store exact, disposable chapter SSR evidence.
//! F does not authorize text or read S3. H must verify actual full delivery
//! and rendering first. No table entry alone can authorize indexing.
use super::{
    seo_chapter_candidates::{live_guest_chapter_from, SeoChapterCandidate},
    PgSearch, SearchError,
};

// Metadata only. The body presence bit distinguishes PG from migrated
// bodyless editions without fetching or hashing text in a sitemap scan.
// Placement fields are immutable generation facts; a pointer/seal change
// makes an existing receipt stale even if the edition SHA is unchanged.
const SOURCE_JOINS: &str = "
    LEFT JOIN free_edition_active_storage a
      ON a.chapter_id=c.id AND a.version_id=v.id
    LEFT JOIN free_edition_storage_generations g
      ON g.chapter_id=a.chapter_id AND g.version_id=a.version_id
     AND g.generation=a.generation
    LEFT JOIN free_storage_packs pack ON pack.id=g.pack_id
    LEFT JOIN free_chapter_storage_objects s3
      ON s3.chapter_id=c.id AND s3.version_id=v.id
    LEFT JOIN d001_free_single_admission_gates admission
      ON admission.chapter_id=c.id AND admission.version_id=v.id";

// The full encrypted join is needed for exact evidence writes, not for
// every row of the dense legacy PACK catalog. The same join fragment is
// evaluated inside a correlated scalar expression only for encrypted editions.
const ENCRYPTED_SOURCE_JOINS: &str = "
    LEFT JOIN storage_objects cipher
      ON v.body_markdown IS NULL AND a.generation IS NULL
     AND s3.chapter_id IS NULL AND cipher.id=v.storage_object_id
    LEFT JOIN chapter_encrypted_release_events released
      ON cipher.id IS NOT NULL AND released.chapter_id=c.id
     AND released.version_id=v.id AND released.storage_object_id=cipher.id
    LEFT JOIN chapter_reader_manifests manifest
      ON cipher.id IS NOT NULL AND manifest.chapter_id=c.id
     AND manifest.version_id=v.id AND manifest.storage_object_id=cipher.id";

const LEGACY_FACT_ARRAY: &str = "jsonb_build_array(
    b.id,c.id,v.id,c.chapter_no,b.guest_policy_revision,
    b.guest_read_mode,b.guest_open_through_chapter_no,b.guest_preview_percent,
    b.seo_index_owner,b.shadow_enabled,
    v.body_markdown IS NOT NULL,encode(v.content_sha256,'hex'),
    a.generation,g.placement_kind,g.pack_id,encode(g.content_sha256,'hex'),
    g.size_bytes,g.frame_offset,g.frame_bytes,
    pack.bucket,pack.object_key,encode(pack.pack_sha256,'hex'),
    encode(pack.manifest_sha256,'hex'),
    s3.bucket,encode(s3.sha256,'hex'),s3.size_bytes,
    admission.chapter_id IS NOT NULL,admission.sealed_at IS NOT NULL
)";

const ENCRYPTED_FACT_ARRAY: &str = "jsonb_build_array('drop-u-encrypted-single-v1',c.edit_revision,
        v.storage_object_id,cipher.id,cipher.state,cipher.object_kind,cipher.codec,
        cipher.bucket,cipher.object_key,cipher.size_bytes,
        encode(cipher.sha256_ciphertext,'hex'),encode(cipher.plaintext_sha256,'hex'),
        encode(cipher.object_nonce,'hex'),encode(cipher.object_aad,'hex'),cipher.kek_id,
        cipher.verified_at IS NOT NULL,cipher.attached_at IS NOT NULL,
        released.version_id,manifest.parser_schema,encode(manifest.content_sha256,'hex'),
        EXISTS(SELECT 1 FROM chapter_version_assets image
                WHERE image.chapter_id=c.id AND image.version_id=v.id))";

// Append selection facts only for a registered selector. Generation-zero
// canonical SINGLE and legacy fingerprints remain byte-for-byte unchanged.
// The selector PK bounds this lookup to one exact edition; no PACK body or
// catalog scan is necessary, and ABA reselecting the same PACK changes it.
const ENCRYPTED_SELECTION_FACT_ARRAY: &str = "COALESCE((
    SELECT jsonb_build_array('drop-u-encrypted-selection-v1',
        selection.generation,selection.object_id,selection.pack_id)
    FROM encrypted_edition_placement_selection selection
    WHERE selection.chapter_id=c.id AND selection.version_id=v.id
),'[]'::jsonb)";

// CASE short-circuits encrypted registry/release/manifest/asset/selector
// lookups for legacy rows. A one-row seed preserves the original LEFT JOIN
// null semantics, including missing encrypted facts. Multiple matches fail closed.
fn fact_hash() -> String {
    format!(
        "sha256(convert_to((CASE WHEN v.body_markdown IS NULL
              AND a.generation IS NULL AND s3.chapter_id IS NULL
              AND v.storage_object_id IS NOT NULL
            THEN {LEGACY_FACT_ARRAY} || (
                SELECT {ENCRYPTED_FACT_ARRAY} || {ENCRYPTED_SELECTION_FACT_ARRAY}
                FROM (VALUES (1)) AS seed(dummy)
                {ENCRYPTED_SOURCE_JOINS}
            ) ELSE {LEGACY_FACT_ARRAY} END)::text,'UTF8'))"
    )
}

/// An exact F candidate plus an opaque fingerprint of current source facts.
/// Neither the source location nor text is exposed by this type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoDeliveryIdentity {
    pub candidate: SeoChapterCandidate,
    pub fact_sha256: [u8; 32],
}

/// Trusted renderer input, never a request-deserialized payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoDeliveryEvidence {
    pub identity: SeoDeliveryIdentity,
    pub body_sha256: [u8; 32],
    pub body_bytes: i32,
}

/// A bounded sweep uses a fixed high-water mark until it wraps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoEvidenceWindow {
    pub render_generation: i64,
    pub after: u64,
    pub through: u64,
}

/// A step advances only through the first due candidate, or through the
/// scanned page if none is due. No source body or location is returned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoEvidenceScan {
    pub next_after: u64,
    pub chapter_id: Option<u64>,
}

/// Sitemap metadata from the same anonymous, live verified edition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoSitemapChapter {
    pub candidate: SeoChapterCandidate,
    pub last_modified_epoch: Option<i64>,
}

// The semantic publication clock is independent from source-proof refresh.
pub(super) const CHAPTER_LASTMOD: &str = "CASE WHEN p.seo_content_changed_at IS NOT NULL THEN
        GREATEST(p.seo_content_changed_at,c.seo_reader_changed_at,
                 b.seo_reader_changed_at,c.reader_released_at)
     END";

type IdentityRow = (i64, i64, i64, i64, Vec<u8>);
type SitemapChapterRow = (i64, i64, i64, i64, Vec<u8>, Option<i64>);

fn decode(row: IdentityRow) -> Result<SeoDeliveryIdentity, SearchError> {
    let (chapter, book, version, revision, facts) = row;
    if chapter <= 0 || book <= 0 || version <= 0 || revision < 0 {
        return Err(SearchError::Unavailable);
    }
    Ok(SeoDeliveryIdentity {
        candidate: SeoChapterCandidate {
            chapter_id: u64::try_from(chapter).map_err(|_| SearchError::Unavailable)?,
            book_id: u64::try_from(book).map_err(|_| SearchError::Unavailable)?,
            version_id: u64::try_from(version).map_err(|_| SearchError::Unavailable)?,
            policy_revision: revision,
        },
        fact_sha256: facts.try_into().map_err(|_| SearchError::Unavailable)?,
    })
}

impl PgSearch {
    /// Capture an indexed primary-key high-water mark for one sweep.
    pub async fn seo_evidence_high_water(&self) -> Result<u64, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        let max: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id),0) FROM chapters")
            .fetch_one(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        u64::try_from(max).map_err(|_| SearchError::Unavailable)
    }

    /// Examine at most 32 existing chapter IDs before applying live gates.
    /// Fresh matching receipts need no full-text or provider work. A due
    /// receipt is advisory; H must prove the current delivery again.
    pub async fn seo_evidence_refresh_scan(
        &self,
        window: SeoEvidenceWindow,
    ) -> Result<SeoEvidenceScan, SearchError> {
        let after = i64::try_from(window.after).map_err(|_| SearchError::Invalid)?;
        let through = i64::try_from(window.through).map_err(|_| SearchError::Invalid)?;
        if self.viewer_digest.is_some() || window.render_generation <= 0 || after > through {
            return Err(SearchError::Invalid);
        }
        let fact_hash = fact_hash();
        let joins = format!(
            "JOIN scanned ON scanned.id=c.id
             {SOURCE_JOINS}
             LEFT JOIN seo_chapter_delivery_evidence evidence
               ON evidence.render_generation=$1 AND evidence.chapter_id=c.id"
        );
        let sql = format!(
            "WITH scanned AS MATERIALIZED (
                 SELECT id FROM chapters WHERE id>$2 AND id<=$3 ORDER BY id LIMIT 32
             ), due AS MATERIALIZED (
                 SELECT c.id {}
                   AND (evidence.chapter_id IS NULL
                     OR evidence.book_id<>b.id OR evidence.version_id<>v.id
                     OR evidence.policy_revision<>b.guest_policy_revision
                     OR evidence.fact_sha256 IS DISTINCT FROM {fact_hash}
                     OR evidence.verified_at<now()-interval '3 days'
                     OR evidence.verified_at>now())
                 ORDER BY c.id LIMIT 1
             )
             SELECT (SELECT id FROM due),
                    COALESCE((SELECT id FROM due),(SELECT MAX(id) FROM scanned),$3)",
            live_guest_chapter_from(&joins)
        );
        let (due, next): (Option<i64>, i64) = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(window.render_generation)
            .bind(after)
            .bind(through)
            .fetch_one(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        Ok(SeoEvidenceScan {
            next_after: u64::try_from(next).map_err(|_| SearchError::Unavailable)?,
            chapter_id: due
                .map(u64::try_from)
                .transpose()
                .map_err(|_| SearchError::Unavailable)?,
        })
    }

    /// Capture before actual source retrieval and compare after verification.
    pub async fn seo_delivery_identity(
        &self,
        chapter_id: u64,
    ) -> Result<Option<SeoDeliveryIdentity>, SearchError> {
        let id = i64::try_from(chapter_id).map_err(|_| SearchError::Invalid)?;
        if self.viewer_digest.is_some() || id <= 0 {
            return Err(SearchError::Invalid);
        }
        let fact_hash = fact_hash();
        let sql = format!(
            "SELECT c.id,b.id,v.id,b.guest_policy_revision,{fact_hash}
             {} AND c.id=$1",
            live_guest_chapter_from(SOURCE_JOINS)
        );
        let row: Option<IdentityRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        row.map(decode).transpose()
    }

    /// Recheck live facts in the write statement. The trusted H caller must
    /// already have rendered this exact full source. Legacy PG bytes are
    /// hashed only on this individual evidence write, never in the map.
    /// For encrypted SINGLE the trusted H renderer proves exact plaintext
    /// size and SHA after authenticated decompression. The registry stores
    /// ciphertext size, not plaintext size; never compare those two sizes.
    pub async fn record_seo_delivery_evidence(
        &self,
        render_generation: i64,
        evidence: SeoDeliveryEvidence,
    ) -> Result<bool, SearchError> {
        let c = evidence.identity.candidate;
        let chapter = i64::try_from(c.chapter_id).map_err(|_| SearchError::Invalid)?;
        let book = i64::try_from(c.book_id).map_err(|_| SearchError::Invalid)?;
        let version = i64::try_from(c.version_id).map_err(|_| SearchError::Invalid)?;
        if self.viewer_digest.is_some()
            || render_generation <= 0
            || chapter <= 0
            || book <= 0
            || version <= 0
            || c.policy_revision < 0
            || !(1..=200_000).contains(&evidence.body_bytes)
            || evidence.body_sha256 == [0; 32]
        {
            return Err(SearchError::Invalid);
        }
        let fact_hash = fact_hash();
        let joins = format!("{SOURCE_JOINS}{ENCRYPTED_SOURCE_JOINS}");
        let sql = format!(
            "INSERT INTO seo_chapter_delivery_evidence(
                 render_generation,chapter_id,book_id,version_id,policy_revision,
                 fact_sha256,body_sha256,body_bytes)
             SELECT $1,c.id,b.id,v.id,b.guest_policy_revision,$6,$7,$8
             {}
               AND c.id=$2 AND b.id=$3 AND v.id=$4 AND b.guest_policy_revision=$5
               AND {fact_hash}=$6
               AND CASE WHEN v.body_markdown IS NOT NULL THEN
                    octet_length(v.body_markdown)=$8
                    AND sha256(convert_to(v.body_markdown,'UTF8'))=$7
                    AND (v.content_sha256 IS NULL OR v.content_sha256=$7)
                 ELSE v.content_sha256=$7
                    AND CASE WHEN g.placement_kind='pack' THEN g.size_bytes=$8
                             WHEN s3.chapter_id IS NOT NULL THEN s3.size_bytes=$8
                             ELSE a.generation IS NULL
                               AND cipher.id IS NOT NULL
                               AND cipher.state='attached' AND cipher.object_kind='chapter'
                               AND cipher.codec='gzip'
                               AND cipher.plaintext_sha256=$7
                               AND cipher.verified_at IS NOT NULL AND cipher.attached_at IS NOT NULL
                               AND released.version_id=v.id
                               AND manifest.content_sha256=$7 AND manifest.parser_schema=1
                               AND NOT EXISTS(SELECT 1 FROM chapter_version_assets image
                                 WHERE image.chapter_id=c.id AND image.version_id=v.id)
                         END
                 END
             ON CONFLICT (render_generation,chapter_id) DO UPDATE SET
                 book_id=EXCLUDED.book_id,version_id=EXCLUDED.version_id,
                 policy_revision=EXCLUDED.policy_revision,fact_sha256=EXCLUDED.fact_sha256,
                 body_sha256=EXCLUDED.body_sha256,body_bytes=EXCLUDED.body_bytes,
                 verified_at=EXCLUDED.verified_at
             WHERE seo_chapter_delivery_evidence.verified_at<=EXCLUDED.verified_at",
            live_guest_chapter_from(&joins)
        );
        let result = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(render_generation)
            .bind(chapter)
            .bind(book)
            .bind(version)
            .bind(c.policy_revision)
            .bind(evidence.identity.fact_sha256.as_slice())
            .bind(evidence.body_sha256.as_slice())
            .bind(evidence.body_bytes)
            .execute(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }

    /// Prune only already-expired, rebuildable evidence, including old
    /// renderer generations. The expiry index bounds each ordered batch;
    /// SKIP LOCKED does not wait behind a concurrent receipt refresh.
    /// No source bytes, chapters, checkpoints or reading rights are deleted.
    pub async fn prune_expired_seo_evidence(&self) -> Result<u64, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        let result = sqlx::query(
            "WITH expired AS MATERIALIZED (
                 SELECT render_generation,chapter_id
                 FROM seo_chapter_delivery_evidence
                 WHERE verified_at<now()-interval '7 days'
                 ORDER BY verified_at,render_generation,chapter_id
                 LIMIT 128 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM seo_chapter_delivery_evidence evidence
             USING expired
             WHERE evidence.render_generation=expired.render_generation
               AND evidence.chapter_id=expired.chapter_id
               AND evidence.verified_at<now()-interval '7 days'",
        )
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected())
    }

    /// The sitemap index uses the exact same live evidence intersection as
    /// individual shards. No chapter body or provider request participates.
    /// The HTTP preparation caller bounds this lookup with a deadline.
    pub async fn seo_max_verified_chapter_id(
        &self,
        render_generation: i64,
    ) -> Result<u64, SearchError> {
        if self.viewer_digest.is_some() || render_generation <= 0 {
            return Err(SearchError::Invalid);
        }
        // Probe the indexed evidence tail first. A valid hit there is
        // necessarily newer than every receipt outside the tail. Only an
        // entirely invalid tail needs a set-based MAX over the live join.
        // OFFSET 0 keeps each tail probe tied to its exact chapter ID.
        // Both paths share a single statement snapshot and the same gates.
        // MAX(id + 0) explicitly avoids a min/max index row-goal rewrite.
        let live = live_verified_chapter_from();
        let sql = format!(
            "WITH tail AS MATERIALIZED (
                 SELECT chapter_id FROM seo_chapter_delivery_evidence
                 WHERE render_generation=$1
                   AND verified_at>=now()-interval '7 days' AND verified_at<=now()
                 ORDER BY chapter_id DESC LIMIT 32
             ), fast AS MATERIALIZED (
                 SELECT MAX(hit.id) AS max_id FROM tail
                 CROSS JOIN LATERAL (
                     SELECT c.id {live} AND c.id=tail.chapter_id OFFSET 0
                 ) hit
             )
             SELECT COALESCE((SELECT max_id FROM fast),
                 (SELECT MAX(c.id + 0) {live}),0)"
        );
        // Avoid JIT compilation of this metadata-only, latency-bounded
        // query. Scope the setting to this transaction, never the pool.
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL jit = off")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let max: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(render_generation)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        u64::try_from(max).map_err(|_| SearchError::Unavailable)
    }

    /// One metadata-only query per bounded shard. Even a previously verified
    /// generation cannot reintroduce a held/paid/restricted/stale edition.
    /// The caller must pass the reviewed active renderer generation, not a
    /// public query parameter. A receipt is not a perpetual S3 availability
    /// guarantee: age it out and reverify on actual reader delivery.
    pub async fn seo_verified_chapters_in_bucket(
        &self,
        render_generation: i64,
        bucket: u32,
    ) -> Result<Vec<SeoChapterCandidate>, SearchError> {
        Ok(self
            .seo_verified_chapters_with_lastmod_in_bucket(render_generation, bucket)
            .await?
            .into_iter()
            .map(|row| row.candidate)
            .collect())
    }

    /// The timestamp is independent of evidence refresh and renderer generation.
    /// Omit unknown legacy dates and never emit a future or non-finite value.
    pub async fn seo_verified_chapters_with_lastmod_in_bucket(
        &self,
        render_generation: i64,
        bucket: u32,
    ) -> Result<Vec<SeoSitemapChapter>, SearchError> {
        if self.viewer_digest.is_some() || render_generation <= 0 {
            return Err(SearchError::Invalid);
        }
        let first = i64::from(bucket) * 10_000 + 1;
        let last = first + 9_999;
        let sql = format!(
            "SELECT id,book_id,version_id,revision,facts,
                    CASE WHEN modified BETWEEN to_timestamp(1) AND now()
                         THEN floor(extract(epoch FROM modified))::bigint END
             FROM (
                 SELECT c.id,b.id AS book_id,v.id AS version_id,
                        b.guest_policy_revision AS revision,evidence.fact_sha256 AS facts,
                        {CHAPTER_LASTMOD} AS modified
                 {} AND c.id >= $2 AND c.id <= $3
             ) AS metadata ORDER BY id",
            live_verified_chapter_from()
        );
        let rows: Vec<SitemapChapterRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(render_generation)
            .bind(first)
            .bind(last)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter()
            .map(
                |(chapter, book, version, revision, facts, last_modified_epoch)| {
                    let identity = decode((chapter, book, version, revision, facts))?;
                    Ok(SeoSitemapChapter {
                        candidate: identity.candidate,
                        last_modified_epoch,
                    })
                },
            )
            .collect()
    }
}

// Shared live intersection for index discovery and individual shard reads.
// All interpolated fragments are fixed; the renderer generation is bound.
fn live_verified_chapter_from() -> String {
    verified_from("$1")
}

/// IndexNow may observe only the actual active renderer, not a prepared
/// generation. A missing pointer retains the existing configured-generation
/// behavior; H still owns the global SEO/runtime gate.
pub(super) fn active_verified_from(generation_bind: &'static str) -> String {
    format!(
        "{} AND NOT EXISTS(SELECT 1 FROM seo_chapter_rollout
             WHERE singleton AND active_generation<>{generation_bind})",
        verified_from(generation_bind)
    )
}

pub(super) fn verified_from(generation_bind: &'static str) -> String {
    let fact_hash = fact_hash();
    let joins = format!(
        "{SOURCE_JOINS}
         JOIN seo_chapter_delivery_evidence evidence
           ON evidence.chapter_id=c.id AND evidence.render_generation={generation_bind}
          AND evidence.book_id=b.id AND evidence.version_id=v.id
          AND evidence.policy_revision=b.guest_policy_revision"
    );
    format!(
        "{}
           AND evidence.fact_sha256={fact_hash}
           AND evidence.verified_at>=now()-interval '7 days'
           AND evidence.verified_at<=now()",
        live_guest_chapter_from(&joins)
    )
}
