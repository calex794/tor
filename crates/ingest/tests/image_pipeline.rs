//! Deterministic real-format regression tests for the ported NEwBOO pipeline.
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use std::io::Cursor;
use tor_ingest::services::image_pipeline::{
    prepare_cover_source, process_cover, process_cover_with_recipe, resolve_cover_upload_mime,
    validate_cover_source, ImagePipelineError as Error, COVER_CARD, COVER_MAIN,
    LEGACY_RECIPE_VERSION, MAX_SOURCE_BYTES, RECIPE_VERSION,
};

fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    image.write_to(&mut cursor, format).expect("encode fixture");
    cursor.into_inner()
}

fn colored_landscape() -> DynamicImage {
    // With center-crop-to-portrait, the red and blue edges disappear.
    let image = RgbImage::from_fn(120, 60, |x, _| {
        if x < 30 {
            Rgb([255, 0, 0])
        } else if x >= 90 {
            Rgb([0, 0, 255])
        } else {
            Rgb([0, 255, 0])
        }
    });
    DynamicImage::ImageRgb8(image)
}

#[test]
fn legacy_recipe_generates_both_decodable_lossless_webp_variants() {
    let original = encode(&colored_landscape(), ImageFormat::Png);
    let variants =
        process_cover_with_recipe(&original, "image/png", LEGACY_RECIPE_VERSION).unwrap();
    assert_eq!(variants.len(), 2);
    assert_eq!(LEGACY_RECIPE_VERSION, "newboo-cover-lossless-webp-v1");
    assert_eq!(RECIPE_VERSION, "tor-cover-webp-lossy-q85-v2");
    for (variant, expected) in variants.iter().zip([COVER_MAIN, COVER_CARD]) {
        assert_eq!((variant.name, variant.width, variant.height), expected);
        assert_eq!(variant.encoding, "webp-lossless");
        assert_eq!(variant.content_type, "image/webp");
        let decoded = image::load_from_memory_with_format(&variant.bytes, ImageFormat::WebP)
            .expect("read real encoded WebP");
        assert_eq!(
            (decoded.width(), decoded.height()),
            (expected.1, expected.2)
        );
        let center = decoded
            .to_rgba8()
            .get_pixel(expected.1 / 2, expected.2 / 2)
            .0;
        assert_eq!(center, [0, 255, 0, 255]); // center of crop
    }
}

#[test]
fn opaque_book_art_uses_lossy_v2_while_existing_jobs_keep_lossless_v1() {
    // Deterministic high-frequency art: the lossy codec should be smaller,
    // and the legacy recipe must stay reproducible after a worker upgrade.
    let pixels = RgbImage::from_fn(380, 570, |x, y| {
        let n = (x.wrapping_mul(1_103_515_245) ^ y.wrapping_mul(2_654_435_761))
            .wrapping_add(x.wrapping_mul(y.wrapping_add(17)));
        Rgb([n as u8, (n >> 8) as u8, (n >> 16) as u8])
    });
    let original = encode(&DynamicImage::ImageRgb8(pixels), ImageFormat::Png);
    let lossy = process_cover_with_recipe(&original, "image/png", RECIPE_VERSION).unwrap();
    let legacy = process_cover_with_recipe(&original, "image/png", LEGACY_RECIPE_VERSION).unwrap();
    assert_eq!(lossy.len(), 2);
    for (new, old) in lossy.iter().zip(legacy.iter()) {
        assert_eq!(new.encoding, "webp-lossy-q85");
        assert_eq!(old.encoding, "webp-lossless");
        assert_eq!(new.content_type, "image/webp");
        assert_eq!(old.content_type, "image/webp");
        assert_eq!((new.width, new.height), (old.width, old.height));
        let decoded = image::load_from_memory_with_format(&new.bytes, ImageFormat::WebP)
            .expect("decode libwebp lossy output");
        assert_eq!((decoded.width(), decoded.height()), (new.width, new.height));
        assert!(
            new.bytes.len() < old.bytes.len(),
            "lossy should beat v1 on photographic noise"
        );
    }
    // This also verifies the old recipe has not silently changed on upgrade.
    let replay = process_cover_with_recipe(&original, "image/png", LEGACY_RECIPE_VERSION).unwrap();
    assert_eq!(legacy, replay);
    assert_eq!(legacy, process_cover(&original, "image/png").unwrap());
}

