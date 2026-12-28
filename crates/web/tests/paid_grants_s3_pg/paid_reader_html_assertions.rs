//! S034: purchased reader HTML contract, moved out of the main S3 integration test.
use super::{CHAPTER_TITLE, MARKDOWN};

pub(super) fn verify(
    reader_html: &str,
    chapter: impl std::fmt::Display,
    purchase_id: impl std::fmt::Display,
    chapter_two: impl std::fmt::Display,
    purchase_two_id: impl std::fmt::Display,
) {
    assert!(reader_html.contains("data-paid-chapter-reader"));
    assert!(reader_html.contains(&format!("data-chapter-id=\"{chapter}\"")));
    assert!(reader_html.contains(&format!("data-purchase-id=\"{purchase_id}\"")));
    assert!(reader_html.contains("data-paid-toc"));
    assert!(reader_html.contains("Оглавление книги"));
    // Republished Book restores public reader metadata.
    assert!(reader_html.contains("data-toc-state=\"free\""));
    assert!(reader_html.contains("data-toc-state=\"locked\""));
    assert!(reader_html.contains(&format!(
        "/read/paid/{chapter_two}?purchase_id={purchase_two_id}"
    )));
    assert!(reader_html.contains("Вторая купленная глава &lt;script&gt;опасно&lt;/script&gt;"));
    assert!(!reader_html.contains("<script>опасно</script>"));
    assert!(reader_html.contains("<body class=\"reader-standalone\">"));
    assert!(reader_html.contains("<main id=\"main\" class=\"reader-standalone__main\">"));
    assert!(!reader_html.contains("class=\"site-header\""));
    assert!(!reader_html.contains("class=\"site-footer\""));
    assert!(reader_html.contains("Невбу &lt;img src=x onerror=window.__xss=true&gt; книга"));
    assert!(reader_html.contains(CHAPTER_TITLE));
    assert!(reader_html.contains(&format!(">{CHAPTER_TITLE}</h1>")));
    assert!(!reader_html.contains(&format!("Глава 1. {CHAPTER_TITLE}")));
    // The pinned revision remains identifiable in the current TOC entry,
    // not in a redundant technical subtitle above the reading surface.
    assert!(!reader_html.contains("Купленная редакция 1"));
    assert!(!reader_html.contains("reader-page__meta"));
    assert_eq!(reader_html.matches("data-toc-state=\"current\"").count(), 1);
    let (_, current) = reader_html
        .split_once("data-toc-state=\"current\"")
        .expect("pinned edition in TOC");
    let (current, _) = current.split_once("</li>").expect("current TOC row");
    assert!(current.contains(&format!("data-toc-id=\"{chapter}\"")));
    assert!(current.contains("aria-current=\"page\""));
    assert!(current.contains("Читаю · редакция 1"));
    let toc_title = format!(r#"class="reader-paid__toc-title">{CHAPTER_TITLE}</span>"#);
    assert!(current.contains(&toc_title));
    assert!(!reader_html.contains("<img src=x"));
    assert!(!reader_html.contains(MARKDOWN));
    assert!(!reader_html.contains("dek_b64u"));
}
