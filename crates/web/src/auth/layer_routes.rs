//! S032: owner-only Layer management, no payment endpoint.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, author_pages, pages};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Router,
};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::cover_slots::PgCoverSlots,
    services::{
        authoring::AuthorError,
        owned_book_list::{
            OwnedBookListSpec, OwnedBooksPage, WorkspaceRoleFilter, MAX_OWNER_SNAPSHOT_IDS,
        },
    },
};

mod layer_books;
mod layer_cover_choice;
mod layer_create;
mod layer_offer_manage;
mod layer_paid_sales;
pub(super) mod owner_bulk_opening;
mod owner_bulk_plan;
pub(super) mod owner_bulk_schedule;
pub(super) mod owner_bulk_team;
mod owner_order_metrics;
pub(super) mod owner_snapshots;
use owner_snapshots::FrozenOrder;

pub(super) fn routes() -> Router<AuthState> {
    Router::new()
        .merge(layer_books::routes())
        .merge(layer_cover_choice::routes())
        .merge(layer_create::routes())
        .merge(layer_offer_manage::routes())
        .merge(layer_paid_sales::routes())
        .merge(owner_bulk_schedule::routes())
        .merge(owner_bulk_team::routes())
        .merge(owner_bulk_opening::routes())
}

pub(super) async fn selection_script() -> Response {
    (
        [
            ("content-type", "text/javascript; charset=utf-8"),
            ("cache-control", "public, max-age=300"),
            ("x-content-type-options", "nosniff"),
        ],
        include_str!("../../assets/owner-book-selection.js"),
    )
        .into_response()
}

#[derive(Deserialize, Default)]
pub(super) struct OwnerBooksQuery {
    q: Option<String>,
    status: Option<String>,
    translation: Option<String>,
    category: Option<String>,
    schedule: Option<String>,
    team: Option<String>,
    reserve: Option<String>,
    role: Option<String>,
    before: Option<i64>,
    sort: Option<String>,
    direction: Option<String>,
    page_size: Option<u16>,
    snapshot: Option<String>,
    page: Option<usize>,
    refresh: Option<u8>,
}

impl OwnerBooksQuery {
    fn has_new_filters(&self) -> bool {
        self.sort.is_some()
            || self.direction.is_some()
            || self.page_size.is_some()
            || self.translation.is_some()
            || self.category.is_some()
            || self.schedule.is_some()
            || self.team.is_some()
            || self.reserve.is_some()
            || self.role.is_some()
    }

    fn spec(&self) -> Option<OwnedBookListSpec> {
        OwnedBookListSpec::new(
            self.q.as_deref(),
            self.status.as_deref(),
            self.sort.as_deref(),
            self.direction.as_deref(),
            self.page_size,
        )?
        .with_metadata_filters(
            self.translation.as_deref(),
            self.category.as_deref(),
            self.schedule.as_deref(),
        )?
        .with_team_filter(self.team.as_deref())?
        .with_reserve_filter(self.reserve.as_deref())?
        .with_role_filter(self.role.as_deref())
    }
}

fn expired() -> Response {
    private_response(
        (
            StatusCode::CONFLICT,
            pages::layout(
                "Список изменился",
                "Обновите список книг.",
                r#"<section class="section"><div class="container"><h1>Список изменился или устарел</h1><p>Старый порядок не будет заменён незаметно. Обновление использует последние сохранённые фильтры, если они ещё доступны.</p><a class="ui-button" href="/me/books?refresh=1">Обновить последний список</a></div></section>"#,
            ),
        ),
        &[],
    )
}

fn too_large() -> Response {
    private_response(
        (
            StatusCode::CONFLICT,
            pages::layout(
                "Список слишком велик для снимка",
                "Уточните поиск или откройте список по курсору.",
                r#"<section class="section"><div class="container"><h1>Список слишком велик для фиксированного порядка</h1><p>Уточните поиск. Для полного списка доступна прежняя постраничная выдача без фиксации порядка.</p><a class="ui-button" href="/me/books?before=9223372036854775807">Открыть все книги</a></div></section>"#,
            ),
        ),
        &[],
    )
}

