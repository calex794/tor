//! Book page reading-state presentation. This is navigation, never a grant.
use super::AppState;
use axum::{http::HeaderMap, response::Html};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::time::Duration;
use tor_commerce::repositories::entitlements::{PgDirectEntitlements, ReadablePurchaseLink};
use tor_contracts::paid_delivery::PositiveId;
use tor_reading::services::{PublicBookPage, PublicBookPresentation};

// Only canonical numeric markers emitted by the server's TOC renderer.
// Escaped titles/descriptions and noncanonical or malformed tags are unchanged.
fn marker_id(text: &str) -> Option<u64> {
    if text.is_empty()
        || (text.len() > 1 && text.starts_with('0'))
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}

fn decorate(body: String, state: &BookReadState, book: &PublicBookPage) -> String {
    if state.completed.is_empty() && state.purchased.is_empty() {
        return body;
    }
    // Intersect verified purchases with this page's visible paid chapters.
    // The state is request-local and is navigation metadata, never a grant.
    let mut paid = HashMap::new();
    if !state.purchased.is_empty() {
        for chapter in &book.chapters {
            if chapter.is_paid
                && let Ok(id) = i64::try_from(chapter.id)
                && let Some(purchase) = state.purchase_id(id)
            {
                paid.entry(chapter.id).or_insert((chapter.number, purchase));
            }
        }
    }
    if state.completed.is_empty() && paid.is_empty() {
        return body;
    }
    // A single linear pass over the already generated HTML. Every TOC tag
    // and marker is copied once, rather than replacing the entire document
    // once for every completed chapter/purchase. Keep owner edit markers.
    let mut out = String::with_capacity(body.len());
    let mut parts = body.split('<');
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some(rest) = part.strip_prefix("!--BOOK_OWNER_EDIT:paid:")
            && let Some((raw, _)) = rest.split_once("-->")
            && let Some(id) = marker_id(raw)
            && let Some(&(number, purchase)) = paid.get(&id)
        {
            write!(
                out,
                r#"<a class="ui-button ui-button--ghost ui-button--small book-detail-v14__read" href="/read/paid/{id}?purchase_id={purchase}" aria-label="Читать главу {number}">Читать</a>"#
            )
            .expect("String");
        }
        out.push('<');
        if !state.completed.is_empty()
            && part.starts_with("li ")
            && let Some((tag, tail)) = part.split_once('>')
            && let Some((before, rest)) = tag.split_once(" data-book-detail-chapter=\"")
            && let Some((raw, after)) = rest.split_once('"')
            && let Some(id) = marker_id(raw)
            && state.completed.contains(&id)
        {
            out.push_str(before);
            out.push_str(" data-book-detail-chapter=\"");
            out.push_str(raw);
            out.push_str("\" data-book-detail-completed=\"true\"");
            out.push_str(after);
            out.push('>');
            out.push_str(tail);
        } else {
            out.push_str(part);
        }
    }
    out
}

