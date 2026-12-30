//! Exact saved edition shell; physical transport does not change library rights.
use super::{escape_html, SavedFreeChapter, SavedFreeTransport};
use std::fmt::Write;

pub(super) fn build(
    chapter: &SavedFreeChapter,
    csrf: &str,
    transport: SavedFreeTransport<'_>,
) -> (String, String) {
    let pack_attr = if matches!(transport, SavedFreeTransport::Legacy)
        && std::env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1")
    {
        " data-free-pack-reader=\"1\""
    } else {
        ""
    };
    let token = if chapter.ordinary_deleted { csrf } else { "" };
    let mut attrs=format!("id=\"chapter-text\" data-free-s3-chapter=\"{}\" data-free-s3-version=\"{}\" data-free-s3-csrf=\"{}\" data-free-s3-saved=\"1\" data-free-s3-archive=\"{}\"{pack_attr}",chapter.chapter_id,chapter.version_id,escape_html(token),if chapter.ordinary_deleted {"1"}else{"0"});
    // A saved copy before ordinary deletion has no progress endpoint.
    // Keep its cursor token empty. FLOW separately needs the page CSRF
    // after a signed saved delivery has been verified and rendered.
    if !chapter.ordinary_deleted {
        write!(attrs, " data-flow-reading-csrf=\"{}\"", escape_html(csrf)).expect("reading CSRF");
    }
    if let Some(place) = chapter.saved_place {
        write!(
            attrs,
            " data-free-saved-block=\"{}\" data-free-saved-offset=\"{}\"",
            place.block_index, place.char_offset
        )
        .expect("saved source position");
    }
    let body = if let SavedFreeTransport::Cipher(origin) = transport {
        write!(
            attrs,
            " data-free-cipher-origin=\"{}\"",
            escape_html(origin)
        )
        .expect("cipher origin");
        "<p role=\"status\">Загружаем сохранённую редакцию…</p><noscript>Для чтения этой редакции требуется JavaScript.</noscript>".to_owned()
    } else {
        if matches!(transport, SavedFreeTransport::CipherAssets) {
            attrs.push_str(" data-free-asset-source=\"1\"");
        }
        let (source, format_arg) = if pack_attr.is_empty() {
            ("free-grant", "&amp;format=source")
        } else {
            ("free-source", "")
        };
        format!("<p role=\"status\">Загружаем сохранённую редакцию…</p><noscript><a href=\"/api/v1/chapters/{}/{source}?mode=saved&amp;version_id={}{format_arg}\">Открыть текст без JavaScript</a></noscript>",chapter.chapter_id,chapter.version_id)
    };
    (attrs, body)
}
