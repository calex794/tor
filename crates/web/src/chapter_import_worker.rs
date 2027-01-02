//! S023: one bounded worker for owner-approved, canonical UTF-8 chapter batches.
use crate::worker_runtime::{self, Outcome, Worker};
use std::{sync::Arc, time::Duration};

pub(crate) mod activity;
mod attempt_trace;
mod structured;
use attempt_trace::AttemptTrace;
use tokio::{task::JoinHandle, time::MissedTickBehavior};
use tor_books::{
    repositories::{postgres::PgAuthoring, PgCatalog},
    services::{authoring::AuthorError, chapter_file_import::MAX_IMPORT_BYTES},
};
use tor_imports::{
    domain::{
        structured_source::{SourceManifest, MAX_MANIFEST_BYTES, SOURCE_FILENAME},
        ChapterImportClaim, TerminalImportSource,
    },
    repositories::{postgres::PgImportJobs, uploads::PgImportUploads},
    services::{cleanup_terminal_source, ChapterImportObjectStore, ChapterImportStoreError},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChapterImportWorkerResult {
    Idle,
    Completed,
    Retried,
    Failed,
    Stale,
}

pub struct ChapterImportWorker {
    free_author: Option<Arc<dyn crate::author_chapter_http::FreeChapterPublisher>>,
    authoring: PgAuthoring,
    jobs: PgImportJobs,
    uploads: PgImportUploads,
    storage: Arc<dyn ChapterImportObjectStore>,
}

impl ChapterImportWorker {
    pub fn new(catalog: &PgCatalog, storage: Arc<dyn ChapterImportObjectStore>) -> Self {
        Self::from_catalog(catalog.clone(), storage)
    }

    fn from_catalog(catalog: PgCatalog, storage: Arc<dyn ChapterImportObjectStore>) -> Self {
        let pool = catalog.into_pool();
        Self {
            free_author: None,
            authoring: PgAuthoring::new(pool.clone()),
            jobs: PgImportJobs::new(pool.clone()),
            uploads: PgImportUploads::new(pool),
            storage,
        }
    }

    #[cfg(feature = "s3-free")]
    #[must_use]
    pub fn with_free_s3(mut self, writer: crate::free_author_publish::S3FreeAuthor) -> Self {
        self.free_author = Some(Arc::new(writer));
        self
    }

    pub async fn run_one(&self) -> Result<ChapterImportWorkerResult, &'static str> {
        // Expired unconfirmed uploads never become import jobs. Reap only
        // one bounded, fenced namespace per cycle, independent of job state.
        crate::chapter_import_queue_http::reap_expired_upload(&self.uploads, self.storage.as_ref())
            .await;
        let Some(claim) = tokio::time::timeout(Duration::from_secs(10), self.jobs.claim_next())
            .await
            .map_err(|_| "claim_timeout")?
            .map_err(|_| "claim_unavailable")?
        else {
            return Ok(ChapterImportWorkerResult::Idle);
        };
        let mut trace = AttemptTrace::new(&claim);
        let mut manifest = None;
        let result = activity::run(
            &self.jobs,
            &claim,
            self.run_claim(&claim, &mut trace, &mut manifest),
        )
        .await;
        // Only a terminal state written by the current lease may clean up.
        // Retried, stale and uncertain outcomes leave the source intact.
        if matches!(
            &result,
            Ok(ChapterImportWorkerResult::Completed | ChapterImportWorkerResult::Failed)
        ) {
            trace.enter(4);
            let _ = tokio::time::timeout(
                Duration::from_secs(30),
                cleanup_terminal_source(
                    self.storage.as_ref(),
                    &TerminalImportSource::from(&claim),
                    manifest.as_ref(),
                ),
            )
            .await;
        }
        trace.finish(&result);
        result
    }

    async fn run_claim(
        &self,
        claim: &ChapterImportClaim,
        trace: &mut AttemptTrace,
        manifest: &mut Option<SourceManifest>,
    ) -> Result<ChapterImportWorkerResult, &'static str> {
        trace.enter(1); // S3 and source validation.
        let expected_hash: [u8; 32] = match claim.source_sha256.as_slice().try_into() {
            Ok(value) => value,
            Err(_) => {
                return self.terminal_failure(claim, "invalid_source_hash").await;
            }
        };
        let is_structured = claim.source_filename == SOURCE_FILENAME;
        let max_bytes = if is_structured {
            MAX_MANIFEST_BYTES
        } else {
            MAX_IMPORT_BYTES
        };
        let bytes = match self
            .storage
            .get_verified(
                &claim.source_key,
                claim.source_bytes,
                &expected_hash,
                max_bytes,
            )
            .await
        {
            Ok(bytes) => bytes,
            Err(ChapterImportStoreError::Unavailable) => {
                return self
                    .retryable_failure(claim, "source_store_unavailable")
                    .await;
            }
            Err(_) => return self.terminal_failure(claim, "source_object_invalid").await,
        };
        // Keep parsing and fingerprinting off Tokio. Structured jobs decode
        // only selected records, one bounded part at a time, never headings.
        activity::progress();
        trace.enter(2);
        let parsed = if is_structured {
            match SourceManifest::decode(&bytes) {
                Ok(source) => {
                    *manifest = Some(source);
                    structured::read_parts(
                        self.storage.as_ref(),
                        claim,
                        manifest.as_ref().expect("verified manifest"),
                    )
                    .await
                }
                Err(_) => Err(structured::LoadError::Invalid("source_manifest_invalid")),
            }
        } else {
            structured::read_legacy(claim, bytes).await
        };
        let chapters = match parsed {
            Ok(chapters) => chapters,
            Err(structured::LoadError::Invalid(code)) => {
                return self.terminal_failure(claim, code).await;
            }
            Err(structured::LoadError::Unavailable(code)) => {
                return self.retryable_failure(claim, code).await;
            }
        };

        activity::progress();
        trace.enter(3); // PostgreSQL commit / fenced final state.
        let committed = if let Some(writer) = self.free_author.as_ref() {
            writer.import_job(claim, &chapters).await
        } else if cfg!(feature = "s3-free") {
            Err(AuthorError::Unavailable)
        } else {
            self.authoring
                .complete_chapter_import_job_with_progress(
                    claim.job_id,
                    claim.epoch,
                    &chapters,
                    &activity::progress,
                )
                .await
        };
        match committed {
            Ok(_) => Ok(ChapterImportWorkerResult::Completed),
            Err(AuthorError::Unavailable) => {
                self.retryable_failure(claim, "database_unavailable").await
            }
            Err(AuthorError::Conflict) => {
                // A current epoch with a chapter-number conflict becomes failed.
                // A cancelled, expired or reclaimed epoch cannot update or delete
                // the source object belonging to the winning worker.
                self.terminal_failure(claim, "import_conflict").await
            }
            Err(_) => self.terminal_failure(claim, "book_not_importable").await,
        }
    }

    async fn retryable_failure(
        &self,
        claim: &ChapterImportClaim,
        code: &str,
    ) -> Result<ChapterImportWorkerResult, &'static str> {
        self.record_failure(claim, claim.attempts < 8, code).await
    }

    async fn terminal_failure(
        &self,
        claim: &ChapterImportClaim,
        code: &str,
    ) -> Result<ChapterImportWorkerResult, &'static str> {
        self.record_failure(claim, false, code).await
    }

    async fn record_failure(
        &self,
        claim: &ChapterImportClaim,
        retry: bool,
        code: &str,
    ) -> Result<ChapterImportWorkerResult, &'static str> {
        let changed = self
            .jobs
            .fail_if_current(claim.job_id, claim.epoch, retry, code)
            .await
            .map_err(|_| "job_update_unavailable")?;
        if !changed {
            // This worker no longer owns the lease. In particular it must not
            // delete a source that a replacement worker may currently be reading.
            return Ok(ChapterImportWorkerResult::Stale);
        }
        if !retry {
            Ok(ChapterImportWorkerResult::Failed)
        } else {
            Ok(ChapterImportWorkerResult::Retried)
        }
    }
}

