//! Adapted from NEwBOO image-worker at commit 17125ef758a791e9630505c14d24f7fe65aed228.
//! Versioned WebP recipes: existing v1 jobs remain lossless; new v2 jobs
//! use lossy quality 85 for opaque art and lossless for transparent images.
//! This library performs no I/O, does not build S3 keys and does not authorize uploads.
mod decode;
mod encode_webp;
mod transform;
mod validate;

mod orchestrator;
mod team_media;
pub use orchestrator::{
    process_cover, process_cover_with_recipe, ImageVariant, COVER_CARD, COVER_MAIN,
    LEGACY_RECIPE_VERSION, RECIPE_VERSION,
};
pub use team_media::{process_team_image, TeamImageKind, TEAM_IMAGE_RECIPE};

/// Limits for an untrusted uploaded cover; independent of HTTP Content-Length.
/// Validate an author's source without generating variants or writing to S3.
pub fn validate_cover_source(bytes: &[u8], mime: &str) -> Result<(), ImagePipelineError> {
    validate::validate_input(bytes, mime)?;
    let _ = decode::decode_image(bytes)?;
    Ok(())
}

/// Uploaded and imported covers may contain ordinary camera, color-profile or text metadata.
/// Return a cleaned source only when needed; otherwise keep the original bytes.
/// Both paths must pass the existing strict validator and bounded decode before
/// the caller is allowed to store a source.
pub fn prepare_cover_source(
    bytes: &[u8],
    mime: &str,
) -> Result<Option<Vec<u8>>, ImagePipelineError> {
    let cleaned = match validate::validate_input(bytes, mime) {
        Ok(()) => None,
        Err(ImagePipelineError::MetadataForbidden) => validate::strip_cover_metadata(bytes, mime)?,
        Err(error) => return Err(error),
    };
    if let Some(ref cleaned) = cleaned {
        validate::validate_input(cleaned, mime)?;
    }
    let _ = decode::decode_image(cleaned.as_deref().unwrap_or(bytes))?;
    Ok(cleaned)
}

pub const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_SOURCE_SIDE: u32 = 5_000;
pub const MAX_SOURCE_PIXELS: u64 = 24_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImagePipelineError {
    EmptySource,
    SourceTooLarge,
    UnsupportedFormat,
    ContentTypeMismatch,
    InvalidContainer,
    MetadataForbidden,
    AnimationForbidden,
    TrailingData,
    DimensionsExceeded,
    Decode(String),
    Transform(String),
    Encode(String),
}

impl std::fmt::Display for ImagePipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ImagePipelineError {}
