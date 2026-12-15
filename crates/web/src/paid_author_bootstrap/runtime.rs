//! Shared PAID/G-09 startup snapshot; no admin profile or live switch.
use super::PaidFlags;
use crate::auth_startup::SelectedReaders;
use std::{env, error::Error, sync::Arc};
use tor_books::repositories::PgCatalog;
use tor_contracts::paid_delivery::PrivateObjectDeliveryPort;
use tor_storage::{
    repositories::{
        encrypted_pack_s3::S3EncryptedPackStore,
        paid_delivery::{PgPrivateDelivery, PgSelectedChapterSource},
        s3::S3PrivateStore,
    },
    services::crypto::ContentKeyring,
};

type PaidAuthor = tor_web::PgPaidAuthorPublisher<S3PrivateStore>;
type PreparedDelivery = (
    Option<Arc<dyn PrivateObjectDeliveryPort>>,
    Option<PaidAuthor>,
    Option<SelectedReaders>,
);

pub(crate) struct PaidS3Startup {
    bucket: String,
    store: S3PrivateStore,
    client: aws_sdk_s3::Client,
}

impl PaidS3Startup {
    /// G-09 can be enabled without grants. Do not initialize a keyring here,
    /// or load the SDK configuration when both capabilities are disabled.
    pub(crate) async fn from_environment(required: bool) -> Result<Option<Self>, Box<dyn Error>> {
        if !required {
            return Ok(None);
        }
        let bucket =
            env::var("TOR_PAID_S3_BUCKET").map_err(|_| "Missing or invalid TOR_PAID_S3_BUCKET")?;
        let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
        let client = aws_sdk_s3::Client::new(&config);
        let store = S3PrivateStore::new(client.clone(), bucket.clone())
            .map_err(|_| "Invalid TOR_PAID_S3_BUCKET")?;
        Ok(Some(Self {
            bucket,
            store,
            client,
        }))
    }

    pub(crate) fn store(&self) -> S3PrivateStore {
        self.store.clone()
    }
}

/// Only the independent grant opt-in permits a signer/keyring. Author
/// publication and bodyless publication retain their separate flags.
pub(crate) fn configure_delivery(
    catalog: &PgCatalog,
    flags: PaidFlags,
    snapshot: Option<&PaidS3Startup>,
) -> Result<PreparedDelivery, Box<dyn Error>> {
    if !flags.grants {
        return Ok((None, None, None));
    }
    let snapshot = snapshot.ok_or("Missing PAID S3 startup configuration")?;
    let keyring = Arc::new(
        ContentKeyring::from_environment()
            .map_err(|_| "Invalid private content KEK V1/V2 configuration")?,
    );
    let author = if flags.author {
        let publisher = PaidAuthor::new(
            catalog.clone(),
            snapshot.store(),
            keyring.clone(),
            snapshot.bucket.clone(),
        )
        .map_err(|_| "Invalid paid author publisher configuration")?;
        Some(if flags.s3_only {
            publisher.with_bodyless_http()
        } else {
            publisher
        })
    } else {
        None
    };
    let signer = Arc::new(
        PgPrivateDelivery::with_keyring(
            catalog.pool(),
            snapshot.store(),
            keyring,
            snapshot.bucket.clone(),
        )
        .map_err(|_| "Invalid G paid delivery configuration")?,
    );
    let selected: Option<SelectedReaders> = if flags.selected_reader {
        let packs = Arc::new(S3EncryptedPackStore::new(snapshot.client.clone()));
        let source = Arc::new(PgSelectedChapterSource::new(signer.clone(), packs));
        Some((source, signer.clone()))
    } else {
        None
    };
    Ok((Some(signer), author, selected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disabled_paid_and_operator_do_not_initialize_s3() {
        assert!(PaidS3Startup::from_environment(false)
            .await
            .unwrap()
            .is_none());
    }
}
