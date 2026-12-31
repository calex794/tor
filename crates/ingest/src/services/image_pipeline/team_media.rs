//! TEAM-04C1: Team art uses the bounded cover decoder, not a Book cover job.
use super::{
    decode::decode_image,
    encode_webp::{encode_webp_lossless, encode_webp_lossy},
    transform::resize_to_fill,
    validate::{strip_cover_metadata, validate_input},
    ImagePipelineError, ImageVariant, MAX_SOURCE_BYTES,
};

pub const TEAM_IMAGE_RECIPE: &str = "tor-team-art-webp-q85-v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TeamImageKind {
    Cover,
    Banner,
}

impl TeamImageKind {
    fn dimensions(self) -> (&'static str, u32, u32) {
        match self {
            Self::Cover => ("cover", 380, 570),
            Self::Banner => ("banner", 1200, 300),
        }
    }
}

/// Center-crop and re-encode one Team image; the client cannot select its
/// output dimensions, codec, storage path or publication status.
/// The HTTP caller must run this on a bounded blocking worker.
pub fn process_team_image(
    source: &[u8],
    mime: &str,
    kind: TeamImageKind,
) -> Result<ImageVariant, ImagePipelineError> {
    let cleaned = match validate_input(source, mime) {
        Ok(()) => None,
        Err(ImagePipelineError::MetadataForbidden) => strip_cover_metadata(source, mime)?,
        Err(error) => return Err(error),
    };
    let bytes = cleaned.as_deref().unwrap_or(source);
    if cleaned.is_some() {
        validate_input(bytes, mime)?;
    }
    let image = decode_image(bytes)?;
    let (name, width, height) = kind.dimensions();
    let resized = if image.width() == width && image.height() == height {
        image
    } else {
        resize_to_fill(&image, width, height)?
    };
    let transparent = resized.to_rgba8().pixels().any(|pixel| pixel.0[3] != 255);
    let (bytes, encoding) = if transparent {
        (encode_webp_lossless(&resized)?, "webp-lossless")
    } else {
        (encode_webp_lossy(&resized)?, "webp-lossy-q85")
    };
    if bytes.is_empty() || bytes.len() > MAX_SOURCE_BYTES {
        return Err(ImagePipelineError::Encode(
            "Team art output exceeds limit".into(),
        ));
    }
    Ok(ImageVariant {
        name,
        width,
        height,
        content_type: "image/webp",
        encoding,
        bytes,
    })
}
