//! Fill only server-owned library metadata slots. No chapter bodies or grants.
use crate::pages::{
    book_card_parts::library_cover_image, book_detail_presentation::public_handle, escape_html,
};
use std::{collections::BTreeMap, fmt::Write};
use tor_search::domain::catalog_card::LibraryCardMeta;

const PREFIX: &str = "<!--LIBRARY_CARD_META:";
const HEART: &str = r#"<svg aria-hidden="true" focusable="false" viewBox="0 0 24 24"><path d="M20.8 4.6a5.5 5.5 0 0 0-7.8 0L12 5.7l-1.1-1.1a5.5 5.5 0 0 0-7.8 7.8l1.1 1.1L12 21l7.8-7.5 1-1.1a5.5 5.5 0 0 0 0-7.8z"/></svg>"#;
const BELL: &str = r#"<svg aria-hidden="true" focusable="false" viewBox="0 0 24 24"><path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9"/><path d="M10 21h4"/></svg>"#;

pub(super) fn book_art(
    book_id: i64,
    public_visible: bool,
    confirmed_covers: Option<&std::collections::HashSet<u64>>,
) -> String {
    book_art_with_controls(book_id, public_visible, confirmed_covers, "")
}

pub(super) fn book_art_with_controls(
    book_id: i64,
    public_visible: bool,
    confirmed_covers: Option<&std::collections::HashSet<u64>>,
    controls: &str,
) -> String {
    let confirmed =
        confirmed_covers.is_none_or(|ids| u64::try_from(book_id).is_ok_and(|id| ids.contains(&id)));
    let image = if public_visible && book_id > 0 && confirmed {
        library_cover_image(book_id)
    } else {
        String::new()
    };
    let hidden = if controls.is_empty() {
        r#" aria-hidden="true""#
    } else {
        ""
    };
    format!(
        r#"<div class="library-book-art"{hidden}><span class="library-book-art__spine" aria-hidden="true"></span><span class="library-book-art__glyph" aria-hidden="true">✦</span>{image}{controls}</div>"#
    )
}

/// This heart is a private shelf favorite, not a public book reaction.
/// The POST changes only the favorite bit and does not overwrite a newer label.
pub(super) fn cover_actions(book_id: i64, favorite: bool, csrf: &str) -> String {
    let csrf = escape_html(csrf);
    let next = if favorite { "0" } else { "1" };
    let label = if favorite {
        "Убрать из избранного"
    } else {
        "Добавить в избранное"
    };
    format!(
        r#"<div class="library-book-art__controls"><form method="post" action="/me/library/{book_id}/preferences"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="set_favorite" value="{next}"><button type="submit" class="library-cover-action" aria-pressed="{favorite}" aria-label="{label}" title="{label}">{HEART}</button></form>{PREFIX}follow:{book_id}--></div>"#
    )
}

fn render_follow(row: &LibraryCardMeta, csrf: &str) -> String {
    let (action, label) = if row.following {
        ("unfollow", "Отписаться от обновлений")
    } else {
        ("follow", "Подписаться на обновления")
    };
    let csrf = escape_html(csrf);
    format!(
        r#"<form class="library-card-meta__follow" method="post" action="/me/books/{}/{action}"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="return_to_library" value="1"><button class="library-cover-action" type="submit" aria-pressed="{}" aria-label="{label}" title="{label}">{BELL}</button></form>"#,
        row.book_id, row.following
    )
}

pub(super) fn marker(book_id: i64, eligible: bool, shelf: bool) -> String {
    if !eligible || book_id <= 0 {
        return String::new();
    }
    let kind = if shelf { "shelf" } else { "card" };
    format!("{PREFIX}{kind}:{book_id}-->")
}

