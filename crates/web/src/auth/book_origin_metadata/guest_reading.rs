//! AUTH-READ: owner preparation and one explicitly admitted existing-book pilot.
use super::super::{book_registration_http, deny, session_user, AuthState};
use crate::{
    auth_cookies::private_response, author_pages, guest_reading_pilot::GuestReadingPilot, pages,
};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::post,
    Router,
};
use serde::Deserialize;
use tor_books::{repositories::postgres::ManagedGuestReading, services::authoring::AuthorError};
use tor_contracts::guest_reading::GuestReadingPolicy;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GuestForm {
    guest_read_mode: String,
    guest_open_through_chapter_no: String,
    guest_preview_percent: String,
    expected_revision: i64,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route("/me/books/{id}/settings/guest-reading", post(save))
}

pub(super) fn pilot_enabled(
    state: &AuthState,
    pilot: Option<axum::Extension<GuestReadingPilot>>,
    book_id: i64,
) -> bool {
    state.free_content.is_some() && pilot.is_some_and(|pilot| pilot.0.allows(book_id))
}

pub(super) fn access_fields(current: ManagedGuestReading, pilot: bool) -> String {
    let fields = author_pages::guest_reading_fields_for_policy(current.policy, pilot, false);
    format!(
        r#"<div class="bp-access-group">{fields}<input type="hidden" name="guest_revision" value="{}"></div>"#,
        current.revision
    )
}

fn editor(
    id: i64,
    current: ManagedGuestReading,
    csrf: &str,
    pilot_enabled: bool,
    review: bool,
) -> String {
    let fields =
        author_pages::guest_reading_fields_for_policy(current.policy, pilot_enabled, review);
    let confirmation = if review {
        r#"<label class="author-editor__field is-wide author-editor__check">
<input type="checkbox" required> Я сравнил настройки и хочу сохранить свой вариант</label>"#
    } else {
        ""
    };
    format!(
        r#"<form class="author-editor__form bp-access-form" method="post" action="/me/books/{id}/settings/guest-reading">
{fields}
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="expected_revision" value="{}">
{confirmation}
<div class="author-editor__actions"><button class="ui-button" type="submit" aria-label="Сохранить параметры гостевого чтения">Сохранить</button></div>
</form>"#,
        pages::escape_html(csrf),
        current.revision
    )
}

