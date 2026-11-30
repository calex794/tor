//! Server-private, immutable font assets. Load once at startup, never from a
//! request parameter. A complete pinned catalog is required; no partial fallback.
use crate::domain::protected_text::{profile, FontProfile, PROFILE_COUNT};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};
use tor_contracts::reader_text::ProtectedRenderError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FontCatalogError {
    RootNotDirectory,
    AssetUnavailable(usize),
    InvalidAsset(usize),
}

pub struct FontCatalog {
    fonts: Vec<Box<[u8]>>,
}

/// A font paired with the exact encoding used by its glyphs. This is not an
/// authorization capability: the HTTP caller must still check session/edition.
pub struct VerifiedFont<'a> {
    profile: &'static FontProfile,
    bytes: &'a [u8],
}

impl FontCatalog {
    /// The absolute directory comes from trusted operator configuration.
    /// Keep it outside static roots, readable by the service and not writable
    /// by request handlers. Validate all 30 assets before publishing any handle.
    pub fn load(root: &Path) -> Result<Self, FontCatalogError> {
        if !root.is_absolute()
            || !fs::symlink_metadata(root).is_ok_and(|metadata| metadata.is_dir())
        {
            return Err(FontCatalogError::RootNotDirectory);
        }
        let mut fonts = Vec::with_capacity(PROFILE_COUNT);
        for index in 0..PROFILE_COUNT {
            let profile = profile(index).expect("fixed profile count");
            let path = root.join(format!("{}.woff2", profile.id()));
            let expected = profile.expected_font_size();
            let bytes = read_bounded(&path, index, expected)?;
            if !profile.matches_font(&bytes) {
                return Err(FontCatalogError::InvalidAsset(index));
            }
            fonts.push(bytes.into_boxed_slice());
        }
        Ok(Self { fonts })
    }

    /// Only a bounded numeric index is accepted. No filenames or IO here.
    pub fn get(&self, index: usize) -> Option<VerifiedFont<'_>> {
        Some(VerifiedFont {
            profile: profile(index)?,
            bytes: self.fonts.get(index)?,
        })
    }

    pub fn total_bytes(&self) -> usize {
        self.fonts.iter().map(|font| font.len()).sum()
    }
}

impl VerifiedFont<'_> {
    pub fn id(&self) -> String {
        self.profile.id()
    }

    /// Deliver only through a separately authorized private font endpoint.
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }

    pub fn render(&self, source: &str) -> Result<String, ProtectedRenderError> {
        self.profile.render(source)
    }
}

fn read_bounded(path: &Path, index: usize, expected: usize) -> Result<Vec<u8>, FontCatalogError> {
    let unavailable = FontCatalogError::AssetUnavailable(index);
    let invalid = FontCatalogError::InvalidAsset(index);
    let metadata = fs::symlink_metadata(path).map_err(|_| unavailable)?;
    if !metadata.is_file() || metadata.len() != expected as u64 {
        return Err(invalid);
    }
    let file = File::open(path).map_err(|_| unavailable)?;
    let opened = file.metadata().map_err(|_| unavailable)?;
    if !opened.is_file() || opened.len() != expected as u64 {
        return Err(invalid);
    }
    // A changed file cannot trigger an unbounded allocation.
    let mut bytes = Vec::with_capacity(expected);
    file.take(expected as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unavailable)?;
    if bytes.len() != expected {
        return Err(invalid);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "tor-private-font-test-{}-{stamp}",
                std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rejects_missing_or_non_directory_catalogs() {
        let root = TempDir::new();
        assert_eq!(
            FontCatalog::load(Path::new("relative")).err(),
            Some(FontCatalogError::RootNotDirectory)
        );
        assert_eq!(
            FontCatalog::load(&root.0).err(),
            Some(FontCatalogError::AssetUnavailable(0))
        );
        let file = root.0.join("file");
        fs::write(&file, b"not a directory").unwrap();
        assert_eq!(
            FontCatalog::load(&file).err(),
            Some(FontCatalogError::RootNotDirectory)
        );
    }

    #[test]
    fn refuses_wrong_lengths_and_same_size_forgery() {
        let root = TempDir::new();
        let asset = root.0.join("profile_00.woff2");
        let size = profile(0).unwrap().expected_font_size();
        for wrong in [size - 1, size + 1] {
            fs::write(&asset, vec![0; wrong]).unwrap();
            assert_eq!(
                FontCatalog::load(&root.0).err(),
                Some(FontCatalogError::InvalidAsset(0))
            );
        }
        let mut forged = vec![0; size];
        forged[..4].copy_from_slice(b"wOF2");
        fs::write(&asset, forged).unwrap();
        assert_eq!(
            FontCatalog::load(&root.0).err(),
            Some(FontCatalogError::InvalidAsset(0))
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_assets() {
        use std::os::unix::fs::symlink;

        let root = TempDir::new();
        let target = root.0.join("target");
        fs::write(&target, b"wOF2").unwrap();
        symlink(&target, root.0.join("profile_00.woff2")).unwrap();
        assert_eq!(
            FontCatalog::load(&root.0).err(),
            Some(FontCatalogError::InvalidAsset(0))
        );
    }
}