async fn purchases(
    state: &AppState,
    headers: &HeaderMap,
    book: &PublicBookPage,
) -> Vec<ReadablePurchaseLink> {
    if !state.paid_reader_browser_enabled {
        return Vec::new();
    }
    let ids: Vec<_> = book
        .chapters
        .iter()
        .filter(|chapter| chapter.is_paid)
        .filter_map(|chapter| i64::try_from(chapter.id).ok())
        .collect();
    if ids.is_empty() {
        return Vec::new();
    }
    let Some(control) = state.follow_control.as_ref() else {
        return Vec::new();
    };
    let (accounts, cookies) = control.browser_context();
    if cookies.session_token(headers).is_none() {
        return Vec::new();
    }
    // Optional decoration must not hold up the public book page. Failure
    // never grants a link, and the existing paywall remains available.
    tokio::time::timeout(Duration::from_millis(60), async {
        let actor = control.verified_reader(headers).await.ok().flatten()?;
        let actor = PositiveId::new(actor).ok()?;
        PgDirectEntitlements::new(accounts.pool().clone())
            .readable_purchase_links_for_book_page(actor, &ids)
            .await
            .ok()
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// A bounded, request-local projection shared with the verified owner TOC.
/// Never resolve purchases from editor permission or an HTML string.
#[derive(Default)]
pub(crate) struct BookReadState {
    completed: HashSet<u64>,
    purchased: HashMap<i64, i64>,
}

impl BookReadState {
    pub(crate) fn new(completed: Vec<u64>, purchased: Vec<ReadablePurchaseLink>) -> Self {
        let mut purchases = HashMap::with_capacity(purchased.len());
        for entry in purchased {
            if entry.purchase_id > 0 {
                purchases
                    .entry(entry.chapter_id)
                    .or_insert(entry.purchase_id);
            }
        }
        Self {
            completed: completed.into_iter().collect(),
            purchased: purchases,
        }
    }

    pub(crate) fn completed(&self, chapter: i64) -> bool {
        u64::try_from(chapter)
            .ok()
            .is_some_and(|id| self.completed.contains(&id))
    }

    pub(crate) fn purchase_id(&self, chapter: i64) -> Option<i64> {
        self.purchased.get(&chapter).copied()
    }
}

pub(super) async fn attach(
    state: &AppState,
    headers: &HeaderMap,
    book: &PublicBookPage,
    metadata: &PublicBookPresentation,
    html: Html<String>,
) -> (Html<String>, BookReadState) {
    let owned = purchases(state, headers, book).await;
    let read_state = BookReadState::new(metadata.completed_chapter_ids.clone(), owned);
    let html = Html(decorate(html.0, &read_state, book));
    (html, read_state)
}

/// Optional public metadata uses its own snapshot and live reader gate.
/// A failure hides announcements without affecting the released TOC.
pub(super) async fn upcoming_page(
    state: &AppState,
    book: u64,
    digest: Option<&[u8; 32]>,
    offset: i64,
) -> Option<tor_books::repositories::postgres::book_delayed_schedule::PublicDelayedPage> {
    let catalog = state.postgres.as_ref()?;
    let book = i64::try_from(book).ok()?;
    tor_books::repositories::postgres::PgAuthoring::new(catalog.pool().clone())
        .public_delayed_preview(book, digest, offset)
        .await
        .ok()
        .flatten()
}

pub(super) fn attach_upcoming(
    mut html: Html<String>,
    book: u64,
    offset: i64,
    page: Option<&tor_books::repositories::postgres::book_delayed_schedule::PublicDelayedPage>,
) -> Html<String> {
    let mut content = String::new();
    if let Some(page) = page
        && (!page.chapters.is_empty() || offset > 0)
    {
        content.push_str(r#"<section id="delayed-chapters" class="book-section-card" aria-label="Отложенные главы"><h2>Отложенные главы</h2><p>До выпуска доступны только названия. Указанные сроки расчётные.</p><ol>"#);
        for chapter in &page.chapters {
            let title = crate::pages::escape_html(&chapter.title);
            write!(
                content,
                "<li><span>№{} · {title}</span> <small>В отложке",
                chapter.number
            )
            .expect("String");
            if let Some(date) = &chapter.release_moscow {
                write!(content, " · {} МСК", crate::pages::escape_html(date)).expect("String");
            }
            content.push_str("</small></li>");
        }
        content.push_str("</ol>");
        if offset > 0 {
            write!(
                content,
                r#"<a class="ui-button ui-button--ghost" href="/books/{book}?upcoming_after={}#delayed-chapters">Предыдущие</a>"#,
                offset.saturating_sub(100).max(0),
            )
            .expect("String");
        }
        if let Some(next) = page.next_offset {
            write!(
                content,
                r#"<a class="ui-button ui-button--ghost" href="/books/{book}?upcoming_after={next}#delayed-chapters">Следующие</a>"#,
            )
            .expect("String");
        }
        content.push_str("</section>");
    }
    html.0 = html.0.replace("<!--DELAYED_CHAPTERS-->", &content);
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_reading::services::PublicChapterLink;

    #[test]
    fn upcoming_titles_are_not_reader_links_or_offer_items() {
        use tor_books::repositories::postgres::book_delayed_schedule::{
            PublicDelayedChapter, PublicDelayedPage,
        };
        let page = PublicDelayedPage {
            chapters: vec![PublicDelayedChapter {
                number: 12,
                title: "<secret>".into(),
                release_moscow: Some("01.01.2027 09:00".into()),
            }],
            next_offset: Some(100),
        };
        let shell = || Html("<!--DELAYED_CHAPTERS-->".into());
        assert_eq!(attach_upcoming(shell(), 1, 0, None).0, "");
        let body = attach_upcoming(shell(), 1, 0, Some(&page)).0;
        assert!(body.contains("&lt;secret&gt;"));
        assert!(body.contains("01.01.2027 09:00 МСК"));
        assert!(body.contains("upcoming_after=100"));
        assert!(!body.contains("data-book-detail-chapter="));
        assert!(!body.contains("/reader/"));
        assert!(!body.contains("/read/paid/"));
        assert!(!body.contains("purchase_id="));
        let json = serde_json::to_value(&page).unwrap();
        assert_eq!(json["chapters"][0]["number"], 12);
        assert!(json["chapters"][0].get("chapter_id").is_none());
        assert!(json["chapters"][0].get("price_minor").is_none());
    }

    #[test]
    fn only_confirmed_visible_purchase_has_read_button() {
        let book = PublicBookPage {
            id: 1,
            title: "Книга".into(),
            language: "ru".into(),
            author_name: String::new(),
            genres: Vec::new(),
            description: String::new(),
            chapters: [11, 12]
                .into_iter()
                .map(|id| PublicChapterLink {
                    id,
                    number: id as i32,
                    title: "Глава".into(),
                    is_paid: true,
                    price_minor: 100,
                })
                .collect(),
            next_cursor: None,
        };
        let input = r#"<li data-book-detail-chapter="11"><!--BOOK_OWNER_EDIT:paid:11--></li><li data-book-detail-chapter="12"><!--BOOK_OWNER_EDIT:paid:12--></li>"#;
        let state = BookReadState::new(
            vec![12],
            vec![
                ReadablePurchaseLink {
                    chapter_id: 11,
                    purchase_id: 21,
                },
                ReadablePurchaseLink {
                    chapter_id: 99,
                    purchase_id: 22,
                },
            ],
        );
        let result = decorate(input.into(), &state, &book);
        assert!(
            result.contains("data-book-detail-chapter=\"12\" data-book-detail-completed=\"true\"")
        );
        assert!(!result.contains("data-book-detail-chapter=\"11\" data-book-detail-completed"));
        assert!(result.contains("/read/paid/11?purchase_id=21"));
        assert!(!result.contains("/read/paid/12"));
        assert!(!result.contains("/read/paid/99"));
        assert_eq!(result.matches("book-detail-v14__read").count(), 1);
    }

    #[test]
    fn large_visible_toc_keeps_exact_markup_and_owner_markers() {
        let book = PublicBookPage {
            id: 1,
            title: "Книга".into(),
            language: "ru".into(),
            author_name: String::new(),
            genres: Vec::new(),
            description: String::new(),
            chapters: (1..=200)
                .map(|id| PublicChapterLink {
                    id,
                    number: id as i32,
                    title: "<unsafe & title>".into(),
                    is_paid: id % 2 == 0,
                    price_minor: if id % 2 == 0 { 100 } else { 0 },
                })
                .collect(),
            next_cursor: None,
        };
        let empty = BookReadState::default();
        let mut input = String::from("<main><p>&lt;!--BOOK_OWNER_EDIT:paid:2--&gt;</p>");
        let mut expected = input.clone();
        let mut completed = Vec::new();
        let mut purchased = Vec::new();
        for chapter in &book.chapters {
            let id = chapter.id;
            let number = chapter.number;
            let marker = if chapter.is_paid {
                format!("<!--BOOK_OWNER_EDIT:paid:{id}-->")
            } else {
                format!("<!--BOOK_OWNER_EDIT:{id}-->")
            };
            let attr = if id % 3 == 0 {
                completed.push(id);
                " data-book-detail-completed=\"true\""
            } else {
                ""
            };
            let button = if chapter.is_paid && id % 4 == 0 {
                let purchase = i64::try_from(id).unwrap() + 1000;
                purchased.push(ReadablePurchaseLink {
                    chapter_id: i64::try_from(id).unwrap(),
                    purchase_id: purchase,
                });
                format!(
                    r#"<a class="ui-button ui-button--ghost ui-button--small book-detail-v14__read" href="/read/paid/{id}?purchase_id={purchase}" aria-label="Читать главу {number}">Читать</a>"#
                )
            } else {
                String::new()
            };
            write!(
                input,
                r#"<li data-book-detail-chapter="{id}">&lt;unsafe &amp; title&gt;{marker}</li>"#
            )
            .unwrap();
            write!(
                expected,
                r#"<li data-book-detail-chapter="{id}"{attr}>&lt;unsafe &amp; title&gt;{button}{marker}</li>"#
            )
            .unwrap();
        }
        // Untrusted text is escaped by the renderer. Invalid/unknown numeric
        // markers and free chapters never acquire a paid reader link.
        let tail = r#"<li data-book-detail-chapter="003"><!--BOOK_OWNER_EDIT:paid:004--></li><!--BOOK_OWNER_EDIT:paid:999--><!--BOOK_OWNER_EDIT:paid:5--></main>"#;
        input.push_str(tail);
        expected.push_str(tail);
        purchased.extend([
            ReadablePurchaseLink {
                chapter_id: 999,
                purchase_id: 10000,
            },
            ReadablePurchaseLink {
                chapter_id: 5,
                purchase_id: 10001,
            },
            ReadablePurchaseLink {
                chapter_id: 2,
                purchase_id: -1,
            },
            ReadablePurchaseLink {
                chapter_id: 4,
                purchase_id: 99999,
            },
        ]);
        completed.push(3);
        assert_eq!(decorate(input.clone(), &empty, &book), input);
        let state = BookReadState::new(completed, purchased);
        let result = decorate(input, &state, &book);
        assert_eq!(result, expected);
        assert_eq!(
            result
                .matches("data-book-detail-completed=\"true\"")
                .count(),
            66
        );
        assert_eq!(result.matches("book-detail-v14__read").count(), 50);
        assert_eq!(state.purchase_id(4), Some(1004));
        assert_eq!(state.purchase_id(2), None);
    }
}
