//! Shared PAID/G-09 startup snapshot; no admin profile or live switch.
use super::PaidFlags;
use crate::{chapter_seo_bootstrap, guest_prefix_bootstrap};
use std::{env, error::Error, sync::Arc};
use tor_books::repositories::PgCatalog;
use tor_contracts::paid_delivery::PrivateObjectDeliveryPort;
use tor_storage::{
    repositories::{paid_delivery::PgPrivateDelivery, s3::S3PrivateStore},
    services::crypto::ContentKeyring,
};

type PaidAuthor = tor_web::PgPaidAuthorPublisher<S3PrivateStore>;
type PendingPreparation<'a> = (
    &'a mut Option<guest_prefix_bootstrap::Pending>,
    &'a mut Option<chapter_seo_bootstrap::Pending>,
);
#[cfg(feature = "s3-free")]
use tor_storage::repositories::paid_delivery::{PgSelectedChapterSource, PgSelectedSingleDelivery};

pub(crate) enum PendingTariff {
    #[cfg(feature = "s3-free")]
    Verified(PgCatalog, Arc<PgSelectedChapterSource<S3PrivateStore>>),
}

pub(crate) fn start_tariff(pending: PendingTariff) -> tokio::task::JoinHandle<()> {
    match pending {
        #[cfg(feature = "s3-free")]
        PendingTariff::Verified(catalog, source) => {
            tor_web::paid_author_publish::start_scheduled_tariff_background(catalog, source)
        }
    }
}

pub(crate) struct PreparedDelivery {
    pub signer: Option<Arc<dyn PrivateObjectDeliveryPort>>,
    pub author: Option<PaidAuthor>,
    pub scheduled_tariff: Option<PendingTariff>,
    #[cfg(feature = "s3-free")]
    pub readers: Option<tor_web::free_reader_http::VerifiedReaderRuntime>,
}

pub(crate) struct PaidS3Startup {
    bucket: String,
    store: S3PrivateStore,
    #[cfg(feature = "s3-free")]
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
            #[cfg(feature = "s3-free")]
            client,
        }))
    }

    pub(crate) fn store(&self) -> S3PrivateStore {
        self.store.clone()
    }
}

/// The independent grant opt-in permits a signer/keyring and defaults to
/// the modern writer. Explicit read-only and legacy modes remain available.
pub(crate) async fn configure_delivery(
    catalog: &PgCatalog,
    flags: PaidFlags,
    snapshot: Option<&PaidS3Startup>,
    preparation: PendingPreparation<'_>,
) -> Result<PreparedDelivery, Box<dyn Error>> {
    #[cfg(not(feature = "s3-free"))]
    let _ = preparation;
    if !flags.grants {
        return Ok(PreparedDelivery {
            signer: None,
            author: None,
            scheduled_tariff: None,
            #[cfg(feature = "s3-free")]
            readers: None,
        });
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
        catalog.pool(),
        snapshot.store(),
        keyring,
        snapshot.bucket.clone(),
    )
    .map_err(|_| "Invalid G paid delivery configuration")?;
    let signer = Arc::new(signer);
    #[cfg(not(feature = "s3-free"))]
    let scheduled_tariff = None;
    #[cfg(feature = "s3-free")]
    let (scheduled_tariff, readers) = if flags.selected_reader {
        use tor_storage::repositories::encrypted_pack_s3::S3EncryptedPackStore;
        let source = Arc::new(PgSelectedChapterSource::new(
            signer.clone(),
            Arc::new(S3EncryptedPackStore::new(snapshot.client.clone())),
        ));
        let scheduled_tariff =
            prepare_selected_workers(catalog, &source, flags.scheduled_tariff, preparation).await?;
        let readers = prepare_public_reader(source, signer.clone(), flags.direct_single_reader)?;
        (scheduled_tariff, Some(readers))
    } else {
        (None, None)
    };
    Ok(PreparedDelivery {
        signer: Some(signer),
        author,
        scheduled_tariff,
        #[cfg(feature = "s3-free")]
        readers,
    })
}

/// Workers always use the selected verified source, never the public grant
/// signer. The direct HTTP rollout has no authority over tariff scheduling,
/// verification, guest-prefix preparation or SEO.
#[cfg(feature = "s3-free")]
async fn prepare_selected_workers(
    catalog: &PgCatalog,
    source: &Arc<PgSelectedChapterSource<S3PrivateStore>>,
    scheduled: bool,
    preparation: PendingPreparation<'_>,
) -> Result<Option<PendingTariff>, Box<dyn Error>> {
    if let Some(prefix) = preparation.0.as_mut() {
        prefix.attach_encrypted(source.clone());
    }
    if let Some(seo) = preparation.1.as_mut() {
        seo.attach_encrypted(source.clone());
    }
    if !scheduled {
        return Ok(None);
    }
    if preparation.0.is_none() || preparation.1.is_none() {
        return Err(
            "DROP-U tariff worker requires prepared guest-prefix and chapter SEO workers".into(),
        );
    }
    let authoring = tor_books::repositories::postgres::PgAuthoring::new(catalog.pool());
    if !matches!(
        tokio::time::timeout(
            std::time::Duration::from_secs(4),
            authoring.probe_paid_opening_worker(),
        )
        .await,
        Ok(Ok(()))
    ) {
        return Err("DROP-U tariff worker schema unavailable".into());
    }
    super::record_tariff_startup(true, true);
    Ok(Some(PendingTariff::Verified(
        catalog.clone(),
        source.clone(),
    )))
}

/// Keep the verified source for PACK, restricted and historical reads even
/// when ordinary SINGLE delivery is direct. This choice never starts a job.
#[cfg(feature = "s3-free")]
fn prepare_public_reader(
    source: Arc<PgSelectedChapterSource<S3PrivateStore>>,
    signer: Arc<PgPrivateDelivery<S3PrivateStore>>,
    direct_single: bool,
) -> Result<tor_web::free_reader_http::VerifiedReaderRuntime, Box<dyn Error>> {
    let readers = tor_web::free_reader_http::VerifiedReaderRuntime::new((source, signer.clone()));
    if !direct_single {
        return Ok(readers);
    }
    let origin = env::var("TOR_PAID_S3_PUBLIC_ORIGIN")
        .map_err(|_| "Missing or invalid TOR_PAID_S3_PUBLIC_ORIGIN")?;
    let direct = Arc::new(PgSelectedSingleDelivery::new(Arc::new(
        signer.with_cached_presign(),
    )));
    Ok(readers.with_direct_single(direct, origin)?)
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
