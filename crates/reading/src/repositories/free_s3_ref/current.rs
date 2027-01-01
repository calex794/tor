//! Current FREE placement and live policy in one PG snapshot.
//! Historical pins and administrator lookups remain independent.
use super::{decode, FreeS3Ref, PgFreeS3Ref};
use sqlx::{postgres::PgRow, Row};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurrentFreeStorageRef {
    pub edition: FreeS3Ref,
    pub policy_revision: i64,
    pub generation: Option<i64>,
    pub requires_same_origin: bool,
}

impl PgFreeS3Ref {
    /// Compatibility port for existing signed SINGLE consumers. Never
    /// return a restricted edition that could become a transferable grant.
    pub async fn for_session(
        &self,
        chapter_id: i64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<FreeS3Ref>, sqlx::Error> {
        Ok(self
            .current_single_session(chapter_id, session_digest)
            .await?
            .filter(|record| !record.requires_same_origin)
            .map(|record| record.edition))
    }

    /// The original S349 receipt or the exact active SINGLE generation.
    /// The caller must enforce same-origin transport when required and
    /// repeat this entire lookup after provider I/O.
    pub async fn current_single_session(
        &self,
        chapter_id: i64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentFreeStorageRef>, sqlx::Error> {
        if chapter_id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT f.chapter_id,f.version_id,f.sha256,f.size_bytes,f.bucket,
                    b.guest_policy_revision,a.generation,acl.decision
             FROM chapters c
             JOIN books b ON b.id=c.book_id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
             JOIN free_chapter_storage_objects f
               ON f.chapter_id=v.chapter_id AND f.version_id=v.id AND f.sha256=v.content_sha256
             JOIN d001_free_single_admission_gates gate
               ON gate.chapter_id=f.chapter_id AND gate.version_id=f.version_id
               AND gate.sealed_at IS NULL
             LEFT JOIN free_edition_active_storage a
               ON a.chapter_id=v.chapter_id AND a.version_id=v.id
             LEFT JOIN free_edition_storage_generations g
               ON g.chapter_id=a.chapter_id AND g.version_id=a.version_id
              AND g.generation=a.generation
             CROSS JOIN LATERAL (
                 SELECT tor_book_current_free_decision(
                    b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id,$2::bytea,
                    auth_read_free_decision(
                    b.guest_read_mode,b.guest_open_through_chapter_no,
                    b.guest_preview_percent,b.guest_policy_revision,
                    c.chapter_no,b.access_level,$2::bytea
                 )
                 ) AS decision
             ) acl
             WHERE c.id=$1 AND c.visibility='public' AND c.access_level='free'
               AND c.price_amount=0 AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND acl.decision IN ('full_open','full_authenticated','full_restricted')
               AND (a.generation IS NULL OR (
                    g.placement_kind='single' AND g.content_sha256=f.sha256
                    AND g.size_bytes=f.size_bytes))",
        )
        .bind(chapter_id)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .fetch_optional(&self.pool)
        .await?;
        row.map(decode_current).transpose()
    }

    /// Legacy PACK callers are deliberately kept open-policy-only until
    /// their plan and Range rechecks retain the new exact policy identity.
    pub async fn for_active_pack_session(
        &self,
        chapter_id: i64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<FreeS3Ref>, sqlx::Error> {
        Ok(self
            .current_pack_session(chapter_id, session_digest)
            .await?
            .filter(|record| !record.requires_same_origin)
            .map(|record| record.edition))
    }

    /// Active PACK only; the B catalog must still verify the exact frame.
    pub async fn current_pack_session(
        &self,
        chapter_id: i64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentFreeStorageRef>, sqlx::Error> {
        if chapter_id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT g.chapter_id,g.version_id,g.content_sha256 AS sha256,
                    g.size_bytes,pack.bucket,b.guest_policy_revision,a.generation,
                    acl.decision
             FROM chapters c
             JOIN books b ON b.id=c.book_id
             JOIN chapter_publications pub ON pub.chapter_id=c.id
             JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=pub.version_id
             JOIN free_edition_active_storage a
               ON a.chapter_id=v.chapter_id AND a.version_id=v.id
             JOIN free_edition_storage_generations g
               ON g.chapter_id=a.chapter_id AND g.version_id=a.version_id
              AND g.generation=a.generation AND g.placement_kind='pack'
              AND g.content_sha256=v.content_sha256
             JOIN free_storage_packs pack ON pack.id=g.pack_id
             CROSS JOIN LATERAL (
                 SELECT tor_book_current_free_decision(
                    b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id,$2::bytea,
                    auth_read_free_decision(
                    b.guest_read_mode,b.guest_open_through_chapter_no,
                    b.guest_preview_percent,b.guest_policy_revision,
                    c.chapter_no,b.access_level,$2::bytea
                 )
                 ) AS decision
             ) acl
             WHERE c.id=$1 AND c.visibility='public' AND c.access_level='free'
               AND c.price_amount=0 AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND acl.decision IN ('full_open','full_authenticated','full_restricted')",
        )
        .bind(chapter_id)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .fetch_optional(&self.pool)
        .await?;
        row.map(decode_current).transpose()
    }
}

fn decode_current(row: PgRow) -> Result<CurrentFreeStorageRef, sqlx::Error> {
    let policy_revision: i64 = row.try_get("guest_policy_revision")?;
    let generation: Option<i64> = row.try_get("generation")?;
    let decision: String = row.try_get("decision")?;
    let requires_same_origin = match decision.as_str() {
        "full_open" | "full_authenticated" => false,
        "full_restricted" => true,
        _ => {
            return Err(sqlx::Error::Protocol(
                "invalid current FREE decision".into(),
            ))
        }
    };
    if policy_revision < 0 || generation.is_some_and(|generation| generation <= 0) {
        return Err(sqlx::Error::Protocol(
            "invalid current FREE identity".into(),
        ));
    }
    Ok(CurrentFreeStorageRef {
        edition: decode(row)?,
        policy_revision,
        generation,
        requires_same_origin,
    })
}
