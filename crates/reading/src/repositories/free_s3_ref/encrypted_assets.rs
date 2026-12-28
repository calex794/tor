//! Asset-bearing editions reuse the same C current and saved ACL queries.
//! The existing body-only reader continues to exclude images until its
//! renderer and asset transport are accepted together.
use super::PgFreeS3Ref;
use crate::services::paid_delivery::{
    AssetBearingFreePort, CurrentEncryptedFreeRef, SavedEncryptedFreeRef,
};
use async_trait::async_trait;
use tor_contracts::paid_delivery::{ChapterVersionRef, DeliveryError, PositiveId};

#[async_trait]
impl AssetBearingFreePort for PgFreeS3Ref {
    async fn current_with_assets(
        &self,
        chapter: PositiveId,
        digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentEncryptedFreeRef>, DeliveryError> {
        self.current_encrypted_scope(chapter, digest, true).await
    }

    async fn saved_with_assets(
        &self,
        pinned: ChapterVersionRef,
        digest: &[u8; 32],
    ) -> Result<Option<SavedEncryptedFreeRef>, DeliveryError> {
        self.saved_encrypted_scope(pinned, digest, true).await
    }
}