/// Validate the legacy explicit setting; automatic selection uses `worker_enabled`.
pub fn worker_opt_in(
    setting: Option<&str>,
    demo: bool,
    postgres_configured: bool,
    authenticated: bool,
    private_storage: bool,
) -> Result<bool, &'static str> {
    match setting {
        None | Some("0") => Ok(false),
        Some("1") if !demo && postgres_configured && authenticated && private_storage => Ok(true),
        Some("1") => Err("Chapter import worker requires authenticated PostgreSQL and private S3"),
        Some(_) => Err("TOR_CHAPTER_IMPORT_WORKER_ENABLED must be 0 or 1"),
    }
}

/// Automatic import requires the existing authenticated private queue and
/// a destination supported by this build. Explicit opt-in remains strict.
pub fn worker_enabled(
    setting: Option<&str>,
    demo: bool,
    postgres_configured: bool,
    authenticated: bool,
    private_storage: bool,
    destination_configured: bool,
) -> Result<bool, &'static str> {
    let enabled = match setting {
        None => !demo && postgres_configured && authenticated && private_storage,
        Some(_) => worker_opt_in(
            setting,
            demo,
            postgres_configured,
            authenticated,
            private_storage,
        )?,
    };
    if enabled && !destination_configured {
        if setting == Some("1") {
            return Err("S3-free import worker requires configured TOR_FREE_S3_BUCKET");
        }
        return Ok(false);
    }
    Ok(enabled)
}

