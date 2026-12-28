//! DROP-U2a: owner-scoped, read-only snapshot of an eligible text edition.
//! Neither authorization to switch tariff nor proof of current provider bytes.
//! Future callers must verify G, acquire the Book fence and recheck this
//! identity before any write. No reader grant, receipt or event is produced.
use super::{AuthorError, PgPaidStorage};
use sqlx::Row;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, EncryptedObjectKind, EncryptedObjectRef, ObjectId, ObjectRef,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TariffCandidate {
    pub pinned: ChapterVersionRef,
    pub price_amount: i64,
    pub chapter_revision: i64,
    pub guest_policy_revision: i64,
    pub ownership_revision: i64,
    pub object_id: ObjectId,
    pub plaintext_sha256: [u8; 32],
    pub ciphertext_sha256: [u8; 32],
    pub ciphertext_bytes: i64,
    pub placement_generation: i64,
    pub pack_id: Option<ObjectId>,
    encrypted: EncryptedObjectRef,
}

impl TariffCandidate {
    /// Server-only G input; no wrapped DEK, signed URL or reader authority.
    pub fn encrypted(&self) -> &EncryptedObjectRef {
        &self.encrypted
    }
}

impl PgPaidStorage {
    /// This initial text-only slice excludes mixed/legacy storage and
    /// illustrated editions. A missing candidate never means FREE fallback.
    pub async fn inspect_owned_tariff_candidate(
        &self,
        actor: i64,
        book: i64,
        pinned: ChapterVersionRef,
    ) -> Result<Option<TariffCandidate>, AuthorError> {
        inspect_tariff_candidate(&self.pool, actor, book, pinned).await
    }
}

pub(super) async fn inspect_tariff_candidate<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    actor: i64,
    book: i64,
    pinned: ChapterVersionRef,
) -> Result<Option<TariffCandidate>, AuthorError> {
    inspect_tariff_candidate_mode(executor, actor, book, pinned, false).await
}

pub(super) async fn inspect_tariff_candidate_mode<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    actor: i64,
    book: i64,
    pinned: ChapterVersionRef,
    illustrated: bool,
) -> Result<Option<TariffCandidate>, AuthorError> {
    if actor <= 0 || book <= 0 {
        return Ok(None);
    }
    let row = sqlx::query(
        "SELECT c.price_amount,c.edit_revision::bigint AS chapter_revision,
                b.guest_policy_revision::bigint AS guest_policy_revision,
                (SELECT COALESCE(MAX(e.id)+1,1) FROM book_owner_transfer_events e
                   WHERE e.book_id=b.id) AS ownership_revision,
                o.id::text AS object_id,v.content_sha256,o.sha256_ciphertext,
                o.size_bytes,o.object_nonce,o.object_aad,o.kek_id,
                COALESCE(s.generation,0) AS generation,
                s.pack_id::text AS pack_id
         FROM books b
         JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
         JOIN chapters c ON c.book_id=b.id
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
         JOIN storage_objects o ON o.id=v.storage_object_id
         JOIN chapter_encrypted_release_events r
           ON r.chapter_id=c.id AND r.version_id=v.id AND r.storage_object_id=o.id
         JOIN chapter_reader_manifests m
           ON m.chapter_id=c.id AND m.version_id=v.id
           AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
         LEFT JOIN encrypted_edition_placement_selection s
           ON s.chapter_id=c.id AND s.version_id=v.id
         WHERE b.id=$1 AND b.owner_user_id=$2 AND c.id=$3 AND v.id=$4
           AND b.visibility='public' AND b.visibility_status='active'
           AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
           AND NOT b.admin_hold AND NOT b.is_deleted
           AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
           AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
           AND ((c.access_level='free' AND c.price_amount=0)
             OR (c.access_level='paid' AND c.price_amount>0))
           AND NOT EXISTS (SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id)
           AND v.body_markdown IS NULL AND o.plaintext_sha256=v.content_sha256
           AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
           AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
           AND o.object_key='private/chapter-versions/' || o.id::text || '.enc'
           AND o.object_aad=convert_to(
             'tor.encrypted.chapter.v1' || E'\\n' || c.id::text || E'\\n' ||
             v.id::text || E'\\n' || o.id::text || E'\\n' ||
             encode(v.content_sha256,'hex') || E'\\n','UTF8')
           AND NOT EXISTS (SELECT 1 FROM free_chapter_storage_objects f
             WHERE f.chapter_id=c.id AND f.version_id=v.id)
           AND NOT EXISTS (SELECT 1 FROM free_edition_active_storage a
             WHERE a.chapter_id=c.id AND a.version_id=v.id)
           AND $5::boolean=EXISTS (SELECT 1 FROM chapter_version_assets a
             WHERE a.chapter_id=c.id AND a.version_id=v.id)
           AND (s.generation IS NULL OR (s.object_id=o.id AND
             (s.pack_id IS NULL OR EXISTS (
               SELECT 1 FROM encrypted_storage_pack_members f
               JOIN encrypted_storage_packs pack ON pack.id=f.pack_id
               WHERE f.pack_id=s.pack_id AND f.chapter_id=c.id
                 AND f.version_id=v.id AND f.object_id=o.id
                 AND f.frame_bytes=o.size_bytes
                 AND f.ciphertext_sha256=o.sha256_ciphertext AND pack.bucket=o.bucket))))",
    )
    .bind(book)
    .bind(actor)
    .bind(pinned.chapter_id.get())
    .bind(pinned.version_id.get())
    .bind(illustrated)
    .fetch_optional(executor)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    row.map(|row| decode(row, pinned)).transpose()
}

