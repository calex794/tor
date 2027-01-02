//! Presentation only. Callers must authorize and prepare the body first.
use super::{escape_html, seo_head};
use axum::response::Html;

// Visible even if scripts are enabled but the reader bundle fails to start.
// The reader replaces this status only after it has a result.
pub(crate) const SCRIPT_HINT: &str =
    "Для чтения нужен JavaScript. Если глава не открылась, проверьте настройки браузера и обновите страницу.";

pub(super) fn current_source_hint(chapter: Option<u64>, pack: bool) -> String {
    let source = if pack {
        "free-source"
    } else {
        "free-grant?format=source"
    };
    let url = chapter.map(|id| format!("/api/v1/chapters/{id}/{source}"));
    source_hint(url.as_deref())
}

pub(super) fn source_hint(url: Option<&str>) -> String {
    match url {
        Some(url) => format!(
            r#"<p role="status">Если глава не открылась, используйте ссылку. <a href="{}">Открыть текст без JavaScript</a></p>"#,
            escape_html(url)
        ),
        None => format!(r#"<p role="status">{SCRIPT_HINT}</p>"#),
    }
}

pub(crate) fn render(title: &str, description: &str, content: &str) -> Html<String> {
    with_head(title, description, content, seo_head::default_head())
}

/// Common protected reader markup. Every fragment/attribute except the
/// escaped book and chapter titles is constructed by an authorized caller.
pub(crate) struct ProtectedReaderView<'a> {
    pub attributes: &'a str,
    pub back: &'a str,
    pub book_id: i64,
    pub book_title: &'a str,
    pub chapter_title: &'a str,
    pub toc: &'a str,
    pub header_extra: &'a str,
    pub status_attribute: &'a str,
    pub before_text: &'a str,
    pub top_nav: &'a str,
    pub article_attributes: &'a str,
    pub after_text: &'a str,
    pub bottom_nav: &'a str,
    pub script: &'a str,
}

pub(crate) fn protected_reader(view: ProtectedReaderView<'_>) -> Html<String> {
    let book = escape_html(view.book_title);
    let chapter = escape_html(view.chapter_title);
    let content = format!(
        r#"<section class="section reader-page reader-private reader-paid" {attributes} aria-labelledby="reader-title">
           <header class="reader-topbar" aria-label="Панель чтения">
               {back}
               <div class="reader-topbar__title">
                 <a class="reader-topbar__book" href="/books/{book_id}" title="{book}">{book}</a>
               </div>
               <div class="reader-topbar__actions">
                 {toc}
                 <!--READER_DISPLAY_ACTIONS-->
               </div>
           </header>
           <div class="container reader-width">
             <div class="reader-page__header">
               <h1 id="reader-title" class="reader-page__title">{chapter}</h1>
               {header_extra}
               <p class="reader-page__subtitle" {status_attribute} role="status">{SCRIPT_HINT}</p>
             </div>
             {before_text}
             {top_nav}
             <article class="chapter-content reader-markdown reader-paid__content" {article_attributes}></article>
             {after_text}
             {bottom_nav}
           </div>
           <script type="module" src="{script}"></script>
         </section>"#,
        attributes = view.attributes,
        back = view.back,
        book_id = view.book_id,
        toc = view.toc,
        header_extra = view.header_extra,
        status_attribute = view.status_attribute,
        before_text = view.before_text,
        top_nav = view.top_nav,
        article_attributes = view.article_attributes,
        after_text = view.after_text,
        bottom_nav = view.bottom_nav,
        script = view.script,
    );
    render(
        &format!("{} — {}", view.chapter_title, view.book_title),
        "Чтение главы после проверки доступа.",
        &content,
    )
}

pub(super) fn with_head(title: &str, description: &str, content: &str, head: &str) -> Html<String> {
    let html = include_str!("../../templates/reader_layout.html")
        .replace("<!--PAGE_TITLE-->", &escape_html(title))
        .replace("<!--PAGE_DESCRIPTION-->", &escape_html(description))
        .replace("<!--PAGE_SEO_HEAD-->", head)
        .replace(
            "<!--READER_SETTINGS-->",
            include_str!("../../templates/reader_settings.html"),
        )
        .replace("<!--PAGE_CONTENT-->", content)
        .replace(
            "<!--READER_DISPLAY_ACTIONS-->",
            include_str!("../../templates/reader_display_actions.html"),
        );
    Html(versioned(html, crate::release_version::git_sha()))
}

