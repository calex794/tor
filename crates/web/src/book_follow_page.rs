//! Authenticated book-detail follow controls. Never infer follows from library rows.
#![forbid(unsafe_code)]

use crate::auth_cookies::CookiePolicy;
use axum::http::{HeaderMap, StatusCode};
use std::fmt::Write as _;
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_social::services::follow::PgCreatorFollows;

pub(super) mod admin_preview;
pub(super) mod owner_preview;
mod owner_toc;

/// The ordinary owner experience is unchanged; only an otherwise inaccessible
/// Book may fall back to the independently authorized admin metadata mode.
pub(super) async fn private_book_response(
    state: &crate::AppState,
    headers: &HeaderMap,
    id: u64,
    uri: &axum::http::Uri,
    query: &crate::TocQuery,
) -> Option<axum::response::Response> {
    if let Some(response) =
        owner_preview::private_book_response(state, headers, id, uri, query).await
    {
        return Some(response);
    }
    admin_preview::response(state, headers, id, uri, query).await
}

#[derive(Clone)]
pub(super) struct FollowBookControl {
    accounts: PgAccounts,
    creator_follows: PgCreatorFollows,
    cookies: CookiePolicy,
    paid_author_available: bool,
    cover_upload_available: bool,
}

impl FollowBookControl {
    pub(super) fn new(accounts: PgAccounts, secure: bool, origin: String) -> Self {
        let creator_follows = PgCreatorFollows::new(accounts.pool().clone());
        Self {
            accounts,
            creator_follows,
            cookies: CookiePolicy { secure, origin },
            paid_author_available: false,
            cover_upload_available: false,
        }
    }

    /// Only the router that mounts the real paid publisher may enable links.
    pub(super) fn with_paid_author(mut self, available: bool) -> Self {
        self.paid_author_available = available;
        self
    }

    pub(super) fn with_cover_uploads(mut self, available: bool) -> Self {
        self.cover_upload_available = available;
        self
    }

    /// Reuse the verified account session and cookie origin for public book capture.
    /// Keep referral writes in F-owned repositories, never the public HTML renderer.
    pub(super) fn browser_context(&self) -> (&PgAccounts, &CookiePolicy) {
        (&self.accounts, &self.cookies)
    }

    /// Resolve a reader from the verified active account session only.
    pub(super) async fn verified_reader(
        &self,
        headers: &HeaderMap,
    ) -> Result<Option<i64>, StatusCode> {
        let Some(token) = self.cookies.session_token(headers) else {
            return Ok(None);
        };
        self.accounts
            .active_session_user(&session_token_digest(&token))
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
    }

    /// Only called after the public book visibility check succeeded.
    /// Anonymous readers see a login link, not a CSRF-less mutation form.
    pub(super) async fn render(
        &self,
        headers: &HeaderMap,
        book_id: u64,
    ) -> Result<(String, Vec<String>, Option<i64>), StatusCode> {
        let login = || {
            (
                format!(
                    "<a class=\"ui-button ui-button--ghost\" aria-label=\"Следить за книгой\" href=\"/login?next=/books/{book_id}\">Следить</a>"
                ),
                Vec::new(),
                None,
            )
        };
        let Some(token) = self.cookies.session_token(headers) else {
            return Ok(login());
        };
        let book_id_sql = i64::try_from(book_id).map_err(|_| StatusCode::BAD_REQUEST)?;
        // One SQL statement rechecks the A session and reads B-owned display
        // controls in a single snapshot, including a newly revoked session.
        // Every POST independently rechecks live session, rights and CSRF.
        let state = self
            .creator_follows
            .book_page_follow_state_for_session(&session_token_digest(&token), book_id_sql)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let Some((user_id, state)) = state else {
            return Ok(login());
        };
        let (csrf, cookies) = self.cookies.csrf_for_page(headers);
        let (action, label, accessible_label) = if state.following_book {
            ("unfollow", "Слежу", "Отписаться от книги")
        } else {
            ("follow", "Следить", "Следить за книгой")
        };
        let mut html = format!(
            "<form method=\"post\" action=\"/me/books/{book_id}/{action}\" class=\"book-hero-actions__follow\"><input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\" aria-label=\"{accessible_label}\">{label}</button></form>"
        );
        // Creator identity comes from the B-owned row, never from a credit
        // string or client-supplied author id. A BookFollow remains separate.
        if let Some(creator) = state.creator_user_id.filter(|owner| *owner != user_id) {
            let (route, text) = if state.following_creator {
                (
                    format!("/me/creators/{creator}/unfollow"),
                    "Отписаться от автора",
                )
            } else {
                (
                    format!("/me/books/{book_id}/follow-creator"),
                    "Следить за автором",
                )
            };
            write!(
                html,
                "<form method=\"post\" action=\"{route}\" class=\"book-hero-actions__follow book-hero-actions__creator-follow\"><input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\">{text}</button></form>"
            )
            .expect("String");
        }
        Ok((html, cookies, state.is_owner.then_some(user_id)))
    }
}