#[test]
fn unknown_recipe_fails_closed_before_any_encoding() {
    let source = encode(&colored_landscape(), ImageFormat::Png);
    assert!(matches!(
        process_cover_with_recipe(&source, "image/png", "unknown-codec-v99"),
        Err(Error::Encode(_))
    ));
}

#[test]
fn real_jpeg_and_webp_sources_work() {
    let source = colored_landscape();
    let jpeg = encode(&source, ImageFormat::Jpeg);
    let webp = encode(&source, ImageFormat::WebP);
    for (mime, data) in [("image/jpeg", jpeg), ("image/webp", webp)] {
        let variants = process_cover(&data, mime).unwrap();
        assert_eq!(variants.len(), 2);
        assert!(variants.iter().all(|v| !v.bytes.is_empty()));
        assert_eq!(variants[0].width, 380);
        assert_eq!(variants[1].height, 220);
    }
}

#[test]
fn transparent_input_keeps_alpha_and_is_lossless() {
    let img = RgbaImage::from_pixel(60, 90, Rgba([15, 120, 200, 78]));
    let png = encode(&DynamicImage::ImageRgba8(img), ImageFormat::Png);
    let outputs = process_cover(&png, "image/png").unwrap();
    assert!(outputs.iter().all(|v| v.encoding == "webp-lossless"));
    let main = image::load_from_memory_with_format(&outputs[0].bytes, ImageFormat::WebP)
        .expect("decode lossless output")
        .to_rgba8();
    assert_eq!(main.get_pixel(190, 285).0, [15, 120, 200, 78]);
}

#[test]
fn rejects_unsupported_mismatched_and_oversized_sources() {
    assert_eq!(
        process_cover(&[], "image/png").unwrap_err(),
        Error::EmptySource
    );
    assert_eq!(
        process_cover(&vec![0; MAX_SOURCE_BYTES + 1], "image/png").unwrap_err(),
        Error::SourceTooLarge
    );
    assert_eq!(
        process_cover(b"not an image", "image/png").unwrap_err(),
        Error::UnsupportedFormat
    );
    let png = encode(&colored_landscape(), ImageFormat::Png);
    assert_eq!(
        process_cover(&png, "image/jpeg").unwrap_err(),
        Error::ContentTypeMismatch
    );
}

#[test]
fn rejects_png_metadata_animation_and_trailing_data() {
    let png = encode(&colored_landscape(), ImageFormat::Png);
    // Add an EXIF chunk before the terminal IEND; rejection precedes CRC checks.
    let mut exif = png[..png.len() - 12].to_vec();
    exif.extend_from_slice(&[0, 0, 0, 0]);
    exif.extend_from_slice(b"eXIf");
    exif.extend_from_slice(&[0, 0, 0, 0]);
    exif.extend_from_slice(&png[png.len() - 12..]);
    assert_eq!(
        process_cover(&exif, "image/png").unwrap_err(),
        Error::MetadataForbidden
    );
    let mut animated = png[..png.len() - 12].to_vec();
    animated.extend_from_slice(&[0, 0, 0, 0]);
    animated.extend_from_slice(b"acTL");
    animated.extend_from_slice(&[0, 0, 0, 0]);
    animated.extend_from_slice(&png[png.len() - 12..]);
    assert_eq!(
        process_cover(&animated, "image/png").unwrap_err(),
        Error::AnimationForbidden
    );
    let mut appended = png;
    appended.extend_from_slice(b"trailing");
    assert_eq!(
        process_cover(&appended, "image/png").unwrap_err(),
        Error::TrailingData
    );
}

