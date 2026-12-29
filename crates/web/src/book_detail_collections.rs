//! S009 public collection previews on the canonical book page.
use super::{pages::escape_html, AppState};
use axum::response::Html;
use std::{collections::HashSet, fmt::Write as _, time::Duration};
use tor_accounts::{repositories::PgAccounts, services::security::generate_session_token};
use tor_reading::services::PublicBookPresentation;
use tor_social::repositories::book_collections::{BookCollectionPreview, PgBookCollections};

const SLOT: &str = "<!--BOOK_COLLECTIONS-->";

fn rotate_previews(rows: &mut [BookCollectionPreview], seed: usize) {
    let len = rows.len().min(3);
    if len > 0 {
        rows[..len].rotate_left(seed % len);
    }
}

fn render(book: i64, rows: Option<&[BookCollectionPreview]>, covers: &HashSet<u64>) -> String {
    let count = match rows {
        Some(rows) if rows.len() > 50 => "50+".into(),
        Some(rows) => rows.len().to_string(),
        None => String::new(),
    };
    let mut html = format!(
        r#"<section class="book-detail-v14__collections" aria-label="В коллекциях"><div class="book-detail-v14__collection-heading"><h2>В коллекциях</h2><a href="/collections?book_id={book}">Все {count}</a></div>"#
    );
    match rows {
        Some(rows) if !rows.is_empty() => {
            html.push_str(r#"<ul class="book-detail-v14__collection-list">"#);
            for row in rows.iter().take(3) {
                write!(
                    html,
                    r#"<li><a class="book-detail-v14__collection-item" href="/collections/{}"><span class="book-detail-v14__collection-covers" aria-hidden="true">"#,
                    row.id
                )
                .expect("String");
                for id in row.cover_book_ids.iter().take(2) {
                    if u64::try_from(*id).is_ok_and(|id| covers.contains(&id)) {
                        write!(
                            html,
                            r#"<img src="/covers/{id}/card.webp" alt="" loading="lazy" decoding="async">"#
                        )
                        .expect("String");
                    } else {
                        html.push_str("<span></span>");
                    }
                }
                if row.cover_book_ids.is_empty() {
                    html.push_str("<span></span>");
                }
                write!(
                    html,
                    r#"</span><span class="book-detail-v14__collection-copy"><span>{}</span>"#,
                    escape_html(&row.title)
                )
                .expect("String");
                if let Some(count) = row.visible_books {
                    write!(html, "<small>Книг: {count}</small>").expect("String");
                }
                html.push_str("</span></a></li>");
            }
            html.push_str("</ul>");
        }
        Some(_) => html.push_str(
            r#"<p class="book-detail-v14__collection-empty">Пока книга не добавлена ни в одну публичную коллекцию.</p>"#,
        ),
        None => html.push_str(
            r#"<p class="book-detail-v14__collection-empty">Коллекции временно недоступны.</p>"#,
        ),
    }
    write!(
        html,
        r#"<a class="book-detail-v14__collection-add" href="/collections?book_id={book}&amp;mode=add">＋ Добавить в свою коллекцию</a></section>"#
    )
    .expect("String");
    html
}

pub(super) async fn attach(
    state: &AppState,
    book: i64,
    metadata: &PublicBookPresentation,
    digest: Option<&[u8; 32]>,
    html: Html<String>,
) -> Html<String> {
    // The canonical book reader already checked access; the repository
    // independently rechecks the live age rights of the current visitor.
    let Some(catalog) = state.postgres.as_ref().filter(|_| {
        state.follow_control.is_some()
            && matches!(
                metadata.access_level.as_str(),
                "basic" | "adult" | "pro_adult"
            )
    }) else {
        return Html(html.0.replace(SLOT, ""));
    };
    let repo = PgBookCollections::new(catalog.pool());
    let result = tokio::time::timeout(Duration::from_millis(60), async {
        let viewer = match digest {
            Some(digest) => PgAccounts::from_pool(catalog.pool().clone())
                .active_session_user(digest)
                .await
                .ok()?,
            None => None,
        };
        let mut rows = repo.public_containing_book(book, None, viewer).await.ok()?;
        // Random cyclic rotation of the same top three. No visitor state,
        // new tracking cookie, or client script is needed.
        let token = generate_session_token();
        rotate_previews(&mut rows, usize::from(token.as_bytes()[0]));
        let ids: Vec<_> = rows
            .iter()
            .take(3)
            .flat_map(|row| row.cover_book_ids.iter())
            .filter_map(|id| u64::try_from(*id).ok())
            .collect();
        let covers = match state.covers.as_ref() {
            Some(delivery) if !ids.is_empty() => {
                delivery.available_card_ids(&ids).await.unwrap_or_default()
            }
            _ => HashSet::new(),
        };
        Some((rows, covers))
    })
    .await
    .ok()
    .flatten();
    let section = match result {
        Some((rows, covers)) => render(book, Some(&rows), &covers),
        None => render(book, None, &HashSet::new()),
    };
    Html(html.0.replace(SLOT, &section))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_three_rotate_and_add_action_survives_empty_results() {
        let mut rows: Vec<_> = (1..=5)
            .map(|id| BookCollectionPreview {
                id,
                title: format!("&Название {id}"),
                visible_books: Some(2),
                cover_book_ids: vec![9],
            })
            .collect();
        rotate_previews(&mut rows, 1);
        assert_eq!(
            rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            vec![2, 3, 1, 4, 5]
        );
        let html = render(8, Some(&rows), &HashSet::from([9]));
        assert_eq!(
            html.matches("class=\"book-detail-v14__collection-item\"")
                .count(),
            3
        );
        assert!(html.contains("&amp;Название 2"));
        assert!(!html.contains("href=\"/collections/4\""));
        assert!(html.contains("/covers/9/card.webp"));
        assert!(html.contains("Все 5"));
        assert!(render(8, Some(&[]), &HashSet::new()).contains("mode=add"));
        assert!(render(8, None, &HashSet::new()).contains("временно недоступны"));
    }
}
