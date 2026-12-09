//! Pure G-05 cover recipes. Do not use on paid chapter assets (different ACL).
use super::decode::decode_image;
use super::encode_webp::{encode_webp_lossless, encode_webp_lossy};
use super::transform::{cascade_resize_base, resize_to_fill};
use super::validate::validate_input;
use super::ImagePipelineError;

pub const COVER_MAIN: (&str, u32, u32) = ("main", 380, 570);
pub const COVER_CARD: (&str, u32, u32) = ("card", 150, 220);
/// Stable v1 recipe for already-enqueued cover jobs and their idempotent retries.
pub const LEGACY_RECIPE_VERSION: &str = "newboo-cover-lossless-webp-v1";
/// A new recipe is required whenever encoding or output changes.
pub const RECIPE_VERSION: &str = "tor-cover-webp-lossy-q85-v2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageVariant {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub content_type: &'static str,
    /// v2 uses lossy WebP for opaque art, lossless WebP for transparency.
    /// Historic v1 jobs always use lossless WebP.
    pub encoding: &'static str,
    pub bytes: Vec<u8>,
}

// Both targets participate in the original max-scale predicate.
// For validated sides (1..=5000), integer thresholds are equivalent
// to the legacy f32 ratios compared with 4.0; crop rounding is unchanged.
fn requires_cascade(width: u32, height: u32) -> bool {
    let width_limit = COVER_MAIN.1.min(COVER_CARD.1) * 4;
    let height_limit = COVER_MAIN.2.min(COVER_CARD.2) * 4;
    width > width_limit || height > height_limit
}

/// Legacy-compatible entry point for direct callers (including package covers).
/// Book-cover worker jobs use process_cover_with_recipe and a stored recipe.
/// Caller remains responsible for storage, authorization and job fencing.
pub fn process_cover(
    source: &[u8],
    declared_content_type: &str,
) -> Result<Vec<ImageVariant>, ImagePipelineError> {
    process_cover_with_recipe(source, declared_content_type, LEGACY_RECIPE_VERSION)
}

/// Preserve old queued jobs: their recorded v1 recipe must never silently
/// switch encoding when the worker binary is upgraded or config is toggled.
pub fn process_cover_with_recipe(
    source: &[u8],
    declared_content_type: &str,
    recipe_version: &str,
) -> Result<Vec<ImageVariant>, ImagePipelineError> {
    let lossy = match recipe_version {
        RECIPE_VERSION => true,
        LEGACY_RECIPE_VERSION => false,
        _ => return Err(ImagePipelineError::Encode("unknown cover recipe".into())),
    };

    validate_input(source, declared_content_type)?;
    let image = decode_image(source)?;
    // Preserve NEwBOO's cascading downscale for extremely large originals.
    let base = if requires_cascade(image.width(), image.height()) {
        cascade_resize_base(&image, COVER_MAIN.1, COVER_MAIN.2)?
    } else {
        image
    };
    let mut outputs = Vec::with_capacity(2);
    for (name, w, h) in [COVER_MAIN, COVER_CARD] {
        let resized = if base.width() == w && base.height() == h {
            base.clone()
        } else {
            resize_to_fill(&base, w, h)?
        };
        // Alpha-bearing covers retain their alpha exactly; WebP lossy would
        // preserve alpha but can change nearby RGB and introduce halos.
        let has_transparency = lossy && resized.to_rgba8().pixels().any(|p| p.0[3] != 255);
        let (bytes, encoding) = if lossy && !has_transparency {
            (encode_webp_lossy(&resized)?, "webp-lossy-q85")
        } else {
            (encode_webp_lossless(&resized)?, "webp-lossless")
        };
        outputs.push(ImageVariant {
            name,
            width: w,
            height: h,
            content_type: "image/webp",
            encoding,
            bytes,
        });
    }
    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_cascade_thresholds_are_strict_and_include_both_targets() {
        assert!(!requires_cascade(600, 880));
        assert!(requires_cascade(601, 880));
        assert!(requires_cascade(600, 881));
        assert!(requires_cascade(1, 5_000));
        assert!(requires_cascade(5_000, 1));
    }

    #[test]
    fn integer_thresholds_match_legacy_ratios_for_every_supported_side() {
        for side in 1_u16..=5_000 {
            let legacy = f32::from(side);
            let width_cascade = (legacy / 380.0).max(legacy / 150.0) > 4.0;
            let height_cascade = (legacy / 570.0).max(legacy / 220.0) > 4.0;
            assert_eq!(requires_cascade(u32::from(side), 1), width_cascade);
            assert_eq!(requires_cascade(1, u32::from(side)), height_cascade);
        }
    }
}
