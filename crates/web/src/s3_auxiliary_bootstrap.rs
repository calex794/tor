//! S025/S023: separate capability adapters for one startup composition.
//! The caller retains independent feature, environment and worker gates.
use std::{error::Error, sync::Arc};

#[cfg(feature = "s3-covers")]
use tor_ingest::services::cover_jobs::CoverObjectStore;
#[cfg(feature = "s3-chapter-import")]
use tor_imports::services::ChapterImportObjectStore;

/// Load each capability independently, preserving the existing SDK chain.
/// Do not cache across capabilities, merge buckets, or read admin profiles.
async fn client() -> aws_sdk_s3::Client {
    let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
    aws_sdk_s3::Client::new(&config)
}

#[cfg(feature = "s3-covers")]
pub(super) async fn covers(
    bucket: String,
    cdn: Option<&tor_web::cover_cdn_config::CoverCdnConfig>,
) -> Result<Arc<dyn CoverObjectStore>, Box<dyn Error>> {
    let store = tor_ingest::repositories::s3::S3CoverStore::new(client().await, bucket)?;
    let store = if let Some(cdn) = cdn {
        store.with_public_cdn(cdn.bucket.clone(), cdn.origin.clone())?
    } else {
        store
    };
    Ok(Arc::new(store))
}

#[cfg(feature = "s3-chapter-import")]
pub(super) async fn chapter_import(
    bucket: String,
) -> Result<Arc<dyn ChapterImportObjectStore>, Box<dyn Error>> {
    let store = tor_imports::repositories::s3::S3ChapterImportStore::new(client().await, bucket)
        .map_err(|_| "Invalid TOR_CHAPTER_IMPORT_S3_BUCKET")?;
    Ok(Arc::new(store))
}
