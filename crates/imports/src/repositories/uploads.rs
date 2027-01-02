//! S023 upload admission. This repository owns metadata, not network I/O.
//! A short DB lease fences each immutable part; no transaction spans S3 I/O.
use crate::domain::{
    structured_source::{part_key, selected_root, SourceManifest, SourcePart, SOURCE_FILENAME},
    ImportJobsError,
};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};

mod finish;
mod inspection;
pub use finish::{DiscardLease, FinishLease};
pub use inspection::UploadInspection;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReviewedToc {
    pub revision: i64,
    pub highest: i32,
    pub public_book: bool,
    pub reader_visible_book: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadSpec {
    pub manifest: SourceManifest,
    pub fingerprint: [u8; 32],
    pub reviewed_digest: [u8; 32],
    pub reviewed: ReviewedToc,
    pub publish_now: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadProgress {
    pub verified_mask: u32,
    pub parts: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BeginUpload {
    Uploading(UploadProgress),
    Queued(i64),
}

#[derive(Debug)]
pub struct PartLease {
    actor: i64,
    book: i64,
    command: String,
    epoch: i64,
    index: i16,
    pub key: String,
    pub part: SourcePart,
}

#[derive(Debug)]
pub enum PartClaim {
    Verified(SourcePart),
    Acquired(PartLease),
}

#[derive(Clone)]
pub struct PgImportUploads {
    pool: PgPool,
}

#[derive(sqlx::FromRow)]
struct StoredUpload {
    book_id: i64,
    manifest: Vec<u8>,
    fingerprint: Vec<u8>,
    reviewed_digest: Vec<u8>,
    reviewed_revision: i64,
    reviewed_highest: i32,
    public_book: bool,
    reader_visible_book: bool,
    publish_now: bool,
    verified_mask: i64,
    phase: String,
    live: bool,
    busy: bool,
    lease_epoch: i64,
    lease_op: Option<i16>,
}

impl StoredUpload {
    fn spec(&self) -> Result<UploadSpec, ImportJobsError> {
        Ok(UploadSpec {
            manifest: SourceManifest::decode(&self.manifest)
                .map_err(|_| ImportJobsError::Unavailable)?,
            fingerprint: self
                .fingerprint
                .as_slice()
                .try_into()
                .map_err(|_| ImportJobsError::Unavailable)?,
            reviewed_digest: self
                .reviewed_digest
                .as_slice()
                .try_into()
                .map_err(|_| ImportJobsError::Unavailable)?,
            reviewed: ReviewedToc {
                revision: self.reviewed_revision,
                highest: self.reviewed_highest,
                public_book: self.public_book,
                reader_visible_book: self.reader_visible_book,
            },
            publish_now: self.publish_now,
        })
    }

    fn progress(&self) -> Result<UploadProgress, ImportJobsError> {
        Ok(UploadProgress {
            verified_mask: u32::try_from(self.verified_mask)
                .map_err(|_| ImportJobsError::Unavailable)?,
            parts: self.spec()?.manifest.parts().len(),
        })
    }

    fn require_open(&self) -> Result<(), ImportJobsError> {
        if self.phase != "open" || !self.live {
            Err(ImportJobsError::Conflict)
        } else {
            Ok(())
        }
    }
}

fn db_error(error: sqlx::Error) -> ImportJobsError {
    match error {
        sqlx::Error::Database(ref db) if db.code().as_deref() == Some("23505") => {
            ImportJobsError::Conflict
        }
        _ => ImportJobsError::Unavailable,
    }
}

async fn owner_header(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
) -> Result<ReviewedToc, ImportJobsError> {
    let (revision, highest, public_book, reader_visible_book) =
        sqlx::query_as::<_, (i64, i32, bool, bool)>(
            "SELECT b.chapter_display_order_revision,
                    COALESCE((SELECT MAX(c.chapter_no) FROM chapters c WHERE c.book_id=b.id),0),
                    b.visibility='public', b.visibility='public' AND b.visibility_status='active'
             FROM books b JOIN users u ON u.id=b.owner_user_id
             WHERE b.id=$1 AND b.owner_user_id=$2 AND u.account_state='active'
               AND NOT b.is_deleted AND NOT b.admin_hold AND b.visibility_status<>'blocked'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
             FOR UPDATE OF b",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .ok_or(ImportJobsError::Missing)?;
    Ok(ReviewedToc {
        revision,
        highest,
        public_book,
        reader_visible_book,
    })
}

async fn lock_session(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    command: &str,
) -> Result<Option<StoredUpload>, ImportJobsError> {
    sqlx::query_as(
        "SELECT book_id,manifest,fingerprint,reviewed_digest,reviewed_revision,reviewed_highest,
                public_book,reader_visible_book,publish_now,verified_mask,phase,
                expires_at>clock_timestamp() AS live,
                COALESCE(lease_until>clock_timestamp(),false) AS busy,lease_epoch,lease_op
         FROM chapter_import_upload_sessions
         WHERE actor_user_id=$1 AND command_key=$2 FOR UPDATE",
    )
    .bind(actor)
    .bind(command)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)
}

async fn verify_digest(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
    expected: &[u8; 32],
) -> Result<(), ImportJobsError> {
    let current: Vec<u8> = sqlx::query_scalar("SELECT tor_import_toc_digest($1,$2)")
        .bind(book)
        .bind(actor)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)?;
    if current.as_slice() != expected.as_slice() {
        return Err(ImportJobsError::Conflict);
    }
    Ok(())
}

async fn acquire(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    command: &str,
    op: i16,
) -> Result<i64, ImportJobsError> {
    sqlx::query_scalar(
        "UPDATE chapter_import_upload_sessions SET
             lease_epoch=lease_epoch+1,lease_op=$3,
             lease_until=clock_timestamp()+INTERVAL '120 seconds'
         WHERE actor_user_id=$1 AND command_key=$2
         RETURNING lease_epoch",
    )
    .bind(actor)
    .bind(command)
    .bind(op)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)
}

impl PgImportUploads {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn begin(
        &self,
        actor: i64,
        book: i64,
        command: &str,
        spec: &UploadSpec,
    ) -> Result<BeginUpload, ImportJobsError> {
        let root = selected_root(actor, book, command).ok_or(ImportJobsError::Invalid)?;
        if spec.reviewed.revision < 0
            || spec.reviewed.highest < 0
            || (spec.reviewed.reader_visible_book && !spec.reviewed.public_book)
            || (spec.publish_now && !spec.reviewed.public_book)
        {
            return Err(ImportJobsError::Invalid);
        }
        let manifest = spec.manifest.encode();
        let hash: [u8; 32] = Sha256::digest(&manifest).into();
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let current = owner_header(&mut tx, actor, book).await?;
        // A successful retry must work even after the TOC has changed.
        let prior = sqlx::query_as::<_, (i64, bool)>(
            "SELECT id,(book_id=$3 AND source_key=$4 AND source_filename=$5
                AND source_sha256=$6 AND source_bytes=$7 AND approved_fingerprint=$8
                AND expected_chapter_count=$9)
             FROM chapter_import_jobs WHERE actor_user_id=$1 AND command_key=$2",
        )
        .bind(actor)
        .bind(command)
        .bind(book)
        .bind(&root)
        .bind(SOURCE_FILENAME)
        .bind(hash.as_slice())
        .bind(manifest.len() as i64)
        .bind(spec.fingerprint.as_slice())
        .bind(spec.manifest.chapters() as i32)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        if let Some((id, exact)) = prior {
            if !exact {
                return Err(ImportJobsError::Conflict);
            }
            let row = lock_session(&mut tx, actor, command)
                .await?
                .ok_or(ImportJobsError::Conflict)?;
            if row.book_id != book || row.spec()? != *spec || row.phase != "queued" {
                return Err(ImportJobsError::Conflict);
            }
            tx.commit().await.map_err(db_error)?;
            return Ok(BeginUpload::Queued(id));
        }
        if current != spec.reviewed {
            return Err(ImportJobsError::Conflict);
        }
        verify_digest(&mut tx, actor, book, &spec.reviewed_digest).await?;
        if let Some(row) = lock_session(&mut tx, actor, command).await? {
            row.require_open()?;
            if row.book_id != book || row.spec()? != *spec {
                return Err(ImportJobsError::Conflict);
            }
            let progress = row.progress()?;
            tx.commit().await.map_err(db_error)?;
            return Ok(BeginUpload::Uploading(progress));
        }
        let inserted = sqlx::query(
            "INSERT INTO chapter_import_upload_sessions
                (actor_user_id,book_id,command_key,manifest,fingerprint,
                 reviewed_revision,reviewed_highest,public_book,reader_visible_book,publish_now,reviewed_digest)
             SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11
             WHERE NOT EXISTS (SELECT 1 FROM chapter_import_jobs
                               WHERE book_id=$2 AND status IN ('queued','running'))
             ON CONFLICT DO NOTHING",
        )
        .bind(actor)
        .bind(book)
        .bind(command)
        .bind(&manifest)
        .bind(spec.fingerprint.as_slice())
        .bind(spec.reviewed.revision)
        .bind(spec.reviewed.highest)
        .bind(spec.reviewed.public_book)
        .bind(spec.reviewed.reader_visible_book)
        .bind(spec.publish_now)
        .bind(spec.reviewed_digest.as_slice())
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if inserted.rows_affected() != 1 {
            return Err(ImportJobsError::Conflict);
        }
        tx.commit().await.map_err(db_error)?;
        Ok(BeginUpload::Uploading(UploadProgress {
            verified_mask: 0,
            parts: spec.manifest.parts().len(),
        }))
    }

    pub async fn claim_part(
        &self,
        actor: i64,
        book: i64,
        command: &str,
        index: usize,
    ) -> Result<PartClaim, ImportJobsError> {
        let root = selected_root(actor, book, command).ok_or(ImportJobsError::Invalid)?;
        let key = part_key(&root, index).ok_or(ImportJobsError::Invalid)?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let current = owner_header(&mut tx, actor, book).await?;
        let row = lock_session(&mut tx, actor, command)
            .await?
            .ok_or(ImportJobsError::Missing)?;
        if row.book_id != book {
            return Err(ImportJobsError::Missing);
        }
        row.require_open()?;
        let spec = row.spec()?;
        if spec.reviewed != current {
            return Err(ImportJobsError::Conflict);
        }
        let part = spec
            .manifest
            .parts()
            .get(index)
            .cloned()
            .ok_or(ImportJobsError::Invalid)?;
        if row.verified_mask & (1_i64 << index) != 0 {
            tx.commit().await.map_err(db_error)?;
            return Ok(PartClaim::Verified(part));
        }
        if row.busy {
            return Err(ImportJobsError::Conflict);
        }
        let index = i16::try_from(index).map_err(|_| ImportJobsError::Invalid)?;
        let epoch = acquire(&mut tx, actor, command, index).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(PartClaim::Acquired(PartLease {
            actor,
            book,
            command: command.to_owned(),
            epoch,
            index,
            key,
            part,
        }))
    }

    /// The caller invokes this only after exact immutable storage verification.
    pub async fn complete_part(&self, lease: &PartLease) -> Result<bool, ImportJobsError> {
        self.settle_part(lease, true).await
    }

    /// Release only after the external operation has settled. On an uncertain
    /// timeout leave the lease to expire, then retry the same immutable bytes.
    pub async fn release_part(&self, lease: &PartLease) -> Result<bool, ImportJobsError> {
        self.settle_part(lease, false).await
    }

    async fn settle_part(
        &self,
        lease: &PartLease,
        verified: bool,
    ) -> Result<bool, ImportJobsError> {
        let result = sqlx::query(
            "UPDATE chapter_import_upload_sessions
             SET verified_mask=verified_mask | $6,lease_op=NULL,lease_until=NULL
             WHERE actor_user_id=$1 AND book_id=$2 AND command_key=$3 AND lease_epoch=$4
               AND lease_op=$5 AND phase='open'
               AND expires_at>clock_timestamp() AND lease_until>clock_timestamp()",
        )
        .bind(lease.actor)
        .bind(lease.book)
        .bind(&lease.command)
        .bind(lease.epoch)
        .bind(lease.index)
        .bind(if verified { 1_i64 << lease.index } else { 0 })
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(result.rows_affected() == 1)
    }
}
