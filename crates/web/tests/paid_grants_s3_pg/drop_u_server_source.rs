//! Real PG/MinIO proof for the server-only encrypted FREE reader source.
//! No route is mounted; fixture policy changes cannot touch production.
use super::*;
use tor_contracts::paid_delivery::VerifiedChapterSourcePort;
use tor_reading::services::paid_delivery::read_current_encrypted_free_source;

pub(super) async fn verify(
    url: &str,
    book: i64,
    pinned: ChapterVersionRef,
    authority: &PgFreeS3Ref,
    store: &dyn VerifiedChapterSourcePort,
    digest: &[u8; 32],
) {
    let source = |session| {
        read_current_encrypted_free_source(authority, store, pinned, session)
    };
    assert_eq!(source(None).await.unwrap().as_deref(), Some(TEXT_V2));
    assert_eq!(
        read_current_encrypted_free_source(
            authority,
            store,
            ChapterVersionRef {
                chapter_id: pinned.chapter_id,
                version_id: PositiveId::new(pinned.version_id.get() + 1).unwrap(),
            },
            None,
        )
        .await
        .unwrap_err(),
        DeliveryError::Conflict
    );
    let identity = authority
        .current_encrypted_free(pinned.chapter_id, None)
        .await
        .unwrap()
        .unwrap();
    let mut wrong_hash = identity.plaintext_sha256;
    wrong_hash[0] ^= 1;
    assert_eq!(
        store
            .read_verified_chapter(pinned, &identity.encrypted, &wrong_hash)
            .await
            .unwrap_err(),
        DeliveryError::Invalid
    );
    pg(
        url,
        &format!(
            "UPDATE books SET guest_read_mode='login_preview',
             guest_open_through_chapter_no=0,guest_policy_revision=guest_policy_revision+1
             WHERE id={book}"
        ),
    );
    assert_eq!(source(None).await.unwrap(), None);
    let authorized = authority
        .current_encrypted_free(pinned.chapter_id, Some(digest))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(authorized.access, CurrentFreeAccess::Restricted);
    assert_eq!(authorized.pinned, pinned);
    assert_eq!(authorized.encrypted, identity.encrypted);
    assert_eq!(
        source(Some(digest)).await.unwrap().as_deref(),
        Some(TEXT_V2)
    );
    assert_eq!(
        source(Some(&[0; 32])).await.unwrap(),
        None
    );
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert_eq!(source(Some(digest)).await.unwrap(), None);
    pg(
        url,
        &format!(
            "UPDATE books SET admin_hold=false,guest_read_mode='open',
             guest_policy_revision=guest_policy_revision+1 WHERE id={book}"
        ),
    );
    assert_eq!(source(None).await.unwrap().as_deref(), Some(TEXT_V2));
    println!("DROP_U_SERVER_VERIFIED_SOURCE_RESTRICTED_SESSION_NO_GUEST_FULL_TEXT_OK");
}