fn error(err: AuthorError) -> Response {
    match err {
        AuthorError::Invalid => deny(StatusCode::BAD_REQUEST),
        _ => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

pub(super) async fn author_books(
    State(state): State<AuthState>,
    Query(query): Query<OwnerBooksQuery>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    // Preserve already issued cursor URLs, never reinterpret their ordering.
    if query.before.is_some() {
        if query.has_new_filters()
            || query.snapshot.is_some()
            || query.page.is_some()
            || query.refresh.is_some()
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        return match state
            .authoring
            .list_owned_books_page(
                actor,
                query.q.as_deref(),
                query.status.as_deref(),
                query.before,
            )
            .await
        {
            Ok(page) => author_index(&state, actor, &page, &headers, None).await,
            Err(err) => error(err),
        };
    }
    let Some(session) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&session);
    let remembered = if query.snapshot.is_none()
        && query.page.is_none()
        && query.q.is_none()
        && query.status.is_none()
        && !query.has_new_filters()
    {
        state
            .owner_snapshots
            .remembered(actor, &digest, Instant::now())
    } else {
        None
    };
    let mut page = query.page.unwrap_or(1);
    let order = if let Some(token) = query.snapshot.as_deref() {
        if query.q.is_some()
            || query.status.is_some()
            || query.has_new_filters()
            || query.refresh.is_some()
            || token.len() != 43
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        match state
            .owner_snapshots
            .find(actor, &digest, Some(token), None, Instant::now())
        {
            Ok(Some(order)) => order,
            Ok(None) => return expired(),
            Err(err) => return error(err),
        }
    } else if query.refresh.is_none()
        && let Some(saved) = remembered.as_ref()
    {
        page = saved.page;
        match state
            .owner_snapshots
            .find(actor, &digest, Some(&saved.token), None, Instant::now())
        {
            Ok(Some(order)) => order,
            Ok(None) => return expired(),
            Err(err) => return error(err),
        }
    } else {
        if query.page.is_some() || query.refresh.is_some_and(|value| value != 1) {
            return deny(StatusCode::BAD_REQUEST);
        }
        let Some(spec) = remembered.map(|saved| saved.spec).or_else(|| query.spec()) else {
            return deny(StatusCode::BAD_REQUEST);
        };
        let refresh = query.refresh == Some(1);
        let previous = if refresh {
            None
        } else {
            match state
                .owner_snapshots
                .find(actor, &digest, None, Some(&spec), Instant::now())
            {
                Ok(order) => order,
                Err(err) => return error(err),
            }
        };
        let order = match previous {
            Some(order) => order,
            None => {
                let mut candidate_spec = spec.clone();
                if spec.sort.is_metric() {
                    candidate_spec.sort =
                        tor_books::services::owned_book_list::OwnedBookSort::Registered;
                }
                let mut ids = match state
                    .authoring
                    .list_workspace_book_order(actor, &candidate_spec, spec.role)
                    .await
                {
                    Ok(ids) => ids,
                    Err(err) => return error(err),
                };
                if ids.len() > MAX_OWNER_SNAPSHOT_IDS {
                    return too_large();
                }
                if let Err(err) = owner_order_metrics::apply(&state, actor, &spec, &mut ids).await {
                    return error(err);
                }
                let bulk_ids = match state.authoring.workspace_bulk_ids(actor, &ids).await {
                    Ok(ids) => ids,
                    Err(err) => return error(err),
                };
                match state.owner_snapshots.insert(
                    actor,
                    digest,
                    spec,
                    (ids, bulk_ids),
                    Instant::now(),
                    refresh,
                ) {
                    Ok(order) => order,
                    Err(err) => return error(err),
                }
            }
        };
        if refresh {
            return private_response(
                Redirect::to(&format!("/me/books?snapshot={}&page=1", order.token)),
                &[],
            );
        }
        order
    };
    let remembered_order = order.clone();
    let response = render_order(&state, actor, &headers, order, page).await;
    if response.status().is_success() {
        state
            .owner_snapshots
            .remember(actor, digest, &remembered_order, page, Instant::now());
    }
    response
}

async fn render_order(
    state: &AuthState,
    actor: i64,
    headers: &HeaderMap,
    order: FrozenOrder,
    page: usize,
) -> Response {
    let size = usize::from(order.spec.page_size);
    let total = order.ids.len();
    let pages = total.div_ceil(size).max(1);
    if page == 0 || page > pages {
        return deny(StatusCode::BAD_REQUEST);
    }
    let offset = (page - 1) * size;
    let books = match state
        .authoring
        .hydrate_workspace_book_order(actor, &order.ids, offset, size, order.spec.role)
        .await
    {
        Ok(Some(books)) => books,
        Ok(None) => return expired(),
        Err(err) => return error(err),
    };
    // A changed owner subset invalidates the selection token even if the
    // actor still has another role in the same project.
    match state.authoring.workspace_bulk_ids(actor, &order.ids).await {
        Ok(ids) if ids.as_slice() == order.bulk_ids.as_ref() => {}
        Ok(_) => return expired(),
        Err(err) => return error(err),
    }
    let roles: HashMap<_, _> = books.iter().map(|row| (row.book.id, row.role)).collect();
    let bulk_ids: HashSet<_> = order.bulk_ids.iter().copied().collect();
    let list = OwnedBooksPage {
        books: books.into_iter().map(|row| row.book).collect(),
        search: order.spec.search.clone(),
        filter: order.spec.filter.clone(),
        before: None,
        next: None,
    };
    let teams = state.authoring.workspace_book_filter_teams(actor).await;
    let navigation = author_pages::OwnedBookNavigation {
        teams: teams.as_deref().ok(),
        roles: &roles,
        bulk_ids: &bulk_ids,
        token: &order.token,
        spec: &order.spec,
        page,
        total,
    };
    author_index(state, actor, &list, headers, Some(&navigation)).await
}

pub(super) async fn author_index(
    state: &AuthState,
    actor: i64,
    page: &OwnedBooksPage,
    headers: &HeaderMap,
    navigation: Option<&author_pages::OwnedBookNavigation<'_>>,
) -> Response {
    let books = &page.books;
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let cover_repo = PgCoverSlots::new(state.accounts.pool().clone());
    let owner_ids: Vec<_> = books
        .iter()
        .filter(|book| navigation.is_none_or(|nav| nav.is_owner(book.id)))
        .filter_map(|book| u64::try_from(book.id).ok())
        .collect();
    let participant_ids: Vec<_> = books
        .iter()
        .filter(|book| navigation.is_some_and(|nav| !nav.is_owner(book.id)))
        .filter_map(|book| u64::try_from(book.id).ok())
        .collect();
    let (own_covers, public_covers) = tokio::join!(
        async {
            if state.cover_upload_enabled && !owner_ids.is_empty() {
                cover_repo
                    .owner_cover_ids(actor, &owner_ids)
                    .await
                    .unwrap_or_default()
            } else {
                HashSet::new()
            }
        },
        cover_repo.public_card_ids(&participant_ids),
    );
    let mut covers = own_covers;
    covers.extend(public_covers.unwrap_or_default());
    let ids: Vec<_> = books.iter().map(|book| book.id).collect();
    let reader =
        tor_reading::repositories::book_stats::PgBookStats::new(state.accounts.pool().clone());
    let finance = tor_commerce::repositories::creator_finance::PgCreatorFinance::new(
        state.accounts.pool().clone(),
    );
    let (facts, reading, income, total_owned) = if navigation.is_some() {
        tokio::join!(
            state.authoring.workspace_book_card_facts(actor, &ids),
            reader.workspace_card_summaries(actor, &ids),
            finance.workspace_card_income(actor, &ids),
            state
                .authoring
                .count_workspace_books(actor, WorkspaceRoleFilter::All),
        )
    } else {
        tokio::join!(
            state.authoring.owned_book_card_facts(actor, &ids),
            reader.owner_card_summaries(actor, &ids),
            finance.owner_card_income(actor, &ids),
            state.authoring.count_owned_books(actor),
        )
    };
    let metrics = author_pages::OwnerCardMetrics {
        facts: facts.unwrap_or_default(),
        reading: reading.unwrap_or_default(),
        income: income.unwrap_or_default(),
    };
    let html = author_pages::index_with_card_facts(
        page,
        &covers,
        &csrf,
        state.cover_upload_enabled,
        navigation,
        &metrics,
        total_owned.ok(),
    );
    let mut response = private_response(html, &cookies);
    if navigation.is_some() {
        response.headers_mut().insert(
            "content-security-policy",
            axum::http::HeaderValue::from_static(
                "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
            ),
        );
    }
    response
}