/// Inject controls only after the real PostgreSQL owner check. Markers are
/// generated from public TOC numeric IDs, never from submitted HTML.
fn personalize_book_detail(
    html: &str,
    book_id: u64,
    follow: &str,
    is_owner: bool,
    paid_author_available: bool,
) -> String {
    let owner_actions = if is_owner {
        format!(
            "<nav class=\"book-owner-actions\" aria-label=\"Управление книгой\">\
             <a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/me/books/{book_id}/settings\">Свойства книги</a>\
             <a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/books/{book_id}/stats\">Статистика</a>\
             <a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/me/books/{book_id}/issues\">Ошибки текста</a>\
             </nav>"
        )
    } else {
        String::new()
    };
    let chapter_actions = if is_owner {
        format!(
            "<nav class=\"book-chapter-actions\" aria-label=\"Действия с главами\">\
             <a class=\"ui-button ui-button--small\" href=\"/me/books/{book_id}/chapters/new\">Добавить главу</a>\
             <a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/me/books/{book_id}/chapters/import\">Импорт глав из файла</a>\
             </nav>"
        )
    } else {
        String::new()
    };
    let content = html
        .replace("<!--BOOK_FOLLOW_ACTION-->", follow)
        .replace("<!--BOOK_OWNER_ACTIONS-->", &owner_actions)
        .replace("<!--BOOK_OWNER_CHAPTER_ACTIONS-->", &chapter_actions);

    // Remove all owner-only per-chapter markers for guests and other users.
    // Do not put owner controls into an otherwise public cacheable page.
    const PREFIX: &str = "<!--BOOK_OWNER_EDIT:";
    const END: &str = "-->";
    let mut output = String::with_capacity(content.len());
    let mut input = content.as_str();
    while let Some(start) = input.find(PREFIX) {
        output.push_str(&input[..start]);
        input = &input[start + PREFIX.len()..];
        let Some(end) = input.find(END) else {
            // A malformed internal placeholder cannot grant author actions.
            return output;
        };
        let raw = &input[..end];
        let (raw, editable) = match raw.strip_prefix("paid:") {
            Some(id) => (id, paid_author_available),
            None => (raw, true),
        };
        if is_owner
            && editable
            && raw.len() <= 20
            && !raw.is_empty()
            && raw.bytes().all(|value| value.is_ascii_digit())
            && let Ok(chapter_id) = raw.parse::<u64>()
            && chapter_id > 0
        {
            write!(
                output,
                "<a class=\"ui-button ui-button--ghost ui-button--small\" \
                         href=\"/me/books/{book_id}/chapters/{chapter_id}/edit\">Редактировать</a>"
            )
            .expect("String");
        }
        input = &input[end + END.len()..];
    }
    output.push_str(input);
    output
}

