//! B-owned source coordinates for immutable editions, without plaintext storage.
use crate::services::authoring::AuthorError;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use tor_contracts::reader_manifest::{reader_blocks, ReaderVersionManifestV1};

pub(crate) async fn insert(
    connection: &mut PgConnection,
    chapter: i64,
    version: i64,
    markdown: &str,
) -> Result<(), AuthorError> {
    let shape = shape(markdown)?;
    let digest: [u8; 32] = Sha256::digest(markdown.as_bytes()).into();
    sqlx::query(
        "INSERT INTO chapter_version_content_shapes
        (chapter_id,version_id,content_sha256,block_utf16_lengths,
         last_readable_block_index,last_readable_char_offset)
        VALUES($1,$2,$3,$4,$5,$6)",
    )
    .bind(chapter)
    .bind(version)
    .bind(digest.as_slice())
    .bind(&shape.block_utf16_lengths)
    .bind(shape.last_readable_block_index)
    .bind(shape.last_readable_char_offset)
    .execute(connection)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(())
}

pub(crate) fn shape(markdown: &str) -> Result<ReaderVersionManifestV1, AuthorError> {
    let blocks = reader_blocks(markdown);
    let lengths: Vec<i32> = blocks
        .iter()
        .map(|b| i32::try_from(b.encode_utf16().count()).map_err(|_| AuthorError::Invalid))
        .collect::<Result<_, _>>()?;
    let last = blocks.iter().rposition(|b| !b.trim().is_empty());
    let (index, offset) = match last {
        Some(i) => (
            i32::try_from(i + 1).map_err(|_| AuthorError::Invalid)?,
            lengths[i],
        ),
        None => (0, 0),
    };
    Ok(ReaderVersionManifestV1 {
        block_utf16_lengths: lengths,
        last_readable_block_index: index,
        last_readable_char_offset: offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_preserves_utf16_coordinates_and_empty_content_sentinel() {
        let manifest = shape("😀\n\nabc\n\n ").unwrap();
        assert_eq!(manifest.block_utf16_lengths, vec![2, 3, 1]);
        assert_eq!(manifest.last_readable_block_index, 2);
        assert_eq!(manifest.last_readable_char_offset, 3);

        let empty = shape(" \n\n\t").unwrap();
        assert_eq!(empty.block_utf16_lengths, vec![1, 1]);
        assert_eq!(empty.last_readable_block_index, 0);
        assert_eq!(empty.last_readable_char_offset, 0);
    }
}
