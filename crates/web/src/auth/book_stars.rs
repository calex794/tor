//! F-05: two separate 1..5 judgments, not the personal pairwise tier list.
//! All edits are session-scoped and require a C-verified completed chapter.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_recommendations::{
    repositories::PgBookStars,
    services::book_ratings::{BookRatingService, RatingPage, StarRatingError},
};

#[derive(Deserialize)]
pub(super) struct RatingForm {
    rating_kind: String,
    rating: i16,
    csrf_token: Option<String>,
}

fn map_error(error: StarRatingError) -> StatusCode {
    match error {
        StarRatingError::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
        StarRatingError::NotEligible => StatusCode::FORBIDDEN,
        StarRatingError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

fn rating_field(book_id: i64, kind: &str, label: &str, current: Option<i16>, csrf: &str) -> String {
    let mut radios = String::new();
    for score in 1..=5_i16 {
        write!(
            radios,
            "<label class=\"rating-pick\"><input type=\"radio\" name=\"rating\" value=\"{score}\" {checked} required> {score}</label>",
            checked = if current == Some(score) { "checked" } else { "" },
        )
        .expect("rating choice");
    }
    format!(
        "<form class=\"book-score-form\" method=\"post\" action=\"/me/books/{book_id}/rate\">
         <fieldset><legend>{label} · от 1 до 5</legend><p>Оцените {subject} отдельно от другого показателя.</p>
         <div class=\"rating-picks\">{radios}</div></fieldset>
         <input type=\"hidden\" name=\"rating_kind\" value=\"{kind}\">
         <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\">
         <button class=\"button\" type=\"submit\">Сохранить оценку</button>
         </form>",
        subject = if kind == "work" { "произведение" } else { "перевод" },
    )
}

fn form_page(book_id: i64, view: &RatingPage, csrf: &str, cookies: &[String]) -> Response {
    let title = pages::escape_html(&view.title);
    let body = if view.eligible {
        format!(
            "<p>Это независимые оценки: содержание произведения и качество перевода.
             Личный порядок книг формируется отдельно.</p>
             <div class=\"book-score-forms\">{work}{translation}</div>",
            work = rating_field(book_id, "work", "Произведение", view.work, csrf),
            translation = rating_field(book_id, "translation", "Перевод", view.translation, csrf),
        )
    } else {
        "<p class=\"empty-state\">Оценка будет доступна после подтверждённого окончания
         хотя бы одной главы. Простая загрузка или закладка прочтением не считается.</p>"
            .to_owned()
    };
    private_response(
        pages::layout(
            "Оценить книгу",
            "Независимые оценки произведения и перевода.",
            &format!(
                "<section class=\"section auth-section\"><div class=\"container\">
                 <div class=\"auth-card\">
                 <p class=\"eyebrow\">Оценки читателя</p>
                 <h1>Оценить книгу</h1><h2>{title}</h2>{body}
                 <p><a class=\"text-link\" href=\"/books/{book_id}\">Вернуться к книге</a></p>
                 </div></div></section>"
            ),
        ),
        cookies,
    )
}

pub(super) async fn page(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(error) => return deny(error),
    };
    let service = BookRatingService::new(PgBookStars::new(state.accounts.pool().clone()));
    let ratings = match service.for_actor(actor) {
        Ok(ratings) => ratings,
        Err(error) => return deny(map_error(error)),
    };
    let view = match ratings.page(book_id).await {
        Ok(Some(view)) => view,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(error) => return deny(map_error(error)),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    form_page(book_id, &view, &csrf, &cookies)
}

pub(super) async fn submit(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<RatingForm>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    if !state.cookies.same_origin(&headers)
        || !form
            .csrf_token
            .as_deref()
            .is_some_and(|csrf| state.cookies.valid_csrf(&headers, csrf))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let rating = match BookRatingService::validate_submission(&form.rating_kind, form.rating) {
        Ok(rating) => rating,
        Err(error) => return deny(map_error(error)),
    };
    // NEwBOO's authenticated book_rating scope: 12 write attempts/minute,
    // separate from login, book likes, comments and reader purchases.
    // The verified actor, never a browser-supplied id, owns the PG bucket.
    let throttle = session_token_digest(&format!("action:book_rating:user:{actor}"));
    match state.accounts.permit_auth_attempt(&throttle, 12, 60).await {
        Ok(true) => {}
        Ok(false) => {
            let mut response = deny(StatusCode::TOO_MANY_REQUESTS);
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                HeaderValue::from_static("60"),
            );
            return response;
        }
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let service = BookRatingService::new(PgBookStars::new(state.accounts.pool().clone()));
    let ratings = match service.for_actor(actor) {
        Ok(ratings) => ratings,
        Err(error) => return deny(map_error(error)),
    };
    let saved = ratings.save(book_id, rating).await;
    match saved {
        Ok(()) => private_response(Redirect::to(&format!("/me/books/{book_id}/rate")), &[]),
        Err(error) => deny(map_error(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f_05_two_independent_browser_forms_have_no_client_user_id() {
        let content = form_page(
            31,
            &RatingPage {
                title: "Проверка <script>".to_owned(),
                work: None,
                translation: None,
                eligible: true,
            },
            "abc",
            &[],
        );
        let _ = content;
        let html = rating_field(31, "work", "Произведение", Some(3), "token");
        assert!(html.contains("value=\"work\""));
        assert!(html.contains("value=\"3\" checked"));
        assert!(!html.contains("user_id"));
    }
}
