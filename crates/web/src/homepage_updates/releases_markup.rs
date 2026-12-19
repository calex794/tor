//! Render details only for the already allocated live release row.
use axum::response::Html;
use std::collections::HashMap;
use tor_search::repositories::showcases::ReleaseDetails;

use crate::pages::{escape_html, PublicBookCard};

pub(super) fn attach(
    html: Html<String>,
    books: &[PublicBookCard],
    details: &HashMap<u64, ReleaseDetails>,
    states: &[(i64, bool, bool)],
) -> Html<String> {
    let mut html = html.0;
    for book in books {
        let marker = format!("<!--HOME_RELEASE_DETAIL:{}-->", book.id);
        let mut detail = details.get(&book.id).map_or_else(String::new, |chapter| {
            let number = escape_html(&chapter.chapter_no);
            let title = escape_html(&chapter.chapter_title);
            let time = escape_html(&chapter.released_utc);
            format!(
                r#"<a class="home-update-chapter" data-flow-link href="/reader/{}">Глава {number} · {title}</a><span class="home-update-time">{time} UTC</span>"#,
                chapter.chapter_id,
            )
        });
        if let Some((_, reading, saved)) = states
            .iter()
            .find(|(id, _, _)| u64::try_from(*id).ok() == Some(book.id))
        {
            let state = match (*reading, *saved) {
                (true, _) => Some(("reading", "Читаю", "Есть сохранённая позиция чтения")),
                (false, true) => Some(("saved", "В закладках", "Книга добавлена в библиотеку")),
                _ => None,
            };
            if let Some((kind, label, title)) = state {
                detail.push_str(&format!(
                    r#"<span class="home-update-state" title="{title}">{label}</span>"#
                ));
                let row = format!(r#"data-home-update-id="{}""#, book.id);
                html = html.replacen(&row, &format!(r#"{row} data-library-state="{kind}""#), 1);
            }
        }
        html = html.replacen(&marker, &detail, 1);
    }
    Html(html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allocated_release_details_are_rendered_and_escaped() {
        let book = PublicBookCard {
            id: 8,
            title: "Test".into(),
            language: "ru".into(),
            author_name: None,
            genres: Vec::new(),
        };
        let mut details = HashMap::new();
        details.insert(
            8,
            ReleaseDetails {
                chapter_id: 45,
                chapter_no: "12".into(),
                chapter_title: "<unsafe>".into(),
                released_utc: "19.12.2026 05:00".into(),
            },
        );
        let html = attach(
            Html(r#"<article data-home-update-id="8"><!--HOME_RELEASE_DETAIL:8--></article><!--HOME_RELEASE_DETAIL:9-->"#.into()),
            &[book],
            &details,
            &[(8, true, true)],
        )
        .0;
        assert!(html.contains("/reader/45"));
        assert!(html.contains("&lt;unsafe&gt;"));
        assert!(html.contains("19.12.2026 05:00 UTC"));
        assert!(html.contains(r#"data-library-state="reading""#));
        assert!(html.contains("Читаю"));
        assert!(!html.contains("<unsafe>"));
        assert!(html.contains("<!--HOME_RELEASE_DETAIL:9-->"));
    }
}
