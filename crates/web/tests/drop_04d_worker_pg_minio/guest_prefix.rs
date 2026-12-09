//! Real PG/MinIO: prepare one exact SINGLE or PACK source from a live claim.
use super::support::{pg, Fixture, BUCKET};
use tor_books::{
    repositories::guest_prefix::{
        GuestPrefixPreparation, GuestPrefixSource, PgGuestPrefix, GUEST_PREFIX_CONSUMER,
        GUEST_PREFIX_EVENT,
    },
    services::authoring::AuthorError,
};
use tor_contracts::paid_delivery::SecretValue;
use tor_ingest::repositories::outbox::PgOutbox;
use tor_reading::repositories::{free_s3_ref::PgFreeS3Ref, PgReader};
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    PgSearch,
};
use tor_storage::{
    domain::provider::StorageError,
    repositories::{free_chapter_s3::S3FreeChapterStore, free_pack_range_s3::S3PackFrameStore},
    services::{
        free_chapter::{FreeChapterObject, FreeChapterStore},
        free_pack_read::PackFrameStore,
        free_placement::ValidatedPackReference,
    },
};
use tor_web::{
    chapter_import_worker::ChapterImportWorkerResult,
    free_pack_gateway::{read_authorized_active, FreePackReadMode},
    guest_prefix_worker::{prepare_verified_job, GuestPrefixConsumer, GuestPrefixWorkerOutcome},
    seo_http::{
        chapter_delivery::{prepare_pg, prepare_with_store},
        chapter_page::prepare_page,
    },
};

struct PolicyChangeAfterRange {
    store: S3PackFrameStore,
    url: String,
    book: i64,
}

#[async_trait::async_trait]
impl PackFrameStore for PolicyChangeAfterRange {
    async fn fetch_frame(&self, frame: &ValidatedPackReference) -> Result<Vec<u8>, StorageError> {
        let bytes = self.store.fetch_frame(frame).await?;
        pg(
            &self.url,
            &format!(
                "UPDATE books SET guest_policy_revision=guest_policy_revision+1 WHERE id={}",
                self.book
            ),
        );
        Ok(bytes)
    }
}

// The C reader still permits anonymous text when only F's SEO owner
// changes. The final SEO proof must nevertheless reject the stale result.
struct SeoOwnerChangeAfterSource {
    store: S3FreeChapterStore,
    url: String,
    book: i64,
}

impl SeoOwnerChangeAfterSource {
    fn withdraw_index_owner(&self) {
        pg(
            &self.url,
            &format!(
                "UPDATE books SET seo_index_owner='shadow',shadow_enabled=TRUE WHERE id={}",
                self.book
            ),
        );
    }
}

#[async_trait::async_trait]
impl FreeChapterStore for SeoOwnerChangeAfterSource {
    async fn put_immutable(
        &self,
        _object: &FreeChapterObject,
        _bytes: &[u8],
    ) -> Result<(), StorageError> {
        Err(StorageError::Invalid)
    }

    async fn get_verified(&self, object: &FreeChapterObject) -> Result<Vec<u8>, StorageError> {
        let bytes = self.store.get_verified(object).await?;
        self.withdraw_index_owner();
        Ok(bytes)
    }

    async fn get_verified_pack(
        &self,
        frame: &ValidatedPackReference,
    ) -> Result<Vec<u8>, StorageError> {
        let bytes = self.store.get_verified_pack(frame).await?;
        self.withdraw_index_owner();
        Ok(bytes)
    }