#[test]
fn rejects_jpeg_exif_and_trailing_bytes() {
    let jpeg = encode(&colored_landscape(), ImageFormat::Jpeg);
    let mut with_exif = jpeg[..2].to_vec();
    with_exif.extend_from_slice(&[0xff, 0xe1, 0, 8]);
    with_exif.extend_from_slice(b"Exif\0\0");
    with_exif.extend_from_slice(&jpeg[2..]);
    assert_eq!(
        process_cover(&with_exif, "image/jpeg").unwrap_err(),
        Error::MetadataForbidden
    );
    let mut trailing = jpeg;
    trailing.push(0);
    assert_eq!(
        process_cover(&trailing, "image/jpeg").unwrap_err(),
        Error::TrailingData
    );
}

#[test]
fn opaque_webp_with_icc_is_normalized_without_reencoding() {
    // Real lossy VP8, wrapped exactly like a browser-generated WebP with ICC.
    let original = encode(&colored_landscape(), ImageFormat::Png);
    let variants = process_cover_with_recipe(&original, "image/png", RECIPE_VERSION).unwrap();
    let plain = &variants[0].bytes;
    assert_eq!(&plain[12..16], b"VP8 ");
    let (width, height) = (variants[0].width, variants[0].height);
    let mut tagged = plain[..12].to_vec();
    tagged.extend_from_slice(b"VP8X");
    tagged.extend_from_slice(&10_u32.to_le_bytes());
    tagged.extend_from_slice(&[0x20, 0, 0, 0]);
    tagged.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
    tagged.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
    tagged.extend_from_slice(b"ICCP");
    tagged.extend_from_slice(&456_u32.to_le_bytes());
    tagged.extend_from_slice(&[0; 456]); // Opaque profile, discarded before decoding.
    tagged.extend_from_slice(&plain[12..]);
    let size = (tagged.len() - 8) as u32;
    tagged[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(
        resolve_cover_upload_mime(&tagged, Some("application/octet-stream")),
        Ok("image/webp")
    );
    assert_eq!(resolve_cover_upload_mime(&tagged, None), Ok("image/webp"));
    assert_eq!(
        resolve_cover_upload_mime(&tagged, Some("image/png")),
        Err(Error::ContentTypeMismatch)
    );
    assert_eq!(
        resolve_cover_upload_mime(b"<svg/>", Some("application/octet-stream")),
        Err(Error::UnsupportedFormat)
    );
    assert_eq!(
        validate_cover_source(&tagged, "image/webp"),
        Err(Error::MetadataForbidden)
    );
    let cleaned = prepare_cover_source(&tagged, "image/webp")
        .unwrap()
        .unwrap();
    assert_eq!(&cleaned, plain);
    assert_eq!(prepare_cover_source(&cleaned, "image/webp").unwrap(), None);
    assert_eq!(
        image::load_from_memory(&cleaned).unwrap().to_rgba8(),
        image::load_from_memory(plain).unwrap().to_rgba8()
    );

    let mut wrong_canvas = tagged.clone();
    wrong_canvas[24] ^= 1;
    assert_eq!(
        prepare_cover_source(&wrong_canvas, "image/webp"),
        Err(Error::InvalidContainer)
    );
    let mut animated = tagged.clone();
    animated[20] |= 2;
    assert_eq!(
        prepare_cover_source(&animated, "image/webp"),
        Err(Error::AnimationForbidden)
    );
    tagged.push(0);
    assert_eq!(
        prepare_cover_source(&tagged, "image/webp"),
        Err(Error::TrailingData)
    );
}

#[test]
fn rejects_webp_animation_and_trailing_bytes() {
    let mut webp = encode(&colored_landscape(), ImageFormat::WebP);
    webp.extend_from_slice(b"ANIM");
    webp.extend_from_slice(&0_u32.to_le_bytes());
    let length = (webp.len() - 8) as u32;
    webp[4..8].copy_from_slice(&length.to_le_bytes());
    assert_eq!(
        process_cover(&webp, "image/webp").unwrap_err(),
        Error::AnimationForbidden
    );
    webp.push(0);
    assert_eq!(
        process_cover(&webp, "image/webp").unwrap_err(),
        Error::TrailingData
    );
}

#[test]
fn oversized_png_header_is_rejected_before_allocating_pixels() {
    let mut png = encode(&colored_landscape(), ImageFormat::Png);
    png[16..20].copy_from_slice(&6_000_u32.to_be_bytes());
    assert_eq!(
        process_cover(&png, "image/png").unwrap_err(),
        Error::DimensionsExceeded
    );
}

#[test]
fn imported_jpeg_discards_metadata_without_reencoding() {
    let jpeg = encode(&colored_landscape(), ImageFormat::Jpeg);
    let mut tagged = jpeg[..2].to_vec();
    tagged.extend_from_slice(&[0xff, 0xe1, 0, 8]);
    tagged.extend_from_slice(b"Exif\0\0");
    tagged.extend_from_slice(&[0xff, 0xe2, 0, 14]);
    tagged.extend_from_slice(b"ICC_PROFILE\0");
    tagged.extend_from_slice(&jpeg[2..]);
    assert_eq!(
        validate_cover_source(&tagged, "image/jpeg"),
        Err(Error::MetadataForbidden)
    );
    let cleaned = prepare_cover_source(&tagged, "image/jpeg")
        .unwrap()
        .unwrap();
    assert_eq!(cleaned, jpeg);
    assert_eq!(prepare_cover_source(&cleaned, "image/jpeg").unwrap(), None);
    assert_eq!(
        prepare_cover_source(&tagged, "image/png"),
        Err(Error::ContentTypeMismatch)
    );
    tagged.push(0);
    assert_eq!(
        prepare_cover_source(&tagged, "image/jpeg"),
        Err(Error::TrailingData)
    );
}

#[test]
fn imported_png_discards_metadata_but_not_animation_or_trailing_bytes() {
    let png = encode(&colored_landscape(), ImageFormat::Png);
    let mut tagged = png[..png.len() - 12].to_vec();
    // Metadata is discarded as opaque bytes, never parsed by the decoder.
    tagged.extend_from_slice(&[0, 0, 0, 0]);
    tagged.extend_from_slice(b"eXIf");
    tagged.extend_from_slice(&[0, 0, 0, 0]);
    let before_iend = tagged.clone();
    tagged.extend_from_slice(&png[png.len() - 12..]);
    assert_eq!(
        validate_cover_source(&tagged, "image/png"),
        Err(Error::MetadataForbidden)
    );
    assert_eq!(
        prepare_cover_source(&tagged, "image/png").unwrap(),
        Some(png.clone())
    );
    let mut animated = before_iend;
    animated.extend_from_slice(&[0, 0, 0, 0]);
    animated.extend_from_slice(b"acTL");
    animated.extend_from_slice(&[0, 0, 0, 0]);
    animated.extend_from_slice(&png[png.len() - 12..]);
    assert_eq!(
        prepare_cover_source(&animated, "image/png"),
        Err(Error::AnimationForbidden)
    );
    tagged.push(0);
    assert_eq!(
        prepare_cover_source(&tagged, "image/png"),
        Err(Error::TrailingData)
    );
}

#[test]
fn imported_webp_discards_exif_and_clears_only_its_feature_flag() {
    let original = colored_landscape();
    let mut tagged = encode(&original, ImageFormat::WebP);
    if &tagged[12..16] == b"VP8X" {
        tagged[20] |= 0x08;
    } else {
        // Extended WebP canvas, 120 x 60, with EXIF and no animation.
        let mut header = b"VP8X".to_vec();
        header.extend_from_slice(&10_u32.to_le_bytes());
        header.extend_from_slice(&[0x08, 0, 0, 0, 119, 0, 0, 59, 0, 0]);
        tagged.splice(12..12, header);
    }
    tagged.extend_from_slice(b"EXIF");
    tagged.extend_from_slice(&4_u32.to_le_bytes());
    tagged.extend_from_slice(b"Exif");
    let size = (tagged.len() - 8) as u32;
    tagged[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(
        validate_cover_source(&tagged, "image/webp"),
        Err(Error::MetadataForbidden)
    );
    let cleaned = prepare_cover_source(&tagged, "image/webp")
        .unwrap()
        .unwrap();
    assert_eq!(cleaned[20] & 0x08, 0);
    assert_eq!(cleaned.len() + 12, tagged.len());
    assert_eq!(
        image::load_from_memory_with_format(&cleaned, ImageFormat::WebP)
            .unwrap()
            .to_rgba8(),
        original.to_rgba8()
    );
    tagged.extend_from_slice(b"ANIM");
    tagged.extend_from_slice(&0_u32.to_le_bytes());
    let size = (tagged.len() - 8) as u32;
    tagged[4..8].copy_from_slice(&size.to_le_bytes());
    assert_eq!(
        prepare_cover_source(&tagged, "image/webp"),
        Err(Error::AnimationForbidden)
    );
}

#[test]
fn team_art_has_independent_fixed_recipes_and_rejects_bad_sources() {
    use tor_ingest::services::image_pipeline::{
        process_team_image, TeamImageKind, TEAM_IMAGE_RECIPE,
    };

    let image = colored_landscape();
    let source = encode(&image, ImageFormat::Png);
    assert_eq!(TEAM_IMAGE_RECIPE, "tor-team-art-webp-q85-v1");
    for (kind, name, width, height) in [
        (TeamImageKind::Cover, "cover", 380, 570),
        (TeamImageKind::Banner, "banner", 1200, 300),
    ] {
        let output = process_team_image(&source, "image/png", kind).unwrap();
        assert_eq!(
            (output.name, output.width, output.height),
            (name, width, height)
        );
        assert_eq!(output.content_type, "image/webp");
        assert_eq!(output.encoding, "webp-lossy-q85");
        let decoded = image::load_from_memory_with_format(&output.bytes, ImageFormat::WebP)
            .expect("real WebP");
        assert_eq!((decoded.width(), decoded.height()), (width, height));
        assert_eq!(
            process_team_image(&source, "image/jpeg", kind).unwrap_err(),
            Error::ContentTypeMismatch
        );
        assert_eq!(
            process_team_image(b"<svg></svg>", "image/svg+xml", kind).unwrap_err(),
            Error::UnsupportedFormat
        );
        let mut trailing = source.clone();
        trailing.extend_from_slice(b"trailing");
        assert!(process_team_image(&trailing, "image/png", kind).is_err());
    }
    let transparent = encode(
        &DynamicImage::ImageRgba8(RgbaImage::from_pixel(120, 60, Rgba([15, 120, 200, 78]))),
        ImageFormat::Png,
    );
    let banner = process_team_image(&transparent, "image/png", TeamImageKind::Banner).unwrap();
    assert_eq!(banner.encoding, "webp-lossless");
    let rgba = image::load_from_memory_with_format(&banner.bytes, ImageFormat::WebP)
        .unwrap()
        .to_rgba8();
    assert_eq!(rgba.get_pixel(600, 150).0[3], 78);
    assert_eq!(
        process_team_image(
            &vec![0; MAX_SOURCE_BYTES + 1],
            "image/png",
            TeamImageKind::Cover,
        )
        .unwrap_err(),
        Error::SourceTooLarge
    );
    // The existing Book recipe is not changed by introducing Team art.
    assert_eq!(process_cover(&source, "image/png").unwrap()[0].height, 570);
}
