//! S023: immutable manifest for confirmed, structured chapter parts.
//! No original TXT, plaintext in PostgreSQL, arbitrary S3 keys or per-chapter
//! requests. A root object identifies an ordered set of verified private parts.
pub const SOURCE_FILENAME: &str = "selected.torimp";
pub const MAX_PART_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PARTS: usize = 32;
// The book codec permits 100,000,012 framed bytes. Each additional part
// repeats the 12-byte record stream header. This is a byte budget, not a
// chapter-count cap. The existing unique numbering domain remains unchanged.
pub const MAX_PARTS_BYTES: usize = 100_000_012 + (MAX_PARTS - 1) * 12;
const MAGIC: &[u8; 8] = b"TORPART1";
const HEADER_BYTES: usize = 12;
const ENTRY_BYTES: usize = 40;
pub const MAX_MANIFEST_BYTES: usize = HEADER_BYTES + ENTRY_BYTES * MAX_PARTS;
pub const MIN_MANIFEST_BYTES: usize = HEADER_BYTES + ENTRY_BYTES;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourcePart {
    pub bytes: u32,
    pub chapters: u32,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceManifest {
    parts: Vec<SourcePart>,
    chapters: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidManifest;

impl SourceManifest {
    pub fn new(parts: Vec<SourcePart>) -> Result<Self, InvalidManifest> {
        if parts.is_empty() || parts.len() > MAX_PARTS {
            return Err(InvalidManifest);
        }
        let mut bytes = 0_usize;
        let mut chapters = 0_u32;
        for part in &parts {
            let size = part.bytes as usize;
            // Each stream has a 12-byte header and each chapter has a
            // 10-byte record header plus at least one title and body byte.
            if size > MAX_PART_BYTES
                || part.chapters == 0
                || u64::from(part.bytes) < 12 + 12 * u64::from(part.chapters)
            {
                return Err(InvalidManifest);
            }
            bytes = bytes.checked_add(size).ok_or(InvalidManifest)?;
            chapters = chapters.checked_add(part.chapters).ok_or(InvalidManifest)?;
        }
        if bytes > MAX_PARTS_BYTES || chapters > 1_000_000 {
            return Err(InvalidManifest);
        }
        Ok(Self { parts, chapters })
    }

    pub fn parts(&self) -> &[SourcePart] {
        &self.parts
    }

    pub fn chapters(&self) -> u32 {
        self.chapters
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_BYTES + self.parts.len() * ENTRY_BYTES);
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&(self.parts.len() as u32).to_be_bytes());
        for part in &self.parts {
            bytes.extend_from_slice(&part.bytes.to_be_bytes());
            bytes.extend_from_slice(&part.chapters.to_be_bytes());
            bytes.extend_from_slice(&part.sha256);
        }
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, InvalidManifest> {
        if !(MIN_MANIFEST_BYTES..=MAX_MANIFEST_BYTES).contains(&bytes.len())
            || bytes.get(..8) != Some(MAGIC.as_slice())
        {
            return Err(InvalidManifest);
        }
        let count = u32::from_be_bytes(bytes[8..12].try_into().map_err(|_| InvalidManifest)?);
        if count == 0
            || count as usize > MAX_PARTS
            || bytes.len() != HEADER_BYTES + count as usize * ENTRY_BYTES
        {
            return Err(InvalidManifest);
        }
        let mut parts = Vec::with_capacity(count as usize);
        for entry in bytes[HEADER_BYTES..].chunks_exact(ENTRY_BYTES) {
            parts.push(SourcePart {
                bytes: u32::from_be_bytes(entry[..4].try_into().map_err(|_| InvalidManifest)?),
                chapters: u32::from_be_bytes(entry[4..8].try_into().map_err(|_| InvalidManifest)?),
                sha256: entry[8..].try_into().map_err(|_| InvalidManifest)?,
            });
        }
        Self::new(parts)
    }
}

/// Validate the exact existing owner/book/command namespace. Part keys are
/// derived on the server, never taken from a request or a stored manifest.
pub(crate) fn valid_legacy_root(root: &str) -> bool {
    let mut segments = root.split('/');
    if segments.next() != Some("staging") || segments.next() != Some("chapters") {
        return false;
    }
    for _ in 0..2 {
        let Some(segment) = segments.next() else {
            return false;
        };
        if !segment
            .parse::<i64>()
            .is_ok_and(|value| value > 0 && value.to_string() == segment)
        {
            return false;
        }
    }
    let Some(command) = segments.next() else {
        return false;
    };
    command.len() == 43
        && command
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && segments.next().is_none()
}

fn valid_root(root: &str) -> bool {
    root.strip_suffix("/selected")
        .is_some_and(valid_legacy_root)
}

/// Separate namespace from legacy TXT staging even if a command key is reused.
pub fn selected_root(actor: i64, book: i64, command: &str) -> Option<String> {
    let root = format!("staging/chapters/{actor}/{book}/{command}/selected");
    valid_root(&root).then_some(root)
}

pub fn part_key(root: &str, index: usize) -> Option<String> {
    (index < MAX_PARTS && valid_root(root)).then(|| format!("{root}/part/{index:02}"))
}

pub fn is_part_key(key: &str) -> bool {
    let Some((root, suffix)) = key.rsplit_once("/part/") else {
        return false;
    };
    suffix.len() == 2
        && suffix.bytes().all(|byte| byte.is_ascii_digit())
        && suffix.parse::<usize>().is_ok_and(|index| index < MAX_PARTS)
        && valid_root(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(bytes: usize, chapters: u32) -> SourcePart {
        SourcePart {
            bytes: bytes.try_into().unwrap(),
            chapters,
            sha256: [7; 32],
        }
    }

    #[test]
    fn manifest_is_exact_bounded_and_ordered() {
        let parts = vec![part(8000, 501), part(9500, 1000 / 2)];
        let manifest = SourceManifest::new(parts.clone()).unwrap();
        assert_eq!(manifest.chapters(), 1001);
        assert_eq!(manifest.parts(), parts);
        let wire = manifest.encode();
        assert_eq!(wire.len(), HEADER_BYTES + 2 * ENTRY_BYTES);
        assert_eq!(SourceManifest::decode(&wire), Ok(manifest));
        for end in 0..wire.len() {
            assert!(SourceManifest::decode(&wire[..end]).is_err());
        }
        let mut extra = wire;
        extra.push(0);
        assert!(SourceManifest::decode(&extra).is_err());
    }

    #[test]
    fn reject_empty_oversized_and_impossible_part_descriptors() {
        for parts in [
            vec![],
            vec![part(24, 0)],
            vec![part(23, 1)],
            vec![part(24, 2)],
            vec![part(MAX_PART_BYTES + 1, 1)],
            vec![part(24, 1); MAX_PARTS + 1],
            vec![part(MAX_PART_BYTES, 1); MAX_PARTS],
        ] {
            assert!(SourceManifest::new(parts).is_err());
        }
        let mut wire = SourceManifest::new(vec![part(24, 1)]).unwrap().encode();
        wire[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(SourceManifest::decode(&wire).is_err());
    }

    #[test]
    fn full_byte_budget_fits_into_physical_parts() {
        let mut parts = vec![part(MAX_PART_BYTES, 1); MAX_PARTS_BYTES / MAX_PART_BYTES];
        parts.push(part(MAX_PARTS_BYTES % MAX_PART_BYTES, 1));
        assert!(SourceManifest::new(parts.clone()).is_ok());
        parts.last_mut().unwrap().bytes += 1;
        assert!(SourceManifest::new(parts).is_err());
    }

    #[test]
    fn only_deterministic_owner_command_part_keys_receive_larger_budget() {
        let root = selected_root(42, 99, &"a".repeat(43)).unwrap();
        assert!(part_key(root.trim_end_matches("/selected"), 0).is_none());
        assert!(selected_root(0, 99, &"a".repeat(43)).is_none());
        let key = part_key(&root, 0).unwrap();
        assert_eq!(key, format!("{root}/part/00"));
        assert!(is_part_key(&key));
        assert!(is_part_key(&part_key(&root, MAX_PARTS - 1).unwrap()));
        assert!(part_key(&root, MAX_PARTS).is_none());
        for key in [
            root.clone(),
            format!("{root}/part/99"),
            format!("{root}/part/0"),
            format!("{root}/part/+1"),
            format!("{root}/part/00/extra"),
            "staging/chapters/../../part/00".to_owned(),
        ] {
            assert!(!is_part_key(&key), "{key}");
        }
    }
}
