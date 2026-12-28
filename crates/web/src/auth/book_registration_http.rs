//! Build the S019 author request; PostgreSQL writes stay in the audited HTTP entry.
use super::*;
use tor_books::repositories::{
    postgres::PaidOpeningWrite, translation_team_invites::PgTeamInvites,
    translation_teams::PgTranslationTeams,
};
use tor_books::services::{
    authoring::{new_book_with_taxonomy, with_book_description, TaxonomyFields},
    book_registration::{
        parse_related_book_ids, source_identity, with_extra_source_links,
        with_registration_metadata, CreationSchedule, CreationSettings, ProjectDetails,
        RegistrationFields,
    },
};
use tor_contracts::guest_reading::GuestReadingPolicy;

/// Authenticated registration form with a feature-scoped script policy.
pub(super) async fn new_page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    guest: Option<axum::Extension<crate::guest_reading_pilot::GuestReadingPilot>>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login?next=/me/books/new"), &[]),
        Err(status) => return deny(status),
    };
    match state.accounts.book_creation_allowed(actor).await {
        Ok(true) => {}
        Ok(false) => return deny(StatusCode::FORBIDDEN),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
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
    let price = match state.authoring.author_chapter_price_default(actor).await {
        Ok(price) => price,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let template = match state
        .authoring
        .author_delayed_publication_template(actor)
        .await
    {
        Ok(template) => template,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let volume = if state.checkout.batch_volume_discount_enabled() {
        match state.authoring.author_volume_discount(actor).await {
            Ok(policy) => Some(policy.percent),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        None
    };
    let opening = match state.authoring.author_paid_opening_form(actor).await {
        Ok(value) => value,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let command_key = generate_session_token();
    super::book_title_suggestions::registration_page(
        &csrf,
        &command_key,
        &teams,
        &cookies,
        price.price_minor,
        volume,
        (
            template.as_ref(),
            opening,
            state.free_content.is_some() && guest.is_some_and(|scope| scope.0.allows_creation()),
        ),
    )
}

pub(super) async fn create_book(
    State(state): State<AuthState>,
    headers: HeaderMap,
    guest: Option<axum::Extension<crate::guest_reading_pilot::GuestReadingPilot>>,
    Form(form): Form<NewBookForm>,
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
    match state.accounts.book_creation_allowed(actor).await {
        Ok(true) => {}
        Ok(false) => return deny(StatusCode::FORBIDDEN),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let Ok(request) = request(actor, &form) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    if request.creation_settings.guest_reading.mode() != "open"
        && !(state.free_content.is_some() && guest.is_some_and(|scope| scope.0.allows_creation()))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let created = submit(&state, &headers, actor, &form, &request).await;
    match created {
        Ok(id) => private_response(Redirect::to(&format!("/me/books/{id}")), &[]),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Forbidden) => deny(StatusCode::FORBIDDEN),
        Err(AuthorError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Conflict) => {
            private_response((StatusCode::CONFLICT, author_pages::create_conflict()), &[])
        }
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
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

pub(super) async fn submit(
    state: &AuthState,
    headers: &HeaderMap,
    actor: i64,
    form: &NewBookForm,
    book: &tor_books::services::authoring::NewBook,
) -> Result<i64, AuthorError> {
    let template = form
        .schedule_template_revision
        .as_deref()
        .map(str::parse::<i64>)
        .transpose()
        .map_err(|_| AuthorError::Invalid)?;
    let volume = volume_override(
        state.checkout.batch_volume_discount_enabled(),
        form.batch_discount_override_percent.as_deref(),
    )?;
    let opening = super::author_opening_settings::creation_selection(form)?;
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(AuthorError::Forbidden)?;
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let use_schedule = form.schedule_enabled.as_deref() == Some("on");
    if opening != PaidOpeningWrite::Off {
        return state
            .authoring
            .create_owned_book_with_opening_settings(
                actor,
                &digest,
                book,
                template.map(|revision| (revision, use_schedule)),
                volume,
                opening,
            )
            .await;
    }
    if let Some(percent) = volume {
        return state
            .authoring
            .create_owned_book_with_volume_discount(
                actor,
                &digest,
                book,
                template.map(|revision| (revision, use_schedule)),
                percent,
            )
            .await;
    }
    match template {
        Some(revision) => {
            state
                .authoring
                .create_owned_book_with_schedule_template(
                    actor,
                    &digest,
                    book,
                    revision,
                    use_schedule,
                )
                .await
        }
        None => {
            state
                .authoring
                .create_owned_book_with_session(actor, &digest, book)
                .await
        }
    }
}

fn volume_override(enabled: bool, value: Option<&str>) -> Result<Option<i16>, AuthorError> {
    match (enabled, value) {
        (_, None) | (true, Some("")) => Ok(None),
        (true, Some(raw)) if raw.len() <= 2 && raw.bytes().all(|byte| byte.is_ascii_digit()) => {
            raw.parse().map(Some).map_err(|_| AuthorError::Invalid)
        }
        _ => Err(AuthorError::Invalid),
    }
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
    let has_manual_values = !count.is_empty() || !days.is_empty() || !time.is_empty();
    let schedule = if form.schedule_template_revision.is_some() {
        if has_manual_values {
            return Err(AuthorError::Invalid);
        }
        None
    } else if enabled || has_manual_values {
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
    let guest_reading = creation_guest_policy(
        form.guest_read_mode.as_deref(),
        form.guest_open_through_chapter_no.as_deref(),
        form.guest_preview_percent.as_deref(),
    )?;
    let settings = CreationSettings {
        team_id,
        schedule,
        guest_reading,
        related_book_ids: parse_related_book_ids(form.related_book_ids.as_deref().unwrap_or(""))?,
        chapter_price_override_minor: crate::pc_amount::optional_override(
            form.chapter_price_override_minor.as_deref(),
            form.chapter_price_override_pc.as_deref(),
        )?,
        project: ProjectDetails::parse(
            form.project_vk_url.as_deref().unwrap_or(""),
            form.project_telegram_url.as_deref().unwrap_or(""),
            form.project_comment.as_deref().unwrap_or(""),
        )?,
    };
    settings.validate()?;
    Ok(settings)
}

// A cleared, optional field on a new open book uses the legacy default.
// An edit must provide a value so it cannot silently reset an existing policy.
fn creation_guest_policy(
    mode: Option<&str>,
    open_through: Option<&str>,
    percent: Option<&str>,
) -> Result<GuestReadingPolicy, AuthorError> {
    let count = match (mode, open_through) {
        (None | Some("open"), Some("")) => None,
        _ => open_through,
    };
    guest_policy(mode, count, percent)
}

pub(super) fn guest_policy(
    mode: Option<&str>,
    open_through: Option<&str>,
    percent: Option<&str>,
) -> Result<GuestReadingPolicy, AuthorError> {
    let open_through = open_through
        .unwrap_or("0")
        .parse::<i32>()
        .map_err(|_| AuthorError::Invalid)?;
    let percent = percent
        .unwrap_or("20")
        .parse::<i16>()
        .map_err(|_| AuthorError::Invalid)?;
    GuestReadingPolicy::from_db(mode.unwrap_or("open"), open_through, percent)
        .map_err(|_| AuthorError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_policy_uses_the_existing_contract_and_legacy_defaults() {
        assert_eq!(
            guest_policy(None, None, None),
            Ok(GuestReadingPolicy::default())
        );
        assert_eq!(
            creation_guest_policy(Some("open"), Some(""), Some("20")),
            Ok(GuestReadingPolicy::default())
        );
        assert!(creation_guest_policy(Some("login_preview"), Some(""), None).is_err());
        assert!(guest_policy(Some("open"), Some(""), None).is_err());
        let configured = guest_policy(Some("login_preview"), Some("10"), Some("30")).unwrap();
        assert_eq!(configured.mode(), "login_preview");
        assert_eq!(configured.open_through(), 10);
        assert_eq!(configured.preview_percent(), 30);
        for (mode, count, percent) in [
            ("unknown", "0", "20"),
            ("open", "-1", "20"),
            ("open", "2147483648", "20"),
            ("open", "10", "15"),
        ] {
            assert_eq!(
                guest_policy(Some(mode), Some(count), Some(percent)),
                Err(AuthorError::Invalid)
            );
        }
    }
}
