//! Book page reading-state presentation. This is navigation, never a grant.
use super::AppState;
use axum::{http::HeaderMap, response::Html};
use std::time::Duration;
use tor_commerce::repositories::entitlements::{PgDirectEntitlements, ReadablePurchaseLink};
use tor_contracts::paid_delivery::PositiveId;
use tor_reading::services::{PublicBookPage, PublicBookPresentation};

fn decorate(
    mut body: String,
    completed: &[u64],
    purchased: &[ReadablePurchaseLink],
    book: &PublicBookPage,
) -> String {
    // All identifiers come from the bounded, already visible server TOC.
    // Never use a user's title or body as a replacement pattern.
    for id in completed {
        let marker = format!("data-book-detail-chapter=\"{id}\"");
        body = body.replace(
            &marker,
            &format!("{marker} data-book-detail-completed=\"true\""),
        );
    }
    for entry in purchased {
        let Ok(id) = u64::try_from(entry.chapter_id) else {
            continue;
        };
        let Some(chapter) = book.chapters.iter().find(|c| c.id == id && c.is_paid) else {
            continue;
        };
        if entry.purchase_id <= 0 {
            continue;
        }
        let marker = format!("<!--BOOK_OWNER_EDIT:paid:{id}-->");
        let purchase = entry.purchase_id;
        body = body.replace(
            &marker,
            &format!(
                r#"<a class="ui-button ui-button--ghost ui-button--small book-detail-v14__read" href="/read/paid/{id}?purchase_id={purchase}" aria-label="Читать главу {}">Читать</a>{marker}"#,
                chapter.number,
            ),
        );
    }
    body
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
    completed: Vec<u64>,
    purchased: Vec<ReadablePurchaseLink>,
}

impl BookReadState {
    pub(crate) fn new(completed: Vec<u64>, purchased: Vec<ReadablePurchaseLink>) -> Self {
        Self {
            completed,
            purchased,
        }
    }

    pub(crate) fn completed(&self, chapter: i64) -> bool {
        u64::try_from(chapter)
            .ok()
            .is_some_and(|id| self.completed.contains(&id))
    }

    pub(crate) fn purchase_id(&self, chapter: i64) -> Option<i64> {
        self.purchased
            .iter()
            .find(|entry| entry.chapter_id == chapter && entry.purchase_id > 0)
            .map(|entry| entry.purchase_id)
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
    let html = Html(decorate(
        html.0,
        &metadata.completed_chapter_ids,
        &owned,
        book,
    ));
    (
        html,
        BookReadState::new(metadata.completed_chapter_ids.clone(), owned),
    )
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
    use std::fmt::Write as _;
    let mut content = String::new();
    if let Some(page) = page {
        if !page.chapters.is_empty() || offset > 0 {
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
        let result = decorate(
            input.into(),
            &[12],
            &[
                ReadablePurchaseLink {
                    chapter_id: 11,
                    purchase_id: 21,
                },
                ReadablePurchaseLink {
                    chapter_id: 99,
                    purchase_id: 22,
                },
            ],
            &book,
        );
        assert!(
            result.contains("data-book-detail-chapter=\"12\" data-book-detail-completed=\"true\"")
        );
        assert!(!result.contains("data-book-detail-chapter=\"11\" data-book-detail-completed"));
        assert!(result.contains("/read/paid/11?purchase_id=21"));
        assert!(!result.contains("/read/paid/12"));
        assert!(!result.contains("/read/paid/99"));
        assert_eq!(result.matches("book-detail-v14__read").count(), 1);
    }
}
