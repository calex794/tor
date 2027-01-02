//! BOOK-V14-02: actual public metadata, never a private account record.
use super::escape_html;
use crate::book_follow_page::FollowBookControl;
use axum::response::Html;
use std::{fmt::Write as _, time::Duration};
use tor_reading::services::PublicBookPresentation;
use tor_search::domain::seo_urls::{CatalogTopic, CatalogTopicKind};

const START: &str = "<!--BOOK_DETAIL_METADATA_START-->";
const END: &str = "<!--BOOK_DETAIL_METADATA_END-->";

fn age_badge(level: &str) -> &'static str {
    match level {
        "adult" => r#"<span class="book-detail-v14__age-badge">18+</span>"#,
        "pro_adult" => r#"<span class="book-detail-v14__age-badge">21+</span>"#,
        // BASIC is not a certified 16+ label.
        _ => "",
    }
}

fn origin_label(language: &str) -> Option<&'static str> {
    Some(match language {
        "zh" => "Китай",
        "ko" => "Корея",
        "ja" => "Япония",
        "en" => "Английский",
        "ru" => "Русский",
        "vi" => "Вьетнам",
        _ => return None,
    })
}

fn taxonomy(out: &mut String, label: &str, kind: CatalogTopicKind, values: &[String]) {
    if !values.iter().any(|value| !value.trim().is_empty()) {
        return;
    }
    write!(
        out,
        r#"<div class="book-detail-v14__taxonomy-row"><span class="book-detail-v14__taxonomy-label">{label}</span>"#
    )
    .expect("String");
    for value in values.iter().filter(|value| !value.trim().is_empty()) {
        let text = escape_html(value);
        if let Some(topic) = CatalogTopic::new(kind, value) {
            let href = escape_html(&topic.path());
            write!(
                out,
                r#"<a class="book-detail-v14__term" href="{href}">{text}</a>"#
            )
            .expect("String");
        } else {
            write!(out, r#"<span class="book-detail-v14__term">{text}</span>"#).expect("String");
        }
    }
    out.push_str("</div>");
}

fn title_line(out: &mut String, title: &str, label: &str) {
    if title.trim().is_empty() {
        return;
    }
    write!(
        out,
        r#"<p class="book-detail-v14__original" title="{}">{}</p>"#,
        escape_html(label),
        escape_html(title)
    )
    .expect("String");
}

/// Shared fallback/authorized-owner metadata. Render only fields that the
/// caller's existing projection contains; never infer original language from
/// the target language, and never perform a public lookup for a closed book.
pub(crate) fn basic_credits(
    original_title: Option<&str>,
    author_name: Option<&str>,
    genres: &[String],
) -> String {
    let mut out = String::new();
    if let Some(title) = original_title {
        title_line(&mut out, title, "Оригинальное название");
    }
    if let Some(author) = author_name.filter(|value| !value.trim().is_empty()) {
        write!(
            out,
            r#"<div class="book-hero-card__credits"><span class="book-hero-card__credit"><span class="book-hero-card__credit-label">Автор</span>{}</span></div>"#,
            escape_html(author)
        )
        .expect("String");
    }
    let mut terms = String::new();
    taxonomy(&mut terms, "Жанры", CatalogTopicKind::Genre, genres);
    if !terms.is_empty() {
        write!(
            out,
            r#"<div class="book-detail-v14__taxonomy">{terms}</div>"#
        )
        .expect("String");
    }
    out
}

pub(super) fn public_handle(handle: &str) -> bool {
    (3..=32).contains(&handle.len())
        && handle
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.".contains(&byte))
}

fn render(
    metadata: &PublicBookPresentation,
    genres: &[String],
    creator: Option<&(Option<String>, Option<String>)>,
) -> String {
    let mut facts = Vec::new();
    let translated = matches!(
        metadata.catalog_section.as_str(),
        "novels/chinese"
            | "novels/korean"
            | "novels/japanese"
            | "novels/english"
            | "fanfic/translated"
    );
    if translated {
        facts.push("Перевод".to_owned());
    } else if metadata.catalog_section == "novels/original" {
        facts.push("Авторское произведение".to_owned());
    }
    if let Some(label) = origin_label(&metadata.original_language) {
        facts.push(label.to_owned());
    }
    if let Some(year) = metadata.release_year {
        facts.push(year.to_string());
    }
    let mut out = String::new();
    if !facts.is_empty() {
        write!(
            out,
            r#"<div class="book-hero-card__facts">{}</div>"#,
            facts.join(" · ")
        )
        .expect("String");
    }
    for (title, label) in std::iter::once((&metadata.original_title, "Оригинальное название"))
        .chain(
            metadata
                .alternative_titles
                .iter()
                .map(|title| (title, "Альтернативное название")),
        )
    {
        title_line(&mut out, title, label);
    }
    if let Some((name, handle)) = creator {
        let handle = handle.as_deref().filter(|value| public_handle(value));
        let name = name
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .or(handle);
        if let Some(name) = name {
            let label = if translated {
                "Переводчик"
            } else {
                "Опубликовал"
            };
            let name = escape_html(name);
            write!(
                out,
                r#"<div class="book-hero-card__credits"><span class="book-hero-card__credit"><span class="book-hero-card__credit-label">{label}:</span>"#
            )
            .expect("String");
            if let Some(handle) = handle {
                write!(
                    out,
                    r#"<a href="/users/by-handle/{}">{name}</a>"#,
                    escape_html(handle)
                )
                .expect("String");
            } else {
                out.push_str(&name);
            }
            out.push_str("</span></div>");
        }
    }
    let status = match metadata.project_status.as_str() {
        "ongoing" => "В процессе",
        "completed" => "Завершён",
        "paused" => "Приостановлен",
        "planned" => "Запланирован",
        _ => "",
    };
    if !status.is_empty() {
        write!(
            out,
            r#"<p class="book-detail-v14__project-state">Статус проекта: {status}</p>"#
        )
        .expect("String");
    }
    let mut terms = String::new();
    taxonomy(
        &mut terms,
        "Фэндомы",
        CatalogTopicKind::Fandom,
        &metadata.fandoms,
    );
    taxonomy(&mut terms, "Жанры", CatalogTopicKind::Genre, genres);
    taxonomy(&mut terms, "Теги", CatalogTopicKind::Tag, &metadata.tags);
    if !terms.is_empty() {
        write!(
            out,
            r#"<div class="book-detail-v14__taxonomy">{terms}</div>"#
        )
        .expect("String");
    }
    out
}

pub(crate) async fn attach(
    html: Html<String>,
    metadata: &PublicBookPresentation,
    genres: &[String],
    control: Option<&FollowBookControl>,
) -> Html<String> {
    // All book fields came through the live TOC visibility gate. The optional
    // creator lookup stays in the account-owned public projection.
    let creator = match (control, metadata.creator_user_id) {
        (Some(control), Some(owner)) if owner > 0 => {
            let (accounts, _) = control.browser_context();
            tokio::time::timeout(
                Duration::from_millis(40),
                accounts.public_profile_address_parts(owner),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
        }
        _ => None,
    };
    let mut body = html.0;
    if let Some(start) = body.find(START)
        && let Some(end) = body[start..].find(END)
    {
        body.replace_range(
            start..start + end + END.len(),
            &render(metadata, genres, creator.as_ref()),
        );
    }
    let html = Html(body.replace("<!--BOOK_AGE_BADGE-->", age_badge(&metadata.access_level)));
    if metadata.access_level == "basic" {
        html
    } else {
        super::seo_head::remove_social_from_head(html)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_metadata_hides_missing_fields_and_preserves_known_values() {
        assert!(basic_credits(Some(" "), Some(" "), &[" ".into()]).is_empty());
        let html = basic_credits(Some("<original>"), Some("A & B"), &["Фэнтези".into()]);
        assert!(html.contains("&lt;original&gt;"));
        assert!(html.contains("A &amp; B"));
        assert!(html.contains("href=\"/catalog?genre="));
        assert!(!html.contains("<original>"));
        assert!(!html.contains("Язык перевода"));
        assert_eq!(origin_label("ru"), Some("Русский"));
        assert_eq!(origin_label("unrecognized-code"), None);
    }

    #[test]
    fn public_metadata_uses_real_fields_and_escapes_all_text() {
        let metadata = PublicBookPresentation {
            original_title: "<script>原著</script>".into(),
            alternative_titles: vec!["Alternative & title".into()],
            original_language: "zh".into(),
            release_year: Some(2024),
            catalog_section: "novels/chinese".into(),
            project_status: "ongoing".into(),
            access_level: "basic".into(),
            tags: vec!["<Тег>".into()],
            fandoms: vec!["Marvel".into()],
            creator_user_id: Some(1),
            completed_chapter_ids: Vec::new(),
        };
        let html = render(
            &metadata,
            &["Фэнтези".into()],
            Some(&(Some("Переводчик & имя".into()), Some("translator_1".into()))),
        );
        assert!(html.contains("Перевод · Китай · 2024"));
        assert!(html.contains("&lt;script&gt;原著&lt;/script&gt;"));
        assert!(html.contains("Alternative &amp; title"));
        assert!(html.contains("href=\"/users/by-handle/translator_1\""));
        assert!(html.contains("Переводчик &amp; имя"));
        assert!(html.contains("В процессе"));
        assert!(html.contains("Фэнтези"));
        assert!(html.contains("&lt;Тег&gt;"));
        assert!(html.contains("Marvel"));
        assert!(html.contains(r#"href="/catalog?fandom=marvel">Marvel</a>"#));
        assert!(html.contains(
            r#"href="/catalog?genre=%D1%84%D1%8D%D0%BD%D1%82%D0%B5%D0%B7%D0%B8">Фэнтези</a>"#
        ));
        assert!(html.contains(r#"href="/catalog?tag=%3C%D1%82%D0%B5%D0%B3%3E">&lt;Тег&gt;</a>"#));
        assert!(!html.contains("<script>"));
        assert!(age_badge("basic").is_empty());
        assert!(age_badge("adult").contains("18+"));
        assert!(age_badge("pro_adult").contains("21+"));
        assert!(age_badge("unknown").is_empty());
        assert!(!public_handle("../private"));
    }
}
