//! Render completion facts in the existing private library workspace.
use super::{book_art, escape_html};
use std::{collections::HashSet, fmt::Write};
use tor_reading::services::library::history::ReadingHistoryPage;

pub(crate) fn history_cards(page: Option<&ReadingHistoryPage>, covers: &HashSet<u64>) -> String {
    let mut html = String::from(
        r#"<section class="library-pane" aria-labelledby="library-history-heading">
        <div class="library-pane-head"><h2 id="library-history-heading">История завершения глав</h2></div>
        <p>Первые подтверждённые завершения доступных в каталоге глав. Повторные чтения и открытия без завершения не учитываются. Время — МСК.</p>
        <div class="library-history-list">"#,
    );
    match page {
        None => html.push_str(r#"<p class="library-placeholder">История временно недоступна.</p>"#),
        Some(page) if page.items.is_empty() => html
            .push_str(r#"<p class="library-placeholder">Подтверждённых завершений пока нет.</p>"#),
        Some(page) => {
            write!(
                html,
                r#"<p class="library-v10__page-count">Показано на странице: {}</p>"#,
                page.items.len()
            )
            .expect("write history count");
            for item in &page.items {
                let art = book_art(item.book_id, true, Some(covers));
                let meta = super::card_metadata::marker(item.book_id, true, false);
                write!(
                    html,
                    r#"<article class="library-history-card">{art}<div><h3><a href="/books/{}">{}</a></h3>{meta}<p>Глава {}. {}</p></div><time>{}</time></article>"#,
                    item.book_id,
                    escape_html(&item.book_title),
                    item.chapter_no,
                    escape_html(&item.chapter_title),
                    escape_html(&item.completed_msk),
                )
                .expect("write history entry");
            }
            if let Some(before) = page.next_before {
                write!(
                    html,
                    r#"<p class="library-cursor"><a href="/me/library?view=history&amp;history_before={before}">Более ранние завершения</a></p>"#
                )
                .expect("write history cursor");
            }
        }
    }
    html.push_str("</div></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_reading::services::library::history::ReadingHistoryItem;

    #[test]
    fn history_escapes_titles_and_only_links_to_book() {
        let page = ReadingHistoryPage {
            items: vec![ReadingHistoryItem {
                book_id: 7,
                book_title: "<script>".to_owned(),
                chapter_id: 19,
                chapter_no: 2,
                chapter_title: "A&B".to_owned(),
                completed_msk: "20.12.2026 12:00".to_owned(),
            }],
            next_before: Some(19),
        };
        let html = history_cards(Some(&page), &HashSet::from([7]));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("A&amp;B"));
        assert!(html.contains("history_before=19"));
        assert!(html.contains(r#"href="/books/7""#));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("/read/"));
        assert!(html.contains("/covers/7/card.webp"));
        assert!(!history_cards(Some(&page), &HashSet::new()).contains("/covers/7/card.webp"));
        assert!(history_cards(None, &HashSet::new()).contains("временно недоступна"));
    }
}
