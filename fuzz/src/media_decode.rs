//! Validate and decode real synthetic raster containers. No S3 or upload.
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::{jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder},
};
use tor_ingest::services::image_pipeline::{
    ImagePipelineError as Error, validate_cover_source,
};

const MIME: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

fn byte(data: &[u8], index: usize) -> u8 {
    data.get(index).copied().unwrap_or_default()
}

fn raster(kind: usize, width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let count = usize::try_from(u64::from(width) * u64::from(height)).unwrap();
    let rgb: Vec<_> = (0..count * 3)
        .map(|n| byte(data, n % data.len().max(1)).wrapping_add(n as u8))
        .collect();
    let mut encoded = Vec::new();
    match kind {
        0 => PngEncoder::new(&mut encoded)
            .write_image(&rgb, width, height, ExtendedColorType::Rgb8).unwrap(),
        1 => JpegEncoder::new_with_quality(&mut encoded, 75)
            .encode(&rgb, width, height, ExtendedColorType::Rgb8).unwrap(),
        _ => {
            let rgba: Vec<_> = rgb.chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255]).collect();
            WebPEncoder::new_lossless(&mut encoded)
                .encode(&rgba, width, height, ExtendedColorType::Rgba8).unwrap();
        }
    }
    encoded
}

// Independently construct checksummed PNG chunks for header/metadata tests.
fn png_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut chunk = (body.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(body);
    let mut crc = !0_u32;
    for &byte in kind.iter().chain(body) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    chunk.extend_from_slice(&(!crc).to_be_bytes());
    chunk
}

fn oversized_png_header(width: u32, height: u32) -> Vec<u8> {
    let mut body = width.to_be_bytes().to_vec();
    body.extend_from_slice(&height.to_be_bytes());
    body.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&png_chunk(b"IHDR", &body));
    bytes
}

fn webp_extra(original: &[u8], kind: &[u8; 4]) -> Vec<u8> {
    let mut altered = original.to_vec();
    altered.extend_from_slice(kind);
    altered.extend_from_slice(&2_u32.to_le_bytes());
    altered.extend_from_slice(b"xx");
    let size = u32::try_from(altered.len() - 8).unwrap();
    altered[4..8].copy_from_slice(&size.to_le_bytes());
    altered
}

fn check_valid_container(kind: usize, bytes: &[u8]) {
    assert_eq!(validate_cover_source(bytes, MIME[kind]), Ok(()));
    assert_eq!(validate_cover_source(bytes, &format!(" {} ", MIME[kind].to_ascii_uppercase())), Ok(()));
    assert_eq!(validate_cover_source(bytes, MIME[(kind + 1) % 3]), Err(Error::ContentTypeMismatch));
    assert!(validate_cover_source(&bytes[..bytes.len() - 1], MIME[kind]).is_err());
    let mut trailing = bytes.to_vec();
    trailing.push(0x41);
    assert_eq!(validate_cover_source(&trailing, MIME[kind]), Err(Error::TrailingData));
    match kind {
        0 => {
            let mut metadata = bytes[..33].to_vec();
            metadata.extend_from_slice(&png_chunk(b"tEXt", b"Note\0synthetic"));
            metadata.extend_from_slice(&bytes[33..]);
            assert_eq!(validate_cover_source(&metadata, MIME[kind]), Err(Error::MetadataForbidden));
            let mut animated = bytes[..33].to_vec();
            animated.extend_from_slice(&png_chunk(b"acTL", &[0, 0, 0, 1, 0, 0, 0, 0]));
            animated.extend_from_slice(&bytes[33..]);
            assert_eq!(validate_cover_source(&animated, MIME[kind]), Err(Error::AnimationForbidden));
        }
        1 => {
            let mut metadata = bytes[..2].to_vec();
            metadata.extend_from_slice(&[0xff, 0xe1, 0, 4, b'x', b'x']);
            metadata.extend_from_slice(&bytes[2..]);
            assert_eq!(validate_cover_source(&metadata, MIME[kind]), Err(Error::MetadataForbidden));
        }
        _ => {
            assert_eq!(validate_cover_source(&webp_extra(bytes, b"XMP "), MIME[kind]), Err(Error::MetadataForbidden));
            assert_eq!(validate_cover_source(&webp_extra(bytes, b"ANIM"), MIME[kind]), Err(Error::AnimationForbidden));
        }
    }
}

