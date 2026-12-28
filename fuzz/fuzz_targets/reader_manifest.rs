//! UTF-16 block geometry and bookmark validation on arbitrary synthetic text.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_contracts::reader_manifest::{ReaderVersionManifestV1, reader_blocks};

fn reference_blocks(normalized: &str) -> Vec<String> {
    let count = normalized.split("\n\n").count();
    let width = count / 200 + usize::from(count % 200 != 0);
    let mut expected = Vec::<String>::new();
    for (index, paragraph) in normalized.split("\n\n").enumerate() {
        if index % width == 0 {
            expected.push(paragraph.to_owned());
        } else {
            let block = expected.last_mut().unwrap();
            block.push_str("\n\n");
            block.push_str(paragraph);
        }
    }
    expected
}

fuzz_target!(|data: &[u8]| {
    let source = if let Some(spec) = data.strip_prefix(b"FZR:") {
        let units = 99_999 + usize::from(spec.first().copied().unwrap_or_default() % 3);
        let mut text = "😀".repeat(units / 2);
        if units % 2 != 0 {
            text.push('x');
        }
        text
    } else {
        String::from_utf8_lossy(data).into_owned()
    };
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let blocks = reader_blocks(&source);
    assert!(!blocks.is_empty() && blocks.len() <= 200);
    assert_eq!(blocks.join("\n\n"), normalized);

    let expected_blocks = reference_blocks(&normalized);
    assert_eq!(blocks, expected_blocks);
    let lengths: Vec<_> = expected_blocks
        .iter()
        .map(|block| i32::try_from(block.encode_utf16().count()).unwrap())
        .collect();
    let last = expected_blocks.iter().rposition(|block| !block.trim().is_empty());
    let manifest = ReaderVersionManifestV1::from_markdown(&source);
    assert_eq!(
        manifest.is_some(),
        last.is_some() && lengths.iter().all(|length| *length <= 100_000)
    );
    if let Some(manifest) = manifest {
        let last = last.unwrap();
        assert_eq!(manifest.block_utf16_lengths, lengths);
        assert_eq!(
            manifest.last_readable_block_index,
            i32::try_from(last + 1).unwrap()
        );
        assert_eq!(manifest.last_readable_char_offset, lengths[last]);
        for (index, length) in lengths.iter().copied().enumerate() {
            let block = i32::try_from(index + 1).unwrap();
            assert!(manifest.valid_place(block, 0));
            assert!(manifest.valid_place(block, length));
            assert!(!manifest.valid_place(block, -1));
            assert!(!manifest.valid_place(block, length + 1));
            assert_eq!(manifest.is_completed_place(block, length), index == last);
            assert!(!manifest.is_completed_place(block, -1));
            assert!(!manifest.is_completed_place(block, length + 1));
            if length > 0 {
                assert!(!manifest.is_completed_place(block, length - 1));
                assert!(!manifest.is_completed_place(block, 0));
            }
        }
        assert!(!manifest.valid_place(0, 0));
        assert!(!manifest.valid_place(i32::MAX, 0));
        assert!(!manifest.valid_place(i32::MIN, 0));
        let mut coordinates = [0; 8];
        let count = data.len().min(coordinates.len());
        coordinates[..count].copy_from_slice(&data[..count]);
        let block = i32::from_le_bytes(coordinates[..4].try_into().unwrap());
        let offset = i32::from_le_bytes(coordinates[4..].try_into().unwrap());
        let expected = usize::try_from(block)
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| lengths.get(index))
            .is_some_and(|length| (0..=*length).contains(&offset));
        assert_eq!(manifest.valid_place(block, offset), expected);
        assert_eq!(
            manifest.is_completed_place(block, offset),
            block == i32::try_from(last + 1).unwrap() && offset == lengths[last]
        );
    }
});
