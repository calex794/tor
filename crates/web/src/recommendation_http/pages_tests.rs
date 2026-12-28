use super::*;
use tor_recommendations::domain::feedback::FeedItem;
#[test]
fn cards_escape_titles_and_keep_plain_navigation_without_js() {
    let feed = Feed {
        items: vec![FeedItem {
            book_id: "12".into(),
            title: "<script>unsafe</script>".into(),
            reason: "similar_by_content".into(),
            source: "content".into(),
            algorithm_version: "recommendations_v1",
            ticket: Some("x".repeat(43)),
            feedback_revision: Some(0),
        }],
        generation_id: None,
        next_cursor: None,
        personalized: true,
    };
    let result = panel(&feed, &"c".repeat(43));
    assert!(result.contains("href=\"/books/12\""));
    assert!(!result.contains("<script>unsafe"));
    assert!(result.contains("&lt;script&gt;"));
    assert!(!result.contains("user_id"));
    assert!(!result.contains("?ticket="));
    assert!(!result.contains("data-rec-ticket"));
    assert!(!result.contains("<script"));
}

#[test]
fn library_panel_does_not_repeat_visible_books_or_show_access_disclaimer() {
    let make_feed = || Feed {
        items: [12, 13]
            .into_iter()
            .map(|id| FeedItem {
                book_id: id.to_string(),
                title: format!("Book {id}"),
                reason: "new_release".into(),
                source: "catalog".into(),
                algorithm_version: "recommendations_v1",
                ticket: None,
                feedback_revision: Some(0),
            })
            .collect(),
        ..Feed::empty()
    };
    let html = library_panel(make_feed(), "csrf", &[12]);
    assert!(!html.contains(r#"href="/books/12""#));
    assert!(html.contains(r#"href="/books/13""#));
    assert!(html.contains("Не интересно"));
    assert!(!html.contains("Рекомендация не предоставляет"));
    assert!(library_panel(make_feed(), "csrf", &[12, 13]).is_empty());
}

#[test]
fn book_detail_keeps_manual_relations_and_real_thematic_candidates() {
    let mut items = Vec::new();
    for id in 1..=8 {
        let manual = id <= 4;
        items.push(FeedItem {
            book_id: id.to_string(),
            title: format!("Book {id}"),
            reason: if manual {
                "manually_related".into()
            } else {
                "similar_by_content".into()
            },
            source: if manual {
                "manual".into()
            } else {
                "content".into()
            },
            algorithm_version: "metadata_manual_v1",
            ticket: None,
            feedback_revision: Some(0),
        });
    }
    let feed = Feed {
        items,
        generation_id: None,
        next_cursor: None,
        personalized: false,
    };
    let html = book_detail_panel(&feed, &"c".repeat(43), &Default::default(), None);
    assert_eq!(html.matches("data-rec-card").count(), 6);
    for id in [1, 2, 3, 5, 6, 7] {
        assert!(html.contains(&format!("href=\"/books/{id}\"")));
        assert!(html.contains(&format!("name=\"book_id\" value=\"{id}\"")));
    }
    assert!(!html.contains("href=\"/books/4\""));
    assert!(!html.contains("href=\"/books/8\""));
    assert!(html.contains("aria-label=\"Связанные книги\""));
    assert!(html.contains("aria-label=\"Похожие книги\""));
    assert!(html.contains("book-detail-rec-preferences"));
}

struct ProofIssuer;
impl tor_contracts::exposure::ObservationIssuer for ProofIssuer {
    fn issue(&self, card: tor_contracts::exposure::CardObservation) -> Option<String> {
        assert_eq!(
            card.surface,
            tor_contracts::exposure::ExposureSurface::ReaderEnd
        );
        assert!(card.editorial.is_none());
        Some("A".repeat(43))
    }
}

#[test]
fn reader_shelf_is_escaped_and_only_live_delivery_mints_observation() {
    let feed = Feed {
        items: vec![FeedItem {
            book_id: "12".into(),
            title: "<script>reader</script>".into(),
            reason: "similar_by_content".into(),
            source: "teammate".into(),
            algorithm_version: "reader_end_shelf_504010_v1",
            ticket: None,
            feedback_revision: None,
        }],
        generation_id: None,
        next_cursor: None,
        personalized: false,
    };
    let preview = shelf_panel_observed(&feed, None);
    assert!(preview.contains("data-rec-source=\"teammate\""));
    assert!(preview.contains("href=\"/books/12\""));
    assert!(preview.contains("/covers/12/card.webp"));
    assert!(preview.contains("&lt;script&gt;reader&lt;/script&gt;"));
    assert!(!preview.contains("data-flow-proof"));
    assert!(!preview.contains("<script>reader"));
    let delivered = shelf_panel_observed(&feed, Some(&ProofIssuer));
    assert!(delivered.contains(&format!("data-flow-proof=\"{}\"", "A".repeat(43))));
    assert!(delivered.contains("data-flow-link"));
    let mut legacy = feed;
    legacy.items[0].source = "site".into();
    let other_authors = shelf_panel_observed(&legacy, None);
    assert!(other_authors.contains("data-rec-source=\"site\""));
    assert!(!other_authors.contains("Другие авторы"));
    assert!(!preview.contains("Из команды автора"));
    assert!(preview.contains("<h2>Ещё книги</h2>"));
    assert!(!preview.contains("book-mini-card__meta"));
}

#[test]
fn free_reader_shelf_follows_navigation_and_discussion() {
    let html = include_str!("../../templates/reader.html");
    let nav = html.rfind("<!--CHAPTER_NAVIGATION-->").unwrap();
    let shelf = html.find("<!--READER_END_SHELF-->").unwrap();
    let discussion = html.find("<!--FREE_CHAPTER_COMMENTS-->").unwrap();
    let promo = html.find("<!--EDITORIAL_PROMOTION-->").unwrap();
    assert_eq!(html.matches("<!--CHAPTER_NAVIGATION-->").count(), 1);
    assert!(nav < discussion && discussion < promo && promo < shelf);
}