/// The public visibility gate runs before this function. Personal state is
/// never embedded into a shared-cacheable public response.
pub(super) async fn attach(
    control: &Option<FollowBookControl>,
    headers: &HeaderMap,
    book_id: u64,
    html: axum::response::Html<String>,
    query: &super::TocQuery,
    read_state: &super::book_detail_toc::BookReadState,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let Some(control) = control else {
        let body = owner_preview::strip_owner_slots(owner_toc::strip_markers(html.0));
        return axum::response::Html(personalize_book_detail(&body, book_id, "", false, false))
            .into_response();
    };
    match control.render(headers, book_id).await {
        Ok((action, cookies, owner)) => {
            let body = match owner {
                Some(actor) => {
                    match owner_toc::decorate(
                        control, headers, book_id, actor, query, html.0, read_state,
                    )
                    .await
                    {
                        Ok(body) => body,
                        Err(status) => return crate::auth_cookies::private_response(status, &[]),
                    }
                }
                None => owner_toc::strip_markers(html.0),
            };
            let body = match owner {
                Some(actor) if query.view.as_deref() != Some("reader") => {
                    match owner_preview::public_owner_extras(control, headers, actor, book_id, body)
                        .await
                    {
                        Ok(body) => body,
                        Err(status) => return crate::auth_cookies::private_response(status, &[]),
                    }
                }
                _ => owner_preview::strip_owner_slots(body),
            };
            crate::auth_cookies::private_response(
                axum::response::Html(personalize_book_detail(
                    &body,
                    book_id,
                    &action,
                    owner.is_some() && query.view.as_deref() != Some("reader"),
                    control.paid_author_available,
                )),
                &cookies,
            )
        }
        Err(status) => crate::auth_cookies::private_response(status, &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAIL: &str =
        "<!--BOOK_FOLLOW_ACTION--><!--BOOK_OWNER_ACTIONS--><!--BOOK_OWNER_CHAPTER_ACTIONS-->\
         <ol><li>Бесплатная<!--BOOK_OWNER_EDIT:12--></li>\
         <li>Платная<!--BOOK_OWNER_EDIT:paid:13--></li></ol>";

    #[test]
    fn owner_can_edit_public_free_chapters_directly_from_the_book() {
        let html = personalize_book_detail(DETAIL, 77, "Следить", true, false);
        assert!(html.contains("Следить"));
        assert!(html.contains("/me/books/77/chapters/new"));
        assert!(html.contains("/me/books/77/chapters/12/edit"));
        assert!(!html.contains("/me/books/77/chapters/13/edit"));
        assert!(html.contains("/me/books/77/settings"));
        assert!(html.contains("/books/77/stats"));
        assert!(html.contains("/me/books/77/issues"));
        assert!(!html.contains("href=\"/me/books/77\""));
        assert!(!html.contains("<!--BOOK_OWNER_"));
    }

    #[test]
    fn owner_can_edit_paid_chapters_only_with_the_real_publisher() {
        let html = personalize_book_detail(DETAIL, 77, "Следить", true, true);
        assert!(html.contains("/me/books/77/chapters/12/edit"));
        assert!(html.contains("/me/books/77/chapters/13/edit"));
        assert!(!html.contains("<!--BOOK_OWNER_"));
    }

    #[test]
    fn guest_and_non_owner_never_receive_authoring_links() {
        for available in [false, true] {
            let html = personalize_book_detail(DETAIL, 77, "Следить", false, available);
            assert!(html.contains("Следить"));
            assert!(!html.contains("/me/books/77"));
            assert!(!html.contains("Редактировать"));
            assert!(!html.contains("<!--BOOK_OWNER_"));
        }
    }

    #[test]
    fn malformed_internal_chapter_marker_is_not_an_author_link() {
        for marker in [
            "<!--BOOK_OWNER_EDIT:12%22onclick=alert(1)-->",
            "<!--BOOK_OWNER_EDIT:paid:12%22onclick=alert(1)-->",
            "<!--BOOK_OWNER_EDIT:paid:0-->",
        ] {
            let html = personalize_book_detail(marker, 77, "", true, true);
            assert!(!html.contains("/edit"));
            assert!(!html.contains("onclick"));
            assert!(!html.contains("<!--BOOK_OWNER_"));
        }
    }
}