// Public reading keeps the existing guest login dialog and explicitly
// enabled discovery experiment. Private/paid/guest-fragment shells do not
// acquire any additional scripts, and the original response CSP still applies.
pub(super) fn public_with_head(
    title: &str,
    description: &str,
    content: &str,
    head: &str,
) -> Html<String> {
    let Html(html) = with_head(title, description, content, head);
    let dialog = crate::header_nav::render("<!--HEADER_AUTH_DIALOG-->".to_owned());
    let html = html.replacen("</body>", &format!("{dialog}\n</body>"), 1);
    Html(super::surprise_assets::with_surprise_assets(html))
}

pub(super) fn free_controls(book: u64, chapter: Option<u64>, title: &str) -> String {
    include_str!("../../templates/reader_controls.html")
        .replace("<!--BOOK_ID-->", &book.to_string())
        .replace(
            "<!--CHAPTER_ID-->",
            &chapter.map_or_else(String::new, |id| id.to_string()),
        )
        .replace("<!--BOOK_TITLE-->", &escape_html(title))
}

/// Add a shortcut only after the HTTP caller verifies live ownership.
pub(crate) fn with_owner_editor_link(
    Html(html): Html<String>,
    book: i64,
    chapter: i64,
) -> Html<String> {
    for heading in [
        r#"<h1 class="reader-page__title" id="reader-title">"#,
        r#"<h1 id="reader-title" class="reader-page__title">"#,
    ] {
        if let Some((before, rest)) = html.split_once(heading)
            && let Some((title, after)) = rest.split_once("</h1>")
            && !title.contains('<')
        {
            return Html(format!(
                "{before}{heading}<a class=\"reader-owner-edit-title\" href=\"/me/books/{book}/chapters/{chapter}/edit\" title=\"Редактировать главу\">{title}</a></h1>{after}"
            ));
        }
    }
    Html(html)
}

/// Common protected TOC dialog; row links and paging policy remain with
/// the caller that authorized the chapter metadata.
pub(crate) fn protected_toc(entries: &str, caption: &str, overflow: &str) -> String {
    format!(
        "<details class=\"reader-topbar__toc reader-topbar__toc--top\" data-paid-toc>
          <summary aria-label=\"Оглавление книги\">Оглавление</summary>
          <button type=\"button\" class=\"reader-paid__toc-backdrop\" data-paid-toc-backdrop
            tabindex=\"-1\" aria-label=\"Закрыть оглавление\"></button>
          <div class=\"reader-paid__toc-menu\" data-paid-toc-modal
            role=\"dialog\" aria-modal=\"true\" aria-label=\"Оглавление книги\">
            <div class=\"reader-paid__toc-head\">
              <div><strong>Главы книги</strong>
                <span>{caption}</span></div>
              <button type=\"button\" class=\"reader-paid__toc-close\" data-paid-toc-close
                aria-label=\"Закрыть оглавление\">×</button>
            </div>
            <div class=\"reader-paid__toc-scroll\" data-paid-toc-scroll
              tabindex=\"0\" aria-label=\"Прокрутка оглавления\">
              <ol class=\"reader-paid__toc-list\">{entries}</ol>
            </div>
            {overflow}
          </div>
         </details>"
    )
}

/// Repeat exactly the same server-authorized adjacent destinations. A missing
/// neighbour leaves its grid track vacant. Only the bottom can complete a read.
pub(crate) fn navigation(previous: &str, next: &str, paid: bool) -> (String, String) {
    if previous.is_empty() && next.is_empty() {
        return (String::new(), String::new());
    }
    let marker = if paid { " data-paid-chapter-nav" } else { "" };
    (
        format!(
            r#"<nav class="chapter-navigation" data-reader-nav="top" aria-label="Главы над текстом">{previous}{next}</nav>"#
        ),
        format!(
            r#"<nav class="chapter-navigation" data-reader-nav="bottom"{marker} aria-label="Главы под текстом">{previous}{next}</nav>"#
        ),
    )
}

/// Version the trusted ordinary layout before inserting request-local content.
pub(super) fn site_template() -> &'static str {
    static TEMPLATE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        versioned(
            include_str!("../../templates/layout.html").to_owned(),
            crate::release_version::git_sha(),
        )
    });
    TEMPLATE.as_str()
}