    async fn presign_verified(
        &self,
        _object: &FreeChapterObject,
        _ttl: std::time::Duration,
    ) -> Result<SecretValue, StorageError> {
        Err(StorageError::Invalid)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "disposable PG18 and loopback MinIO only"]
async fn auth_read_claimed_sources_single_and_pack_are_exact_bodyless() {
    for packed in [false, true] {
        let label = if packed {
            "Guest prefix PACK"
        } else {
            "Guest prefix SINGLE"
        };
        let f = Fixture::new(label).await;
        let source = format!(
            "# Глава 1: Начало\nVisible first beginning. {} FIRST_PRIVATE_TAIL\n\n# Глава 2: Далее\nVisible second beginning. {} SECOND_PRIVATE_TAIL",
            "слово ".repeat(120),
            "文字 ".repeat(160),
        );
        f.enqueue(&source).await;
        assert_eq!(
            f.worker(packed).run_one().await.unwrap(),
            ChapterImportWorkerResult::Completed
        );
        assert_eq!(f.count("chapter_publications"), 2);
        assert_eq!(
            f.count("free_chapter_storage_objects"),
            if packed { 0 } else { 2 }
        );
        // Existing isolated import fixture starts as a draft. Only this test
        // book is made basic/public and prepared; rollout remains closed.
        pg(
            &f.url,
            &format!(
                "UPDATE books SET visibility='public',access_level='basic',
                                  guest_policy_revision=1 WHERE id={}",
                f.book
            ),
        );
        let repo = PgGuestPrefix::new(f.catalog.pool().clone());
        let references = PgFreeS3Ref::new(f.catalog.pool().clone());
        let outbox = PgOutbox::new(f.catalog.pool().clone());
        let store = S3FreeChapterStore::new(f.client.clone(), BUCKET.to_owned()).unwrap();
        let page = repo.enqueue_missing_page(f.book, 1, 0, 64).await.unwrap();
        assert_eq!(page.enqueued, 2);
        assert_eq!(page.next_after_chapter_no, None);
        let worker = GuestPrefixConsumer::new(&f.catalog);
        for index in 0..2 {
            let claim = outbox
                .claim_next_for_consumer(GUEST_PREFIX_EVENT, GUEST_PREFIX_CONSUMER)
                .await
                .unwrap()
                .unwrap();
            let job = repo
                .claimed_job(&claim.id, claim.lease_epoch)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(job.target().book_id, f.book);
            let chapter = job.target().chapter_id;
            let single = references
                .current_single_session(chapter, None)
                .await
                .unwrap();
            let pack = references
                .current_pack_session(chapter, None)
                .await
                .unwrap();
            let selected = if packed {
                assert!(single.is_none(), "active PACK cannot downgrade to SINGLE");
                pack.unwrap()
            } else {
                assert!(pack.is_none());
                single.unwrap()
            };
            assert_eq!(selected.edition.version_id, job.target().version_id);
            assert_eq!(selected.policy_revision, 1);
            assert!(!selected.requires_same_origin);
            if packed {
                assert!(selected.generation.is_some());
            }
            let plan = repo.claimed_source(&job).await.unwrap().unwrap();
            assert!(match plan {
                GuestPrefixSource::Pack { .. } => packed,
                GuestPrefixSource::Single(_) => !packed,
                GuestPrefixSource::Legacy(_) | GuestPrefixSource::Encrypted { .. } => false,
            });
            assert_eq!(
                prepare_verified_job(&repo, &job, &store, "tor-other-private-ci").await,
                Err(AuthorError::Unavailable)
            );
            if index == 0 {
                assert_eq!(
                    prepare_verified_job(&repo, &job, &store, BUCKET).await,
                    Ok(Some(GuestPrefixPreparation::Stored))
                );
                assert_eq!(
                    prepare_verified_job(&repo, &job, &store, BUCKET).await,
                    Ok(Some(GuestPrefixPreparation::AlreadyStored))
                );
                assert!(outbox
                    .acknowledge(&claim.id, claim.lease_epoch, GUEST_PREFIX_CONSUMER)
                    .await
                    .unwrap());
            } else {
                // Exercise the real consumer's retry/ack over both physical
                // transports without another queue or a mocked provider.
                outbox
                    .release_unfinished(&claim.id, claim.lease_epoch)
                    .await
                    .unwrap();
                assert_eq!(
                    worker
                        .run_one_verified(&store, "tor-other-private-ci")
                        .await
                        .unwrap(),
                    GuestPrefixWorkerOutcome::RetryScheduled
                );
                pg(
                    &f.url,
                    &format!(
                        "UPDATE outbox_events SET next_attempt_at=clock_timestamp()
                         WHERE id='{}'::uuid AND delivered_at IS NULL",
                        claim.id
                    ),
                );
                assert_eq!(
                    worker.run_one_verified(&store, BUCKET).await.unwrap(),
                    GuestPrefixWorkerOutcome::Prepared(GuestPrefixPreparation::Stored)
                );
            }
            let text = pg(
                &f.url,
                &format!(
                    "SELECT prefix_text FROM chapter_version_guest_prefixes WHERE version_id={}",
                    job.target().version_id
                ),
            );
            assert!(text.contains("Visible") && text.contains("beginning."));
            assert!(!text.contains("PRIVATE_TAIL"));
            assert!(text.chars().count() <= 2_000 && text.len() <= 8_000);
        }
        assert!(outbox
            .claim_next_for_consumer(GUEST_PREFIX_EVENT, GUEST_PREFIX_CONSUMER)
            .await
            .unwrap()
            .is_none());
        let chapter: i64 = pg(
            &f.url,
            &format!("SELECT min(id) FROM chapters WHERE book_id={}", f.book),
        )
        .parse()
        .unwrap();
        let search = PgSearch::new(f.catalog.pool().clone());
        let reader = PgReader::new(f.catalog.pool().clone());
        assert!(
            prepare_pg(&search, &reader, u64::try_from(chapter).unwrap())
                .await
                .unwrap()
                .is_none()
        );
        let proof = prepare_with_store(
            &search,
            &reader,
            u64::try_from(chapter).unwrap(),
            &f.author(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(proof.candidate().policy_revision, 1);
        assert!(proof.chapter().body_markdown.contains("FIRST_PRIVATE_TAIL"));
        assert!(!proof
            .chapter()
            .body_markdown
            .contains("SECOND_PRIVATE_TAIL"));
        let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
        let path = format!("/reader/{chapter}");
        let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
        assert_eq!(page.identity(), proof.candidate());
        let generation = chapter;
        let bucket = u32::try_from((chapter - 1) / 10_000).unwrap();
        assert!(page.persist_evidence(&search, generation).await.unwrap());
        assert_eq!(
            search
                .seo_verified_chapters_in_bucket(generation, bucket)
                .await
                .unwrap(),
            vec![proof.candidate()]
        );
        let response = page.into_response();
        assert_eq!(response.headers()["x-robots-tag"], "index,follow");
        let body = axum::body::to_bytes(response.into_body(), 2_000_000)
            .await
            .unwrap();
        let html = std::str::from_utf8(&body).unwrap();
        assert!(html.contains("FIRST_PRIVATE_TAIL"));
        assert!(!html.contains("SECOND_PRIVATE_TAIL"));
        assert!(!html.contains("data-free-s3-chapter="));

        let changing = tor_web::free_author_publish::PgFreeAuthorPublisher::new(
            tor_books::repositories::free_s3_publish::PgFreeS3Publication::new(
                f.catalog.pool().clone(),
            ),
            SeoOwnerChangeAfterSource {
                store,
                url: f.url.clone(),
                book: f.book,
            },
            BUCKET.to_owned(),
        )
        .unwrap();
        assert!(
            prepare_with_store(&search, &reader, u64::try_from(chapter).unwrap(), &changing)
                .await
                .unwrap()
                .is_none()
        );
        assert!(search
            .seo_verified_chapters_in_bucket(generation, bucket)
            .await
            .unwrap()
            .is_empty());
        pg(
            &f.url,
            &format!(
                "UPDATE books SET seo_index_owner='pandaolate',shadow_enabled=FALSE WHERE id={}",
                f.book
            ),
        );
        if packed {
            let placement = tor_books::repositories::free_pack_attach::PgFreePackCatalog::new(
                f.catalog.pool().clone(),
            );
            let record = references
                .current_pack_session(chapter, None)
                .await
                .unwrap()
                .unwrap();
            let edition = &record.edition;
            let generation = record.generation.unwrap();
            assert!(placement
                .active_verified_free_range_at_generation(
                    chapter,
                    edition.version_id,
                    edition.sha256,
                    edition.size_bytes,
                    &edition.bucket,
                    generation + 1,
                )
                .await
                .unwrap()
                .is_none());
            let provider = S3PackFrameStore::new(f.client.clone());
            let (_, bytes) = read_authorized_active(
                &references,
                &placement,
                &provider,
                chapter,
                None,
                FreePackReadMode::Published,
            )
            .await
            .unwrap();
            assert!(String::from_utf8_lossy(&bytes).contains("PRIVATE_TAIL"));
            let changed = PolicyChangeAfterRange {
                store: provider,
                url: f.url.clone(),
                book: f.book,
            };
            assert!(matches!(
                read_authorized_active(
                    &references,
                    &placement,
                    &changed,
                    chapter,
                    None,
                    FreePackReadMode::Published,
                )
                .await,
                Err(StorageError::Conflict)
            ));
        }
        pg(
            &f.url,
            &format!(
                "UPDATE books SET guest_policy_revision=2,lifecycle_status='pending_deletion' WHERE id={}",
                f.book
            ),
        );
        let updated = if packed {
            let current = references.current_pack_session(chapter, None).await;
            current.unwrap()
        } else {
            let current = references.current_single_session(chapter, None).await;
            current.unwrap()
        }
        .unwrap();
        assert_eq!(updated.policy_revision, 2);
        assert!(search
            .seo_verified_chapters_in_bucket(generation, bucket)
            .await
            .unwrap()
            .is_empty());
        pg(
            &f.url,
            &format!("DELETE FROM seo_chapter_delivery_evidence WHERE chapter_id={chapter}"),
        );
        pg(
            &f.url,
            &format!("UPDATE chapters SET admin_hold=TRUE WHERE id={chapter}"),
        );
        assert!(references
            .current_single_session(chapter, None)
            .await
            .unwrap()
            .is_none());
        assert!(references
            .current_pack_session(chapter, None)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            pg(
                &f.url,
                &format!(
                    "SELECT count(*) FROM chapter_versions v JOIN chapters c ON c.id=v.chapter_id
                     WHERE c.book_id={} AND v.body_markdown IS NOT NULL",
                    f.book
                )
            ),
            "0"
        );
        assert_eq!(
            pg(
                &f.url,
                &format!(
                    "SELECT count(*) FROM chapter_version_guest_prefixes g
                     JOIN chapters c ON c.id=g.chapter_id WHERE c.book_id={}",
                    f.book
                )
            ),
            "2"
        );
    }
}