fn comparison(
    id: i64,
    current: ManagedGuestReading,
    requested: GuestReadingPolicy,
    csrf: &str,
    pilot: bool,
) -> String {
    let saved = current.policy;
    let mode = if saved.mode() == "open" {
        "открытое чтение"
    } else {
        "полный текст после входа"
    };
    let cutoff = saved.open_through();
    let limit = if cutoff == 0 {
        "без полностью открытых глав".to_owned()
    } else {
        format!("полностью до главы №{cutoff} включительно")
    };
    let percent = saved.preview_percent();
    let next = if saved == requested {
        "<p>Ваш вариант уже сохранён. Повторять действие не нужно.</p>".to_owned()
    } else {
        let draft = ManagedGuestReading {
            policy: requested,
            revision: current.revision,
        };
        let form = editor(id, draft, csrf, pilot, true);
        format!(r#"<h2>Ваш вариант</h2>{form}"#)
    };
    format!(
        r#"<section class="me-page author-workspace author-editor"><div class="container account-layout">
{navigation}<div class="account-main">
<h1 class="ui-page-header__title">Параметры гостевого чтения изменились</h1>
<p role="alert">Эта вкладка устарела. Сохранённые настройки не изменены.</p>
<section class="book-section-card" id="guest-reading-current"><h2>Сейчас сохранено</h2>
<p>Режим — {mode}. Параметры предпросмотра — {limit}, далее фрагмент {percent}%.</p>
<a href="/me/books/{id}/settings#book-guest-reading-panel">Вернуться к сохранённым настройкам</a></section>
{next}</div></div></section>"#,
        navigation = pages::account_navigation(&format!("/me/books/{id}/settings"), csrf),
    )
}

async fn save(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    pilot: Option<axum::Extension<GuestReadingPilot>>,
    Form(form): Form<GuestForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let Ok(requested) = book_registration_http::guest_policy(
        Some(&form.guest_read_mode),
        Some(&form.guest_open_through_chapter_no),
        Some(&form.guest_preview_percent),
    ) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let pilot = pilot_enabled(&state, pilot, id);
    let result = if pilot {
        state
            .authoring
            .replace_guest_reading(&digest, id, form.expected_revision, requested)
            .await
    } else {
        state
            .authoring
            .prepare_guest_reading(actor, &digest, id, form.expected_revision, requested)
            .await
    };
    match result {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings#bp-access")),
            &[],
        ),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Forbidden) => deny(StatusCode::FORBIDDEN),
        Err(AuthorError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Conflict) => {
            // Recheck the live session and ownership after the failed write.
            let latest = if pilot {
                state.authoring.manageable_guest_reading(&digest, id).await
            } else {
                state
                    .authoring
                    .preparable_guest_reading(actor, &digest, id)
                    .await
            };
            let current = match latest {
                Ok(Some(policy)) => policy,
                Ok(None) => return deny(StatusCode::NOT_FOUND),
                Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
            };
            let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
            let html = comparison(id, current, requested, &csrf, pilot);
            let page = pages::private_account_layout(
                "Параметры гостевого чтения",
                "Сравнение настроек книги.",
                &html,
            );
            private_response((StatusCode::CONFLICT, page), &cookies)
        }
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_form(
        id: i64,
        current: ManagedGuestReading,
        csrf: &str,
        pilot_enabled: bool,
    ) -> String {
        editor(id, current, csrf, pilot_enabled, false)
    }

    #[test]
    fn editor_shares_fields_preserves_prepared_values_and_never_grants_indexing() {
        let current = ManagedGuestReading {
            policy: GuestReadingPolicy::from_db("open", 17, 30).unwrap(),
            revision: 3,
        };
        let html = render_form(42, current, "<csrf>", false);
        assert!(html.contains("name=\"expected_revision\" value=\"3\""));
        assert!(html.contains("name=\"csrf_token\" value=\"&lt;csrf&gt;\""));
        assert!(html.contains("step=\"1\" value=\"17\""));
        assert!(html.contains("value=\"30\" selected"));
        assert!(html.contains("value=\"login_preview\" disabled"));
        assert!(!html.contains("seo_index_owner"));
        assert!(!html.contains("seo_enabled"));
        assert!(html.contains(r#"data-guest-preview><summary>Параметры предпросмотра"#));
        assert!(!html.contains("системной приёмки"));
        assert!(!html.contains("<legend>Доступ к бесплатным главам</legend>"));
    }

    #[test]
    fn stale_pilot_variant_requires_review_and_keeps_the_typed_values() {
        let current = ManagedGuestReading {
            policy: GuestReadingPolicy::from_db("open", 0, 20).unwrap(),
            revision: 7,
        };
        let proposed = GuestReadingPolicy::from_db("login_preview", 10, 50).unwrap();
        let html = comparison(42, current, proposed, "<csrf>", true);
        assert!(html.contains("открытое чтение"));
        assert!(html.contains(r#"value="login_preview" selected"#));
        assert!(html.contains(r#"step="1" value="10""#));
        assert!(html.contains(r#"value="50" selected"#));
        assert!(html.contains(r#"name="expected_revision" value="7""#));
        assert!(html.contains(r#"type="checkbox" required"#));
        assert!(html.contains("data-guest-preview open"));
        assert!(!html.contains("<csrf>"));
    }

    #[test]
    fn admitted_editor_preserves_restricted_selection_and_can_return_to_open() {
        let current = ManagedGuestReading {
            policy: GuestReadingPolicy::from_db("login_preview", 10, 20).unwrap(),
            revision: 7,
        };
        let html = render_form(42, current, "csrf", true);
        assert!(html.contains("value=\"login_preview\" selected"));
        assert!(html.contains("value=\"open\">"));
        assert!(!html.contains("value=\"login_preview\" disabled"));
        assert!(html.contains("name=\"expected_revision\" value=\"7\""));
        assert!(!html.contains("name=\"seo_index_owner\""));
    }
}
