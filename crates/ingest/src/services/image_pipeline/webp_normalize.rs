//! Lossless container repair after strict validation and metadata stripping.
//! Never decode, resize or discard an actual image/alpha/animation chunk here.
use super::ImagePipelineError as Error;

pub(super) fn simple_opaque_vp8(bytes: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    // Only RIFF/WEBP, a ten-byte VP8X header with all flags/reserved bits
    // cleared, and one complete lossy VP8 image chunk. Leave other layouts to
    // the strict decoder; never use this path to conceal malformed features.
    if bytes.len() < 48
        || &bytes[12..20] != b"VP8X\x0a\0\0\0"
        || bytes[20..24] != [0; 4]
        || &bytes[30..34] != b"VP8 "
    {
        return Ok(None);
    }
    let size = u32::from_le_bytes(bytes[34..38].try_into().unwrap()) as usize;
    if size < 10
        || 38_usize
            .checked_add(size)
            .and_then(|n| n.checked_add(size % 2))
            != Some(bytes.len())
    {
        return Ok(None);
    }
    let canvas = |offset: usize| {
        1 + u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], 0])
    };
    let width = u32::from(u16::from_le_bytes([bytes[44], bytes[45]]) & 0x3fff);
    let height = u32::from(u16::from_le_bytes([bytes[46], bytes[47]]) & 0x3fff);
    if canvas(24) != width || canvas(27) != height {
        return Err(Error::InvalidContainer);
    }
    let mut simple = Vec::with_capacity(bytes.len() - 18);
    simple.extend_from_slice(&bytes[..12]);
    simple.extend_from_slice(&bytes[30..]);
    let riff_size = u32::try_from(simple.len() - 8).map_err(|_| Error::InvalidContainer)?;
    simple[4..8].copy_from_slice(&riff_size.to_le_bytes());
    Ok(Some(simple))
}