fn render(row: &LibraryCardMeta, shelf: bool) -> String {
    let mut html = format!(
        r#"<div class="library-card-meta" data-library-card-meta="{}"><div class="library-card-meta__facts">"#,
        row.book_id
    );
    if let Some(rating) = row.work_rating() {
        write!(
            html,
            r#"<span title="Оценка произведения">★ {rating}</span>"#
        )
        .expect("String");
    }
    if row.published >= 0 {
        write!(html, "<span>Глав: {}</span>", row.published).expect("String");
    }
    let age = match row.age.as_str() {
        "adult" => "18+",
        "pro_adult" => "21+",
        _ => "",
    };
    if !age.is_empty() {
        write!(html, r#"<span class="library-card-meta__age">{age}</span>"#).expect("String");
    }
    let status = match row.project_status.as_str() {
        "ongoing" => "В процессе",
        "completed" => "Завершён",
        "paused" => "Приостановлен",
        "planned" => "Запланирован",
        _ => "",
    };
    if !status.is_empty() {
        write!(html, "<span>{status}</span>").expect("String");
    }
    html.push_str("</div>");
    let handle = row
        .creator_handle
        .as_deref()
        .filter(|value| public_handle(value));
    let name = row
        .creator_name
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .or(handle);
    if let Some(name) = name {
        let role = if matches!(
            row.catalog_section.as_str(),
            "novels/chinese"
                | "novels/korean"
                | "novels/japanese"
                | "novels/english"
                | "fanfic/translated"
        ) {
            "Переводчик"
        } else {
            "Опубликовал"
        };
        let name = escape_html(name);
        write!(
            html,
            r#"<div class="library-card-meta__creator" title="{role}: {name}"><span>{role}:</span> "#
        )
        .expect("String");
        if let Some(handle) = handle {
            write!(html, r#"<a href="/users/by-handle/{handle}">{name}</a>"#).expect("String");
        } else {
            html.push_str(&name);
        }
        html.push_str("</div>");
    }
    if !shelf && row.published > 0 && (0..=row.published).contains(&row.completed) {
        write!(
            html,
            r#"<div class="library-v10__progress"><span>Прочитано глав: {} / {}</span><progress max="{}" value="{}" aria-label="Прогресс чтения"></progress></div>"#,
            row.completed, row.published, row.published, row.completed
        )
        .expect("String");
    }
    if row.new_chapters > 0 {
        write!(
            html,
            r#"<span class="library-card-meta__new" title="Опубликовано после сохранённой позиции">Новые главы: +{}</span>"#,
            row.new_chapters
        )
        .expect("String");
    }
    html.push_str("</div>");
    html
}

pub(crate) fn attach(
    html: String,
    metadata: &BTreeMap<i64, LibraryCardMeta>,
    csrf: &str,
) -> String {
    let mut parts = html.split(PREFIX);
    let mut out = String::with_capacity(html.len());
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let Some((raw, suffix)) = part.split_once("-->") else {
            out.push_str(PREFIX);
            out.push_str(part);
            continue;
        };
        if let Some((kind, id)) = raw.split_once(':')
            && let Some(row) = id.parse::<i64>().ok().and_then(|id| metadata.get(&id))
        {
            match kind {
                "card" | "shelf" => out.push_str(&render(row, kind == "shelf")),
                "follow" => out.push_str(&render_follow(row, csrf)),
                _ => {}
            }
        }
        out.push_str(suffix);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_literal_bounded_and_no_missing_data_is_fabricated() {
        let row = LibraryCardMeta {
            book_id: 7,
            creator_name: Some("Very long <script> & translator".to_owned()),
            creator_handle: Some("translator_1".to_owned()),
            catalog_section: "novels/chinese".to_owned(),
            project_status: "ongoing".to_owned(),
            age: "adult".to_owned(),
            published: 12,
            completed: 3,
            new_chapters: 2,
            following: true,
            work_sum: 10,
            work_votes: 3,
        };
        let rows = BTreeMap::from([(7, row)]);
        let html = attach(
            format!(
                "{}{}{}{}",
                marker(7, true, false),
                marker(7, true, true),
                marker(9, true, true),
                cover_actions(7, true, "token<&")
            ),
            &rows,
            "token<&",
        );
        assert!(html.contains("/users/by-handle/translator_1"));
        assert!(html.contains("Very long &lt;script&gt; &amp; translator"));
        assert!(html.contains("★ 3.33"));
        assert!(html.contains("Глав: 12"));
        assert!(html.contains("18+"));
        assert!(html.contains("Прочитано глав: 3 / 12"));
        assert_eq!(html.matches("<progress ").count(), 1);
        assert!(html.contains("/me/books/7/unfollow"));
        assert!(html.contains("name=\"set_favorite\" value=\"0\""));
        assert_eq!(html.matches("aria-pressed=\"true\"").count(), 2);
        assert!(html.contains("token&lt;&amp;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains(PREFIX));
        assert!(!html.contains("data-library-card-meta=\"9\""));
        assert!(marker(7, false, true).is_empty());
        let mut row = rows.get(&7).unwrap().clone();
        row.creator_handle = Some("../wrong".into());
        row.work_votes = 0;
        let html = render(&row, false);
        assert!(!html.contains("/users/by-handle/"));
        assert!(!html.contains("★"));
    }

    #[test]
    fn cover_buttons_are_not_in_an_aria_hidden_container() {
        let covers = std::collections::HashSet::from([7]);
        let controls = cover_actions(7, false, "csrf");
        let art = book_art_with_controls(7, true, Some(&covers), &controls);
        assert!(art.starts_with(r#"<div class="library-book-art">"#));
        assert!(art.contains("/covers/7/card.webp"));
        assert!(art.contains("aria-label=\"Добавить в избранное\""));
        assert!(art.contains("name=\"set_favorite\" value=\"1\""));
        assert!(book_art(7, false, Some(&covers)).contains("aria-hidden=\"true\""));
    }
}