pub fn check_media_decode(data: &[u8]) {
    if let Some(spec) = data.strip_prefix(b"FZI:") {
        let width = 4_999 + u32::from(byte(spec, 0) % 3);
        let image = raster(0, width, 1, spec);
        let result = validate_cover_source(&image, MIME[0]);
        assert_eq!(result, if width <= 5_000 { Ok(()) } else { Err(Error::DimensionsExceeded) });
        let header = oversized_png_header(5_000, 4_801);
        assert_eq!(validate_cover_source(&header, MIME[0]), Err(Error::DimensionsExceeded));
        return;
    }
    // Raw byte exploration plus a valid structured source on every iteration.
    let actual = if data.starts_with(b"\x89PNG\r\n\x1a\n") { Some(0) }
        else if data.starts_with(&[0xff, 0xd8, 0xff]) { Some(1) }
        else if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" { Some(2) }
        else { None };
    let kind = usize::from(byte(data, 0) % 3);
    let declared = actual.unwrap_or(kind);
    let raw = validate_cover_source(data, MIME[declared]);
    if data.is_empty() {
        assert_eq!(raw, Err(Error::EmptySource));
    } else if actual.is_none() {
        assert_eq!(raw, Err(Error::UnsupportedFormat));
    } else {
        assert_eq!(validate_cover_source(data, MIME[(declared + 1) % 3]), Err(Error::ContentTypeMismatch));
    }
    let width = 1 + u32::from(byte(data, 1) % 12);
    let height = 1 + u32::from(byte(data, 2) % 12);
    let valid = raster(kind, width, height, data);
    check_valid_container(kind, &valid);
    let mut altered = valid;
    let index = usize::from(byte(data, 3)) % altered.len();
    altered[index] ^= 1 << (byte(data, 4) % 8);
    // Altered compressed bytes need not always be invalid. Check real decoder
    // for panic/memory errors without asserting a false blanket rejection.
    let _ = validate_cover_source(&altered, MIME[kind]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_ingest::services::image_pipeline::process_cover_with_recipe;

    #[test]
    fn exact_raster_controls() {
        for kind in 0..3 {
            check_valid_container(kind, &raster(kind, 3, 5, b"synthetic"));
        }
        for delta in 0..3 {
            check_media_decode(&[b'F', b'Z', b'I', b':', delta]);
        }
        for (width, height) in [(0, 1), (1, 0), (5001, 1), (5000, 4801)] {
            assert_eq!(validate_cover_source(&oversized_png_header(width, height), MIME[0]),
                       Err(Error::DimensionsExceeded));
        }
        assert_eq!(validate_cover_source(&vec![0; 8 * 1024 * 1024], MIME[0]), Err(Error::UnsupportedFormat));
        assert_eq!(validate_cover_source(&vec![0; 8 * 1024 * 1024 + 1], MIME[0]), Err(Error::SourceTooLarge));
        let input = raster(0, 5, 7, b"synthetic");
        for (recipe, encoding) in [
            ("newboo-cover-lossless-webp-v1", "webp-lossless"),
            ("tor-cover-webp-lossy-q85-v2", "webp-lossy-q85"),
        ] {
            let variants = process_cover_with_recipe(&input, MIME[0], recipe).unwrap();
            assert_eq!(variants.len(), 2);
            for (variant, (name, width, height)) in variants.iter().zip([("main", 380, 570), ("card", 150, 220)]) {
                assert_eq!((variant.name, variant.width, variant.height), (name, width, height));
                assert_eq!(variant.encoding, encoding);
                assert_eq!(variant.content_type, MIME[2]);
                let decoded = image::load_from_memory(&variant.bytes).unwrap();
                assert_eq!((decoded.width(), decoded.height()), (width, height));
            }
        }
        assert!(process_cover_with_recipe(&input, MIME[0], "unknown").is_err());
    }
}
