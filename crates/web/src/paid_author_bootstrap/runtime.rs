//! Shared PAID/G-09 startup snapshot; no admin profile or live switch.
use super::PaidFlags;
use std::{env, error::Error, sync::Arc};
use tor_books::repositories::PgCatalog;
use tor_contracts::paid_delivery::PrivateObjectDeliveryPort;
use tor_storage::{
    repositories::{paid_delivery::PgPrivateDelivery, s3::S3PrivateStore},
    services::crypto::ContentKeyring,
};

type PaidAuthor = tor_web::PgPaidAuthorPublisher<S3PrivateStore>;
type PreparedDelivery = (
    Option<Arc<dyn PrivateObjectDeliveryPort>>,
    Option<PaidAuthor>,
);

pub(crate) struct PaidS3Startup {
    bucket: String,
    store: S3PrivateStore,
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
        let store = S3PrivateStore::new(aws_sdk_s3::Client::new(&config), bucket.clone())
            .map_err(|_| "Invalid TOR_PAID_S3_BUCKET")?;
        Ok(Some(Self { bucket, store }))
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
        return Ok((None, None));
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
    let signer = PgPrivateDelivery::with_keyring(
        catalog.pool().clone(),
        snapshot.store(),
        keyring,
        snapshot.bucket.clone(),
    )
    .map_err(|_| "Invalid G paid delivery configuration")?;
    Ok((Some(Arc::new(signer)), author))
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
