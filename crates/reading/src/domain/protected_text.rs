//! Server-side NEwBOO repertoire v1 compatibility. Not mounted on HTTP paths.
//! The mapping is public and reversible; it only deters ordinary text copying.
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use tor_contracts::reader_text::{render_protected, ProtectedRenderError};

mod font_specs;
use font_specs::FONT_SPECS;

pub const PROFILE_COUNT: usize = 30;
pub const REPERTOIRE_VERSION: u8 = 1;
const PUA_START: u32 = 0xe000;
static PROFILES: [OnceLock<FontProfile>; PROFILE_COUNT] =
    [const { OnceLock::new() }; PROFILE_COUNT];

pub struct FontProfile {
    index: usize,
    mapping: Vec<(char, char)>,
}

fn repertoire() -> Vec<char> {
    // Exact, pinned NEwBOO v1 ranges; U+00AD was excluded by Unicode category Cf.
    let mut chars: Vec<char> = (0x21..=0x7e)
        .chain((0xa1..=0xff).filter(|value| *value != 0xad))
        .chain(0x400..=0x52f)
        .filter_map(char::from_u32)
        .collect();
    chars.extend(
        "\u{2013}\u{2014}\u{2026}\u{00ab}\u{00bb}\u{201e}\u{201c}\u{201d}\u{2018}\u{2019}\u{2116}\u{20bd}\u{20ac}\u{2022}"
            .chars(),
    );
    chars.sort_unstable();
    chars.dedup();
    chars
}

impl FontProfile {
    fn build(index: usize) -> Self {
        let chars = repertoire();
        let mut offsets: Vec<usize> = (0..chars.len()).collect();
        offsets.sort_by_cached_key(|offset| -> [u8; 32] {
            Sha256::digest(format!(
                "reader-font-profile-v1:profile_{index:02}:{offset}"
            ))
            .into()
        });
        let mapping = chars
            .into_iter()
            .zip(offsets.into_iter().map(|offset| {
                char::from_u32(PUA_START + offset as u32).expect("fixed PUA repertoire")
            }))
            .collect();
        Self { index, mapping }
    }

    pub fn id(&self) -> String {
        format!("profile_{:02}", self.index)
    }

    pub fn encode(&self, ch: char) -> Option<char> {
        self.mapping
            .binary_search_by_key(&ch, |(plain, _)| *plain)
            .ok()
            .map(|index| self.mapping[index].1)
    }

    pub(crate) fn expected_font_size(&self) -> usize {
        FONT_SPECS[self.index].0
    }

    /// Check the exact donor asset before any HTML using this mapping is served.
    /// No filesystem IO, font parsing or font generation in the request path.
    pub fn matches_font(&self, bytes: &[u8]) -> bool {
        let (size, sha256) = FONT_SPECS[self.index];
        bytes.len() == size
            && bytes.starts_with(b"wOF2")
            && hex::encode(Sha256::digest(bytes)) == sha256
    }

    pub fn render(&self, source: &str) -> Result<String, ProtectedRenderError> {
        render_protected(source, &|ch| self.encode(ch))
    }
}

/// Lazy immutable cache: each of the 30 mappings is built at most once.
pub fn profile(index: usize) -> Option<&'static FontProfile> {
    PROFILES
        .get(index)
        .map(|slot| slot.get_or_init(|| FontProfile::build(index)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use tor_contracts::reader_text::{render, MAX_READER_CHARS};

    #[test]
    fn exact_donor_repertoire_and_permutation_fixtures() {
        assert_eq!(repertoire().len(), 504);
        for index in 0..PROFILE_COUNT {
            let profile = profile(index).unwrap();
            let mapped: BTreeSet<char> = profile.mapping.iter().map(|(_, pua)| *pua).collect();
            assert_eq!(mapped.len(), 504);
            assert!(mapped
                .iter()
                .all(|ch| ('\u{e000}'..='\u{e1f7}').contains(ch)));
        }
        // Generated independently using the pinned Python donor algorithm.
        for (index, expected) in [
            (
                0,
                "24094fbe306c441af96cf69c3749be052588b0af3b5a0cd5d7c528122b586641",
            ),
            (
                1,
                "5aa365d42264a39e49f78c6ff5d73188f281e6f289430952c2130b4ce9b2b6a6",
            ),
            (
                29,
                "a64dafbbf90858a549671ebad5743981473a0060ef352fa655575e3015a58111",
            ),
        ] {
            let encoded: String = profile(index)
                .unwrap()
                .mapping
                .iter()
                .map(|(_, pua)| *pua)
                .collect();
            assert_eq!(hex::encode(Sha256::digest(encoded.as_bytes())), expected);
        }
        assert!(profile(PROFILE_COUNT).is_none());
        assert!(std::ptr::eq(profile(0).unwrap(), profile(0).unwrap()));
    }

    #[test]
    fn protected_markup_offsets_and_no_plaintext_link_leak() {
        let profile = profile(0).unwrap();
        let source =
            "# Глава\n\n**Привет** [ссылка](https://example.org/secret) <script>x</script>";
        let html = profile.render(source).unwrap();
        assert!(html.contains("<h1><span data-md-start=\"2\">"));
        assert!(html.contains("<strong><span data-md-start=\""));
        assert!(!html.contains("Глава"));
        assert!(!html.contains("Привет"));
        assert!(!html.contains("ссылка"));
        assert!(!html.contains("example.org"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("&lt;script&gt;"));
        assert!(html.contains(profile.encode('Г').unwrap()));
        assert!(render(source).contains("https://example.org/secret"));
        assert!(render(source).contains("Привет"));
    }

    #[test]
    fn unsupported_or_invalid_output_is_never_delivered() {
        let profile = profile(0).unwrap();
        assert_eq!(
            profile.render("начало 中文"),
            Err(ProtectedRenderError::UnsupportedCodepoint(0x4e2d))
        );
        assert_eq!(
            profile.render("emoji 😀"),
            Err(ProtectedRenderError::UnsupportedCodepoint(0x1f600))
        );
        assert_eq!(
            profile.render(&"а".repeat(MAX_READER_CHARS + 1)),
            Err(ProtectedRenderError::SourceTooLong)
        );
        assert_eq!(
            render_protected("a", &|_| Some('<')),
            Err(ProtectedRenderError::InvalidMapping)
        );
        assert!(!profile.matches_font(b"wOF2"));
        let mut fake = vec![0; FONT_SPECS[0].0];
        fake[..4].copy_from_slice(b"wOF2");
        assert!(!profile.matches_font(&fake));
    }
}
