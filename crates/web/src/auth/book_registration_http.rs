//! Build the S019 author request; PostgreSQL writes stay in the audited HTTP entry.
use super::*;
use tor_books::repositories::{
    translation_team_invites::PgTeamInvites, translation_teams::PgTranslationTeams,
};
use tor_books::services::{
    authoring::{new_book_with_taxonomy, with_book_description, TaxonomyFields},
    book_registration::{
        source_identity, with_extra_source_links, with_registration_metadata, CreationSchedule,
        CreationSettings, RegistrationFields,
    },
};

/// Authenticated registration form with a feature-scoped script policy.
pub(super) async fn new_page(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login?next=/me/books/new"), &[]),
        Err(status) => return deny(status),
    };
    let pool = state.accounts.pool().clone();
    let mut teams: Vec<(i64, String)> = match PgTranslationTeams::new(pool.clone())
        .list_owned(actor)
        .await
    {
        Ok(owned) => owned.into_iter().map(|team| (team.id, team.name)).collect(),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let joined = match PgTeamInvites::new(pool).joined(actor).await {
        Ok(joined) => joined,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    for (id, name) in joined {
        if !teams.iter().any(|(existing, _)| *existing == id) {
            teams.push((id, name));
        }
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let command_key = generate_session_token();
    super::book_title_suggestions::registration_page(&csrf, &command_key, &teams, &cookies)
}

pub(super) fn request(
    actor: i64,
    form: &NewBookForm,
) -> Result<tor_books::services::authoring::NewBook, AuthorError> {
    let identity = source_identity(
        form.source_url.as_deref().unwrap_or(""),
        actor,
        &form.command_key,
    )?;
    let book = new_book_with_taxonomy(
        &identity,
        &form.target_language,
        &form.title,
        &form.command_key,
        form.author_name.as_deref().unwrap_or(""),
        form.genres.as_deref().unwrap_or(""),
        TaxonomyFields {
            tags: form.tags.as_deref().unwrap_or(""),
            fandoms: form.fandoms.as_deref().unwrap_or(""),
        },
    )?;
    let book = with_book_description(book, form.description.as_deref().unwrap_or(""))?;
    let book = with_registration_metadata(
        book,
        RegistrationFields {
            source_url: form.source_url.as_deref().unwrap_or(""),
            original_title: form.original_title.as_deref().unwrap_or(""),
            original_language: form.original_language.as_deref().unwrap_or(""),
            release_year: form.release_year.as_deref().unwrap_or(""),
            project_status: form.project_status.as_deref().unwrap_or(""),
            catalog_section: form.catalog_section.as_deref().unwrap_or(""),
            alt_titles: [
                form.alt_title_1.as_deref().unwrap_or(""),
                form.alt_title_2.as_deref().unwrap_or(""),
                form.alt_title_3.as_deref().unwrap_or(""),
            ],
        },
    )?;
    let mut book = with_extra_source_links(
        book,
        [
            form.extra_source_1.as_deref().unwrap_or(""),
            form.extra_source_2.as_deref().unwrap_or(""),
        ],
    )?;
    book.creation_settings = creation_settings(form)?;
    Ok(book)
}

fn creation_settings(form: &NewBookForm) -> Result<CreationSettings, AuthorError> {
    let team_id = match form.team_id.as_deref().unwrap_or("").trim() {
        "" => None,
        raw => Some(raw.parse::<i64>().map_err(|_| AuthorError::Invalid)?),
    };
    let enabled = match form.schedule_enabled.as_deref() {
        None => false,
        Some("on") => true,
        _ => return Err(AuthorError::Invalid),
    };
    let count = form.schedule_count.as_deref().unwrap_or("").trim();
    let days = form.schedule_days.as_deref().unwrap_or("").trim();
    let time = form.schedule_time.as_deref().unwrap_or("").trim();
    let schedule = if enabled || !count.is_empty() || !days.is_empty() || !time.is_empty() {
        let count = if count.is_empty() {
            1
        } else {
            count.parse::<usize>().map_err(|_| AuthorError::Invalid)?
        };
        if !(1..=100).contains(&count) {
            return Err(AuthorError::Invalid);
        }
        let interval_days = if days.is_empty() {
            1
        } else {
            days.parse::<i32>().map_err(|_| AuthorError::Invalid)?
        };
        let time = if time.is_empty() { "06:00" } else { time };
        if time.len() != 5 {
            return Err(AuthorError::Invalid);
        }
        Some(CreationSchedule {
            enabled,
            interval_days,
            publication_times: vec![time.to_owned(); count],
        })
    } else {
        None
    };
    let settings = CreationSettings { team_id, schedule };
    settings.validate()?;
    Ok(settings)
}
