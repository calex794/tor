//! Exact saved edition shell; physical transport does not change library rights.
use super::{escape_html, SavedFreeChapter};
use std::fmt::Write;

pub(super) fn build(
    chapter: &SavedFreeChapter,
    csrf: &str,
    cipher_origin: Option<&str>,
) -> (String, String) {
    let pack_attr = if cipher_origin.is_none()
        && std::env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1")
    {
        " data-free-pack-reader=\"1\""
    } else {
        ""
    };
    let token = if chapter.ordinary_deleted { csrf } else { "" };
    let mut attrs=format!("id=\"chapter-text\" data-free-s3-chapter=\"{}\" data-free-s3-version=\"{}\" data-free-s3-csrf=\"{}\" data-free-s3-saved=\"1\" data-free-s3-archive=\"{}\"{pack_attr}",chapter.chapter_id,chapter.version_id,escape_html(token),if chapter.ordinary_deleted {"1"}else{"0"});
    if let Some(place) = chapter.saved_place {
        write!(
            attrs,
            " data-free-saved-block=\"{}\" data-free-saved-offset=\"{}\"",
            place.block_index, place.char_offset
        )
        .expect("saved source position");
    }
    let body = if let Some(origin) = cipher_origin {
        write!(
            attrs,
            " data-free-cipher-origin=\"{}\"",
            escape_html(origin)
        )
        .expect("cipher origin");
        "<p role=\"status\">Загружаем сохранённую редакцию…</p><noscript>Для чтения этой редакции требуется JavaScript.</noscript>".to_owned()
    } else {
        let (source, format_arg) = if pack_attr.is_empty() {
            ("free-grant", "&amp;format=source")
        } else {
            ("free-source", "")
        };
        format!("<p role=\"status\">Загружаем сохранённую редакцию…</p><noscript><a href=\"/api/v1/chapters/{}/{source}?mode=saved&amp;version_id={}{format_arg}\">Открыть текст без JavaScript</a></noscript>",chapter.chapter_id,chapter.version_id)
    };
    (attrs, body)
}