pub fn schema_ready(probe: Result<(), &'static str>, required: bool) -> Result<bool, &'static str> {
    match probe {
        Ok(()) => Ok(true),
        Err(reason) if required => Err(reason),
        Err(reason) => {
            tracing::warn!(
                reason,
                "automatic chapter import unavailable; restart after remediation"
            );
            Ok(false)
        }
    }
}

/// PACK-only publication must never run without its accepted reader. This
/// switch affects queued imports only and is independent of SINGLE packing.
pub fn direct_pack_opt_in(
    setting: Option<&str>,
    demo: bool,
    worker: bool,
    reader: bool,
    free_storage: bool,
) -> Result<bool, &'static str> {
    match setting {
        None | Some("0") => Ok(false),
        Some("1") if cfg!(feature = "s3-free") && !demo && worker && reader && free_storage => {
            Ok(true)
        }
        Some("1") => Err("PACK-direct import requires s3-free, authenticated S023 and PACK reader"),
        _ => Err("TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED must be 0 or 1"),
    }
}

pub fn start_chapter_import_worker_background(
    catalog: PgCatalog,
    storage: Arc<dyn ChapterImportObjectStore>,
) -> JoinHandle<()> {
    let worker = ChapterImportWorker::from_catalog(catalog, storage);
    start_worker(worker)
}

#[cfg(feature = "s3-free")]
pub fn start_chapter_import_worker_with_free(
    catalog: PgCatalog,
    storage: Arc<dyn ChapterImportObjectStore>,
    writer: crate::free_author_publish::S3FreeAuthor,
) -> JoinHandle<()> {
    start_worker(ChapterImportWorker::from_catalog(catalog, storage).with_free_s3(writer))
}

fn start_worker(worker: ChapterImportWorker) -> JoinHandle<()> {
    worker_runtime::started(Worker::Import);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(3));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            // The attempt is bounded by verified progress, not the total
            // number of chapters or the original 90-second cycle deadline.
            let cycle = worker_runtime::cycle(Worker::Import);
            let outcome = match worker.run_one().await {
                Ok(ChapterImportWorkerResult::Idle | ChapterImportWorkerResult::Stale) => {
                    Outcome::Idle
                }
                Ok(ChapterImportWorkerResult::Completed) => Outcome::Progress,
                Ok(ChapterImportWorkerResult::Retried) => Outcome::Retry,
                Err("claim_timeout" | "import_progress_timeout" | "lease_renewal_unavailable") => {
                    Outcome::Timeout
                }
                Ok(ChapterImportWorkerResult::Failed) | Err(_) => Outcome::Failure,
            };
            cycle.finish(outcome);
            if outcome == Outcome::Timeout {
                // Preserve the existing lease-based recovery delay.
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_import_requires_reader_and_explicit_operator_opt_in() {
        assert_eq!(direct_pack_opt_in(None, false, true, true, true), Ok(false));
        assert_eq!(
            direct_pack_opt_in(Some("0"), false, true, true, true),
            Ok(false)
        );
        for (demo, worker, reader, storage) in [
            (true, true, true, true),
            (false, false, true, true),
            (false, true, false, true),
            (false, true, true, false),
        ] {
            assert!(direct_pack_opt_in(Some("1"), demo, worker, reader, storage).is_err());
        }
        assert_eq!(
            direct_pack_opt_in(Some("1"), false, true, true, true).is_ok(),
            cfg!(feature = "s3-free")
        );
        for value in ["", "yes", "true", "01", "2"] {
            assert!(direct_pack_opt_in(Some(value), false, true, true, true).is_err());
        }
    }

    #[test]
    fn worker_is_default_off_and_requires_all_capabilities() {
        assert!(!worker_opt_in(None, false, true, true, true).unwrap());
        assert!(!worker_opt_in(Some("0"), false, true, true, true).unwrap());
        assert!(worker_opt_in(Some("1"), false, true, true, true).unwrap());
        for values in [
            (true, true, true, true),
            (false, false, true, true),
            (false, true, false, true),
            (false, true, true, false),
        ] {
            assert!(worker_opt_in(Some("1"), values.0, values.1, values.2, values.3).is_err());
        }
        for value in ["yes", "true", "", "2", "01"] {
            assert!(worker_opt_in(Some(value), false, true, true, true).is_err());
        }
    }

    #[test]
    fn automatic_selection_requires_queue_and_destination() {
        for demo in [false, true] {
            for database in [false, true] {
                for auth in [false, true] {
                    for storage in [false, true] {
                        for destination in [false, true] {
                            let ready = !demo && database && auth && storage && destination;
                            let select = |setting| {
                                worker_enabled(setting, demo, database, auth, storage, destination)
                            };
                            assert_eq!(select(None), Ok(ready));
                            assert_eq!(select(Some("0")), Ok(false));
                            assert_eq!(select(Some("1")).is_ok(), ready);
                        }
                    }
                }
            }
        }
        assert!(worker_enabled(Some("yes"), false, true, true, true, true).is_err());
    }

    #[test]
    fn automatic_missing_schema_skips_but_required_import_refuses_startup() {
        assert_eq!(schema_ready(Ok(()), false), Ok(true));
        assert_eq!(schema_ready(Ok(()), true), Ok(true));
        assert_eq!(schema_ready(Err("missing"), false), Ok(false));
        assert_eq!(schema_ready(Err("missing"), true), Err("missing"));
    }
}