// Only exact, server-owned asset attributes are rewritten. Keep ordinary links,
// escaped chapter content and capability URLs byte-for-byte identical.
fn versioned(html: String, release: Option<&str>) -> String {
    let Some(sha) = release else {
        return html;
    };
    let mut out = String::with_capacity(html.len() + 320);
    let mut rest = html.as_str();
    while let Some((before, after)) = rest.split_once("/assets/") {
        out.push_str(before);
        out.push_str("/assets/");
        rest = after;
        let Some((asset, _)) = after.split_once('"') else {
            break;
        };
        let css = before.ends_with(r#"<link rel="stylesheet" href=""#)
            && matches!(asset, "site.css" | "site-ui.css");
        let script = (before.ends_with(r#"<script src=""#)
            || before.ends_with(r#"<script defer src=""#)
            || before.ends_with(r#"<script type="module" src=""#))
            && matches!(
                asset,
                "appearance.js?reader=1"
                    | "free-reader.js"
                    | "free-s3-reader.js"
                    | "text-issues.js"
                    | "paid-reader.mjs"
                    | "odmen-reader.mjs"
                    | "layer-reader.mjs"
                    | "layer-free-reader.mjs"
                    | "archive-progress.js"
            );
        if css || script {
            out.push_str(asset);
            out.push_str(if asset.contains('?') {
                "&amp;v="
            } else {
                "?v="
            });
            out.push_str(sha);
            rest = &after[asset.len()..];
        }
    }
    out.push_str(rest);
    out
}

/// Static imports and S3's post-verification progress loader use the same
/// executable identity. Build once per binary, outside the request hot path.
pub(crate) fn versioned_script(source: &str) -> String {
    let Some(sha) = crate::release_version::git_sha() else {
        return source.to_owned();
    };
    let mut js = source.to_owned();
    for path in [
        "./paid-comments.mjs",
        "/assets/paid-reader.mjs",
        "/assets/free-progress-s3.js",
        "/assets/archive-progress.js",
    ] {
        js = js.replace(&format!(r#""{path}""#), &format!(r#""{path}?v={sha}""#));
    }
    js
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_shortcut_wraps_only_the_escaped_chapter_title() {
        let html = Html(
            r#"<h1 class="reader-page__title" id="reader-title">A &lt; B</h1><p>text</p>"#
                .to_owned(),
        );
        let linked = with_owner_editor_link(html, 7, 42).0;
        assert!(linked.contains(r#"href="/me/books/7/chapters/42/edit""#));
        assert!(linked.contains(">A &lt; B</a></h1><p>text</p>"));
    }

    #[test]
    fn ordinary_layout_stylesheets_are_release_scoped_too() {
        let template = include_str!("../../templates/layout.html").to_owned();
        let first = versioned(template.clone(), Some("aaa"));
        assert!(first.contains(r#"href="/assets/site.css?v=aaa""#));
        assert!(first.contains(r#"href="/assets/site-ui.css?v=aaa""#));
        assert!(!first.contains(r#"href="/assets/site-ui.css""#));
        assert_eq!(
            versioned(template.clone(), Some("bbb")),
            first.replace("v=aaa", "v=bbb")
        );
        assert_eq!(versioned(template.clone(), Some("aaa")), first);
        assert_eq!(versioned(template.clone(), None), template);
    }

    #[test]
    fn release_switch_and_rollback_change_only_reader_asset_keys() {
        let template = include_str!("../../templates/reader_layout.html").replace(
            "<!--PAGE_CONTENT-->",
            r#"<script type="module" src="/assets/layer-reader.mjs"></script><a href="/assets/site.css">test</a>"#,
        );
        let render = |sha| versioned(template.clone(), Some(sha));
        let first = render("aaa");
        assert!(first.contains("site.css?v=aaa"));
        assert!(first.contains("site-ui.css?v=aaa"));
        assert!(first.contains("appearance.js?reader=1&amp;v=aaa"));
        assert!(first.contains("layer-reader.mjs?v=aaa"));
        assert!(first.contains(r#"<a href="/assets/site.css">"#));
        assert_eq!(render("bbb"), first.replace("v=aaa", "v=bbb"));
        assert_eq!(render("aaa"), first);
        assert_eq!(versioned(template.clone(), None), template);
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;

    #[test]
    fn source_links_require_an_allowed_chapter_and_preserve_the_transport() {
        let protected = current_source_hint(None, false);
        assert!(protected.contains("JavaScript"));
        assert!(!protected.contains("href"));
        for (pack, path) in [(true, "free-source"), (false, "free-grant?format=source")] {
            let html = current_source_hint(Some(42), pack);
            assert!(html.contains(&format!(r#"href="/api/v1/chapters/42/{path}""#)));
            assert!(!html.contains("<noscript"));
        }
        let saved = source_hint(Some(
            "/api/v1/chapters/42/free-source?mode=saved&version_id=9",
        ));
        assert!(saved.contains("mode=saved&amp;version_id=9"));
    }
}
