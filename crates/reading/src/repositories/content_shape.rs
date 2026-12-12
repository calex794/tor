//! C validates source coordinates under its existing access transaction.
//! A shape alone grants neither reading access nor a completion event.
use sqlx::{PgConnection, Row};
use tor_contracts::reader_manifest::{
    reader_blocks, ReaderVersionManifestV1, READER_PARSER_SCHEMA_V1,
};

impl super::PgReadingSync {
    /// Source-coordinate preflight, never an authorization or a write.
    /// HTTP first resolves the readable edition; save_free locks and rechecks it.
    pub async fn free_source_position(
        &self,
        chapter: i64,
        version: i64,
        place: crate::services::progress::ReadingPlace,
    ) -> Result<(bool, bool), crate::services::sync::SyncError> {
        use crate::services::sync::SyncError;
        let mut connection = self
            .pool
            .acquire()
            .await
            .map_err(|_| SyncError::Unavailable)?;
        let source: Option<String> = sqlx::query_scalar(
            "SELECT body_markdown FROM chapter_versions WHERE chapter_id=$1 AND id=$2",
        )
        .bind(chapter)
        .bind(version)
        .fetch_one(&mut *connection)
        .await
        .map_err(|_| SyncError::Unavailable)?;
        let shape = load(&mut connection, chapter, version, source.as_deref())
            .await
            .map_err(|_| SyncError::Unavailable)?;
        Ok((
            shape.valid_place(place.block_index, place.char_offset),
            shape.is_completed_place(place.block_index, place.char_offset),
        ))
    }
}

fn markdown_shape(source: &str) -> Result<ReaderVersionManifestV1, sqlx::Error> {
    let blocks = reader_blocks(source);
    let invalid = |_| sqlx::Error::Protocol("reader coordinate outside signed range".into());
    let lengths = blocks
        .iter()
        .map(|block| i32::try_from(block.encode_utf16().count()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(invalid)?;
    let last = blocks.iter().rposition(|block| !block.trim().is_empty());
    let last_readable_block_index = last
        .map(|index| i32::try_from(index + 1))
        .transpose()
        .map_err(invalid)?
        .unwrap_or(0);
    Ok(ReaderVersionManifestV1 {
        last_readable_block_index,
        last_readable_char_offset: last.map_or(0, |index| lengths[index]),
        block_utf16_lengths: lengths,
    })
}

pub(crate) async fn load(
    connection: &mut PgConnection,
    chapter: i64,
    version: i64,
    markdown: Option<&str>,
) -> Result<ReaderVersionManifestV1, sqlx::Error> {
    if let Some(source) = markdown {
        return markdown_shape(source);
    }
    let row = sqlx::query(
        "SELECT s.block_utf16_lengths,
        s.last_readable_block_index,s.last_readable_char_offset
        FROM chapter_version_content_shapes s
        JOIN chapter_versions v ON v.chapter_id=s.chapter_id AND v.id=s.version_id
          AND v.content_sha256=s.content_sha256
        WHERE s.chapter_id=$1 AND s.version_id=$2
        UNION ALL
        SELECT m.block_utf16_lengths,
               m.last_readable_block_index,m.last_readable_char_offset
        FROM chapter_reader_manifests m
        JOIN chapter_versions v ON v.chapter_id=m.chapter_id AND v.id=m.version_id
          AND v.content_sha256=m.content_sha256 AND v.storage_object_id=m.storage_object_id
        JOIN storage_objects o ON o.id=v.storage_object_id
          AND o.plaintext_sha256=v.content_sha256
        JOIN chapter_encrypted_release_events released
          ON released.chapter_id=v.chapter_id AND released.version_id=v.id
          AND released.storage_object_id=o.id
        WHERE m.chapter_id=$1 AND m.version_id=$2 AND m.parser_schema=$3
          AND v.body_markdown IS NULL AND o.state='attached'
          AND o.object_kind='chapter' AND o.codec='gzip'
          AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
          AND NOT EXISTS (SELECT 1 FROM chapter_version_content_shapes s
            WHERE s.chapter_id=v.chapter_id AND s.version_id=v.id)",
    )
    .bind(chapter)
    .bind(version)
    .bind(READER_PARSER_SCHEMA_V1)
    .fetch_one(connection)
    .await?;
    Ok(ReaderVersionManifestV1 {
        block_utf16_lengths: row.try_get("block_utf16_lengths")?,
        last_readable_block_index: row.try_get("last_readable_block_index")?,
        last_readable_char_offset: row.try_get("last_readable_char_offset")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_shape_preserves_utf16_coordinates_and_blank_sentinel() {
        let shape = markdown_shape("A😀\n\n  ").unwrap();
        assert_eq!(shape.block_utf16_lengths, vec![3, 2]);
        assert_eq!(shape.last_readable_block_index, 1);
        assert_eq!(shape.last_readable_char_offset, 3);
        assert!(shape.is_completed_place(1, 3));
        assert!(!shape.is_completed_place(1, 2));
        let blank = markdown_shape("  ").unwrap();
        assert_eq!(blank.block_utf16_lengths, vec![2]);
        assert_eq!(blank.last_readable_block_index, 0);
        assert_eq!(blank.last_readable_char_offset, 0);
        assert!(!blank.is_completed_place(0, 0));
    }
}
