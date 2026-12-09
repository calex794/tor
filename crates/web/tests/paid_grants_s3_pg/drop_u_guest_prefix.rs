//! Real leased B/G preparation of a bounded prefix from encrypted SINGLE.
use super::*;
use tor_books::repositories::guest_prefix::{GuestPrefixPreparation, PgGuestPrefix};
use tor_contracts::{
    guest_prefix::GuestPrefix,
    paid_delivery::{EncryptedObjectRef, VerifiedChapterSourcePort},
};
use tor_reading::repositories::PgReader;
use tor_web::guest_prefix_worker::{GuestPrefixConsumer, GuestPrefixWorkerOutcome};

struct PolicyChangeAfterRead<'a> {
    source: &'a dyn VerifiedChapterSourcePort,
    url: &'a str,
    book: i64,
}

#[async_trait::async_trait]
impl VerifiedChapterSourcePort for PolicyChangeAfterRead<'_> {
    async fn read_verified_chapter(
        &self,
        pinned: ChapterVersionRef,
        encrypted: &EncryptedObjectRef,
        sha256: &[u8; 32],
    ) -> Result<String, DeliveryError> {
        let body = self
            .source
            .read_verified_chapter(pinned, encrypted, sha256)
            .await?;
        pg(
            self.url,
            &format!(
                "UPDATE books SET guest_policy_revision=guest_policy_revision+1 WHERE id={}",
                self.book
            ),
        );
        Ok(body)
    }
}

pub(super) async fn verify(
    url: &str,
    book: i64,
    pinned: ChapterVersionRef,
    source: &dyn VerifiedChapterSourcePort,
    legacy: &S3FreeChapterStore,
    app: &Router,
) {
    // The calling fixture has already set a one-book login_preview fence.
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
    let repo = PgGuestPrefix::new(pool.clone());
    let reader = PgReader::new(pool);
    let worker = GuestPrefixConsumer::new(&catalog);
    let chapter = pinned.chapter_id.get();
    let version = pinned.version_id.get();
    let revision = scalar(
        url,
        &format!("SELECT guest_policy_revision FROM books WHERE id={book}"),
    );
    let percent = u8::try_from(scalar(
        url,
        &format!("SELECT guest_preview_percent::bigint FROM books WHERE id={book}"),
    ))
    .unwrap();
    let projection = GuestPrefix::from_source(TEXT_V2).unwrap();
    let expected = projection.excerpt(percent).unwrap();
    assert!(!expected.is_empty());
    let excerpt = || reader.guest_chapter_excerpt(u64::try_from(chapter).unwrap(), None);
    assert!(excerpt().await.unwrap().unwrap().text.is_empty());
    assert_eq!(
        repo.enqueue_missing_page(book, revision, 0, 64)
            .await
            .unwrap()
            .enqueued,
        1
    );
    let raced = PolicyChangeAfterRead { source, url, book };
    assert_eq!(
        worker
            .run_one_verified_with_encrypted(legacy, STORE, &raced)
            .await
            .unwrap(),
        GuestPrefixWorkerOutcome::Superseded
    );
    assert!(excerpt().await.unwrap().unwrap().text.is_empty());
    assert_eq!(
        repo.enqueue_missing_page(book, revision + 1, 0, 64)
            .await
            .unwrap()
            .enqueued,
        1
    );
    assert_eq!(
        worker
            .run_one_verified_with_encrypted(legacy, STORE, source)
            .await
            .unwrap(),
        GuestPrefixWorkerOutcome::Prepared(GuestPrefixPreparation::Stored)
    );
    let ready = excerpt().await.unwrap().unwrap();
    assert_eq!(ready.version_id, u64::try_from(version).unwrap());
    assert_eq!(ready.text, expected);
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_version_guest_prefixes g
             JOIN chapter_versions v ON v.chapter_id=g.chapter_id AND v.id=g.version_id
             WHERE g.chapter_id={chapter} AND g.version_id={version}
               AND v.body_markdown IS NULL AND g.source_sha256=v.content_sha256
               AND g.projection_status='ready' AND octet_length(g.prefix_text)<=8000
               AND char_length(g.prefix_text)<=LEAST(2000,g.visible_scalar_count/2)"
            )
        ),
        1
    );
    let response = private_get(app, &format!("/reader/{chapter}"), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
    let html = html_body(response).await;
    assert!(html.contains(expected));
    assert!(!html.contains("Другой текст."));
    assert!(!html.contains("data-free-cipher-origin="));
    assert!(!html.contains("dek_b64u"));
    assert!(!html.contains("ciphertext_url"));
    println!("DROP_U_ENCRYPTED_GUEST_PREFIX_LEASE_AND_BOUNDED_HTTP_OK");
}
