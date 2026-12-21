//! Fill only server-owned library metadata slots. No chapter bodies or grants.
use crate::pages::{book_detail_presentation::public_handle, escape_html};
use std::{collections::BTreeMap, fmt::Write};
use tor_search::domain::catalog_card::LibraryCardMeta;

const PREFIX: &str = "<!--LIBRARY_CARD_META:";

pub(super) fn marker(book_id: i64, eligible: bool, shelf: bool) -> String {
    if !eligible || book_id <= 0 {
        return String::new();
    }
    let kind = if shelf { "shelf" } else { "card" };
    format!("{PREFIX}{kind}:{book_id}-->")
}

fn render(row: &LibraryCardMeta, shelf: bool, csrf: &str) -> String {
    let mut html = format!(
        r#"<div class="library-card-meta" data-library-card-meta="{}"><div class="library-card-meta__facts">"#,
        row.book_id
    );
    if let Some(rating) = row.work_rating() {
        write!(html, r#"<span title="Оценка произведения">★ {rating}</span>"#).expect("String");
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
    if shelf {
        let (action, label, icon) = if row.following {
            ("unfollow", "Отписаться от обновлений", "●")
        } else {
            ("follow", "Подписаться на обновления", "○")
        };
        let csrf = escape_html(csrf);
        write!(
            html,
            r#"<form class="library-card-meta__follow" method="post" action="/me/books/{}/{action}"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="return_to_library" value="1"><button class="button button--small" type="submit" aria-pressed="{}" aria-label="{label}"><span aria-hidden="true">{icon}</span> {label}</button></form>"#,
            row.book_id, row.following
        )
        .expect("String");
    }
    html.push_str("</div>");
    html
}

pub(crate) fn attach(html: String, metadata: &BTreeMap<i64, LibraryCardMeta>, csrf: &str) -> String {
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
            && matches!(kind, "card" | "shelf")
            && let Some(row) = id.parse::<i64>().ok().and_then(|id| metadata.get(&id))
        {
            out.push_str(&render(row, kind == "shelf", csrf));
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
                "{}{}{}",
                marker(7, true, false),
                marker(7, true, true),
                marker(9, true, true)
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
        assert!(html.contains("token&lt;&amp;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains(PREFIX));
        assert!(!html.contains("data-library-card-meta=\"9\""));
        assert!(marker(7, false, true).is_empty());
        let mut row = rows.get(&7).unwrap().clone();
        row.creator_handle = Some("../wrong".into());
        row.work_votes = 0;
        let html = render(&row, false, "");
        assert!(!html.contains("/users/by-handle/"));
        assert!(!html.contains("★"));
    }
}