fn decode(
    row: sqlx::postgres::PgRow,
    pinned: ChapterVersionRef,
) -> Result<TariffCandidate, AuthorError> {
    let unavailable = |_| AuthorError::Unavailable;
    let id: String = row.try_get("object_id").map_err(unavailable)?;
    let pack_id: Option<String> = row.try_get("pack_id").map_err(unavailable)?;
    let plaintext: Vec<u8> = row.try_get("content_sha256").map_err(unavailable)?;
    let ciphertext: Vec<u8> = row.try_get("sha256_ciphertext").map_err(unavailable)?;
    let object_id = ObjectId::parse(&id).map_err(|_| AuthorError::Unavailable)?;
    let ciphertext_sha256: [u8; 32] = ciphertext
        .try_into()
        .map_err(|_| AuthorError::Unavailable)?;
    let ciphertext_bytes: i64 = row.try_get("size_bytes").map_err(unavailable)?;
    let nonce: Vec<u8> = row.try_get("object_nonce").map_err(unavailable)?;
    let object = ObjectRef::new(
        object_id.clone(),
        EncryptedObjectKind::Chapter,
        ciphertext_sha256,
        ciphertext_bytes
            .try_into()
            .map_err(|_| AuthorError::Unavailable)?,
    )
    .map_err(|_| AuthorError::Unavailable)?;
    let encrypted = EncryptedObjectRef {
        object,
        nonce: nonce.try_into().map_err(|_| AuthorError::Unavailable)?,
        aad: row.try_get("object_aad").map_err(unavailable)?,
        wrapped_key_id: row.try_get("kek_id").map_err(unavailable)?,
        codec: ContentCodec::Gzip,
    };
    let candidate = TariffCandidate {
        pinned,
        price_amount: row.try_get("price_amount").map_err(unavailable)?,
        chapter_revision: row.try_get("chapter_revision").map_err(unavailable)?,
        guest_policy_revision: row.try_get("guest_policy_revision").map_err(unavailable)?,
        ownership_revision: row.try_get("ownership_revision").map_err(unavailable)?,
        object_id,
        plaintext_sha256: plaintext.try_into().map_err(|_| AuthorError::Unavailable)?,
        ciphertext_sha256,
        ciphertext_bytes,
        placement_generation: row.try_get("generation").map_err(unavailable)?,
        pack_id: pack_id
            .as_deref()
            .map(ObjectId::parse)
            .transpose()
            .map_err(|_| AuthorError::Unavailable)?,
        encrypted,
    };
    if candidate.price_amount < 0
        || candidate.chapter_revision < 0
        || candidate.guest_policy_revision < 0
        || candidate.ownership_revision <= 0
        || candidate.placement_generation < 0
        || candidate.ciphertext_bytes <= 16
        || candidate.plaintext_sha256 == [0; 32]
        || candidate.ciphertext_sha256 == [0; 32]
    {
        return Err(AuthorError::Conflict);
    }
    Ok(candidate)
}
