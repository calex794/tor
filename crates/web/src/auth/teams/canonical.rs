//! TEAM-02B / TEAM-04A: canonical public Team entry and member preview.
use super::{applications, members as membership, page, picker, team_error, TeamState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{OriginalUri, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
};
use serde::Deserialize;
use std::collections::HashSet;
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::{
    cover_slots::PgCoverSlots,
    translation_team_media::PgTeamMedia,
    translation_team_publication::{PgTeamPublication, TeamBookSort, TeamStorefrontQuery},
    translation_teams::{PgTranslationTeams, TeamError},
};

mod artwork;
mod presentation;
use artwork::Artwork;
use presentation::{BookMode, StorefrontTab, ViewOptions};

const PAGE_SIZE: i64 = 24;

#[derive(Default, Deserialize)]
pub(super) struct StorefrontQuery {
    search: Option<String>,
    sort: Option<String>,
    page: Option<i64>,
    tab: Option<String>,
    view: Option<String>,
    after: Option<i64>,
    pick: Option<bool>,
    pick_search: Option<String>,
    pick_before: Option<i64>,
    applications_before: Option<i64>,
}

async fn viewer(s: &TeamState, headers: &HeaderMap) -> Result<Option<i64>, StatusCode> {
    let Some(token) = s.cookies.session_token(headers) else {
        return Ok(None);
    };
    s.accounts
        .active_session_user(&session_token_digest(&token))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

pub(super) async fn show(
    State(s): State<TeamState>,
    Path(slug): Path<String>,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<StorefrontQuery>,
    headers: HeaderMap,
) -> Response {
    let actor = match viewer(&s, &headers).await {
        Ok(actor) => actor,
        Err(status) => return private_response(status, &[]),
    };
    let address = match PgTranslationTeams::new(s.accounts.pool().clone())
        .resolve_visible_slug(actor, &slug)
        .await
    {
        Ok(address) => address,
        Err(error) => return team_error(error),
    };
    if query.pick.unwrap_or(false) && !address.can_manage {
        return team_error(TeamError::Missing);
    }
    let tab = match query.tab.as_deref().unwrap_or("books") {
        "books" => StorefrontTab::Books,
        "members" => StorefrontTab::Members,
        _ => return team_error(TeamError::Invalid),
    };
    let mode = match query.view.as_deref().unwrap_or("auto") {
        "auto" => BookMode::Auto,
        "grid" => BookMode::Grid,
        "covers" => BookMode::Covers,
        "list" => BookMode::List,
        _ => return team_error(TeamError::Invalid),
    };
    let after = query.after.unwrap_or(0);
    if after < 0 || query.applications_before.is_some_and(|id| id <= 0) {
        return team_error(TeamError::Invalid);
    }
    let current_page = query.page.unwrap_or(1);
    let search = query.search.as_deref().unwrap_or("");
    let sort = match query.sort.as_deref().unwrap_or("recent") {
        "recent" => TeamBookSort::Recent,
        "likes" => TeamBookSort::Likes,
        "title" => TeamBookSort::Title,
        _ => return team_error(TeamError::Invalid),
    };
    let Some(offset) = current_page
        .checked_sub(1)
        .filter(|value| *value >= 0)
        .and_then(|value| value.checked_mul(PAGE_SIZE))
    else {
        return team_error(TeamError::Invalid);
    };
    if search.chars().count() > 200 || search.chars().any(char::is_control) {
        return team_error(TeamError::Invalid);
    }
    // Access is checked before redirecting. All redirects are same-origin.
    if slug != address.canonical_slug {
        let mut destination = format!("/teams/{}", address.canonical_slug);
        if let Some(q) = uri.query() {
            destination.push('?');
            destination.push_str(q);
        }
        let Ok(location) = HeaderValue::from_str(&destination) else {
            return team_error(TeamError::Invalid);
        };
        let mut response = private_response(StatusCode::MOVED_PERMANENTLY, &[]);
        response.headers_mut().insert(header::LOCATION, location);
        return response;
    }

    let digest = s
        .cookies
        .session_token(&headers)
        .map(|token| session_token_digest(&token));
    let public = if address.published {
        match PgTeamPublication::new(s.accounts.pool().clone())
            .public_storefront(
                address.team_id,
                digest.as_ref(),
                TeamStorefrontQuery {
                    search,
                    sort,
                    offset: if tab == StorefrontTab::Books {
                        offset
                    } else {
                        0
                    },
                    limit: if tab == StorefrontTab::Books {
                        PAGE_SIZE
                    } else {
                        1
                    },
                },
            )
            .await
        {
            Ok(view) => Some(view),
            Err(error) => return team_error(error),
        }
    } else {
        None
    };
    let mut covers = HashSet::new();
    let mut members = Vec::new();
    if let Some(view) = &public {
        match tab {
            StorefrontTab::Books => {
                let ids: Vec<u64> = view
                    .books
                    .iter()
                    .filter_map(|book| u64::try_from(book.id).ok())
                    .collect();
                // Batch only the already authorized page. Restricted images
                // keep their placeholder; no private media keys are exposed.
                covers = PgCoverSlots::new(s.accounts.pool().clone())
                    .public_card_ids(&ids)
                    .await
                    .unwrap_or_default();
            }
            StorefrontTab::Members if !address.is_owner => {
                members = match PgTeamPublication::new(s.accounts.pool().clone())
                    .public_members(address.team_id, after, PAGE_SIZE + 1)
                    .await
                {
                    Ok(rows) => rows,
                    Err(error) => return team_error(error),
                };
            }
            StorefrontTab::Members => {}
        }
    }
    // Both native forms must share the same CSRF cookie on the first visit.
    let (csrf, cookies) = if (s.media_enabled && address.is_owner)
        || query.pick.unwrap_or(false)
        || (address.can_manage && tab == StorefrontTab::Members)
        || (actor.is_some() && address.published && !address.can_manage)
    {
        s.cookies.csrf_for_page(&headers)
    } else {
        (String::new(), Vec::new())
    };
    let artwork = if s.media_enabled && address.is_owner {
        let (Some(actor), Some(digest)) = (actor, digest.as_ref()) else {
            return private_response(StatusCode::UNAUTHORIZED, &[]);
        };
        let rows = match PgTeamMedia::new(s.accounts.pool().clone())
            .owner_summary(actor, digest, address.team_id)
            .await
        {
            Ok(rows) => rows,
            Err(error) => return team_error(error),
        };
        Artwork::owner(rows, csrf.clone())
    } else if s.media_enabled && address.published {
        let rows = PgTeamMedia::new(s.accounts.pool().clone())
            .public_current(address.team_id)
            .await
            .unwrap_or_default();
        Artwork::public(&rows)
    } else {
        Artwork::default()
    };
    let options = ViewOptions {
        tab,
        mode,
        search,
        sort,
        current_page,
        after,
        page_size: PAGE_SIZE,
    };
    let recruitment = if address.published && !address.can_manage {
        match applications::offer(&s, actor.zip(digest.as_ref()), &address, &csrf).await {
            Ok(panel) => panel,
            Err(error) => return team_error(error),
        }
    } else {
        String::new()
    };
    let member_panel = if address.can_manage && tab == StorefrontTab::Members {
        let (Some(actor), Some(digest)) = (actor, digest.as_ref()) else {
            return team_error(TeamError::Missing);
        };
        let mut panel = match membership::panel(&s, actor, digest, &address, after, &csrf).await {
            Ok(panel) => panel,
            Err(error) => return team_error(error),
        };
        if address.is_owner {
            match applications::owner_panel(
                &s,
                actor,
                digest,
                &address,
                query.applications_before,
                &csrf,
            )
            .await
            {
                Ok(queue) => panel.push_str(&queue),
                Err(error) => return team_error(error),
            }
        }
        Some(panel)
    } else {
        None
    };
    let mut html = presentation::render(
        &address,
        public.as_ref(),
        &covers,
        &members,
        &artwork,
        presentation::TeamPanels {
            members: member_panel.as_deref(),
            recruitment: &recruitment,
        },
        options,
    );
    if query.pick.unwrap_or(false) {
        let (Some(actor), Some(digest)) = (actor, digest.as_ref()) else {
            return team_error(TeamError::Missing);
        };
        let dialog = match picker::load(
            &s,
            actor,
            digest,
            &address,
            query.pick_search.as_deref().unwrap_or(""),
            query.pick_before,
            &csrf,
        )
        .await
        {
            Ok(dialog) => dialog,
            Err(error) => return team_error(error),
        };
        html.push_str(&dialog);
    }
    let mut response = page(&address.name, &html, &cookies);
    // Only the successfully authorized picker needs the reviewed local UI
    // script to enhance its native open dialog. Keep other Team pages and
    // denied responses script-free; inline scripts and framing remain denied.
    if query.pick.unwrap_or(false) && response.status() == StatusCode::OK {
        response.headers_mut().insert(
            "content-security-policy",
            HeaderValue::from_static(
                "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
            ),
        );
    }
    response
}
