//! TOR F-02 catalogue HTTP projection, kept separate from routing shell.
use super::{auth_cookies, cover_http, pages, public_cards, public_reader_http, AppState};
use axum::{
    extract::{OriginalUri, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use tor_books::services::DEFAULT_PAGE_SIZE;
use tor_search::domain::seo_urls::CatalogTopic;
use tor_search::domain::{
    catalog_age::CatalogAge,
    catalog_extra::{CatalogExtra, CatalogExtraInput},
};
use tor_search::services::catalog_taxonomy::CatalogTaxonomyView;

#[derive(Default, Deserialize)]
pub(super) struct CatalogQuery {
    q: Option<String>,
    language: Option<String>,
    genre: Option<String>,
    tag: Option<String>,
    fandom: Option<String>,
    after: Option<String>,
    before: Option<String>,
    page: Option<u32>,
    sort: Option<String>,
    view: Option<String>,
    age: Option<String>,
    original_language: Option<String>,
    project_status: Option<String>,
    include_genres: Option<String>,
    include_tags: Option<String>,
    include_fandoms: Option<String>,
    exclude_genres: Option<String>,
    exclude_tags: Option<String>,
    min_chapters: Option<String>,
    max_chapters: Option<String>,
    price: Option<String>,
    translator: Option<String>,
    exclude_fandoms: Option<String>,
    library: Option<String>,
    price_min: Option<String>,
    price_max: Option<String>,
}
impl CatalogQuery {
    fn topic(&self, path_and_query: &str) -> Option<CatalogTopic> {
        CatalogTopic::from_facets(
            self.genre.as_deref(),
            self.tag.as_deref(),
            self.fandom.as_deref(),
        )
        .filter(|topic| topic.matches_path(path_and_query))
    }
}

/// Guard page-number presentation from impossible navigation states.
fn requested_page(query: &CatalogQuery) -> Result<u32, StatusCode> {
    // Compatibility: old /catalog?after=... URLs were always the next page.
    let page = query
        .page
        .unwrap_or_else(|| if query.after.is_some() { 2 } else { 1 });
    if (query.after.is_some() && query.before.is_some())
        || page == 0
        || page > 1_000_000
        || (query.after.is_some() && page < 2)
        || (query.before.is_some() && query.page.is_none())
        || (page > 1 && query.after.is_none() && query.before.is_none())
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(page)
}

pub(super) async fn catalog(
    State(state): State<AppState>,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<CatalogQuery>,
    headers: HeaderMap,
    issuer: Option<axum::Extension<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>>,
) -> Result<Response, StatusCode> {
    if let Some(search) = state.search.as_ref() {
        // Tokens are obtained from the signed session cookie, never from
        // a query parameter. The repository rechecks the live session and
        // Book age on every SQL statement that emits metadata.
        let digest = public_reader_http::reader_session_digest(&state, &headers);
        let search = search.with_session_digest(digest);
        // Always page the real PG catalog, even without a text filter.
        // Demo mode remains a separate legacy-compatible path.
        let sort = query.sort.as_deref().unwrap_or("oldest");
        let view = match query.view.as_deref() {
            None | Some("") => None,
            Some(value @ ("grid" | "list" | "covers")) => Some(value),
            Some(_) => return Err(StatusCode::BAD_REQUEST),
        };
        let age = CatalogAge::parse(query.age.as_deref()).map_err(|_| StatusCode::BAD_REQUEST)?;
        let age_access = search
            .catalog_age_access()
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if age.is_some_and(|age| !age_access.allows(age)) {
            return Err(StatusCode::FORBIDDEN);
        }
        let pc = |v: Option<&str>| {
            v.filter(|raw| !raw.trim().is_empty())
                .map(crate::pc_amount::parse_pc)
                .transpose()
                .map_err(|_| StatusCode::BAD_REQUEST)
        };
        let extra = CatalogExtra::parse(CatalogExtraInput {
            library: query.library.as_deref(),
            exclude_fandoms: query.exclude_fandoms.as_deref(),
            price_min: pc(query.price_min.as_deref())?,
            price_max: pc(query.price_max.as_deref())?,
            original_language: query.original_language.as_deref(),
            project_status: query.project_status.as_deref(),
            include_genres: query.include_genres.as_deref(),
            include_tags: query.include_tags.as_deref(),
            include_fandoms: query.include_fandoms.as_deref(),
            exclude_genres: query.exclude_genres.as_deref(),
            exclude_tags: query.exclude_tags.as_deref(),
            min_chapters: query.min_chapters.as_deref(),
            max_chapters: query.max_chapters.as_deref(),
            price: query.price.as_deref(),
            translator: query.translator.as_deref(),
        })
        .map_err(|_| StatusCode::BAD_REQUEST)?;
        if extra.library.is_some() && !age_access.authenticated {
            return Err(StatusCode::FORBIDDEN);
        }
        let search = search
            .with_catalog_age(age)
            .with_catalog_extra(&extra)
            .map_err(|_| StatusCode::BAD_REQUEST)?;
        let page_number = requested_page(&query)?;
        let facets = tor_search::repositories::CatalogFacets {
            term: query.q.as_deref().unwrap_or(""),
            language: query.language.as_deref(),
            genre: query.genre.as_deref(),
            tag: query.tag.as_deref(),
            fandom: query.fandom.as_deref(),
        };
        let page = search
            .browse_catalog_page(
                facets,
                query.after.as_deref(),
                query.before.as_deref(),
                DEFAULT_PAGE_SIZE,
                Some(sort),
            )
            .await
            .map_err(|error| match error {
                tor_search::SearchError::Invalid => StatusCode::BAD_REQUEST,
                tor_search::SearchError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            })?;
        // First page shows the exact count once. Cursor requests remain
        // cheap and do not perform a repeated full-filter count.
        let total = if page_number == 1 {
            search
                .count_catalog_for_display(facets)
                .await
                .map_err(|error| match error {
                    tor_search::SearchError::Invalid => StatusCode::BAD_REQUEST,
                    tor_search::SearchError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
                })?
        } else {
            None
        };
        // Optional explicit correction, only after an empty submitted search.
        // Never run this fuzzy branch on typing, cursor pages, or filtered results.
        let correction = if total == Some(0)
            && age.is_none()
            && extra.is_empty()
            && !facets.term.trim().is_empty()
            && [facets.language, facets.genre, facets.tag, facets.fandom]
                .into_iter()
                .flatten()
                .all(|value| value.trim().is_empty())
        {
            search.suggest_query_correction(facets.term).await
        } else {
            None
        };
        let options = if page_number == 1 {
            let taxonomy = search
                .taxonomy_options()
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            Some(CatalogTaxonomyView::new(
                taxonomy.genres,
                taxonomy.tags,
                taxonomy.fandoms,
            ))
        } else {
            None
        };
        let ids = page.items.iter().map(|item| item.id).collect::<Vec<_>>();
        let metadata = search
            .catalog_card_metadata(&ids)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let cards: Vec<_> = page
            .items
            .into_iter()
            .filter(|item| metadata.contains_key(&item.id))
            .map(|item| pages::PublicBookCard {
                id: item.id,
                title: item.title,
                language: item.language,
                author_name: if item.author_name.is_empty() {
                    None
                } else {
                    Some(item.author_name)
                },
                genres: item.genres,
            })
            .collect();
        let topic = uri
            .path_and_query()
            .and_then(|path| query.topic(path.as_str()))
            .filter(|_| !cards.is_empty());
        let published_books = cards
            .iter()
            .filter(|card| {
                metadata
                    .get(&card.id)
                    .is_some_and(|meta| meta.age == "basic" && meta.chapter_count > 0)
            })
            .count();
        let topic_origin = super::seo_http::catalog_topic_origin();
        let presentation = topic.as_ref().map(|topic| {
            pages::catalog_topic::CatalogTopicPresentation::new(
                topic,
                digest.is_none(),
                published_books,
                topic_origin.as_ref(),
            )
        });
        let covers = cover_http::cover_card_ids(state.covers.as_ref(), &cards).await?;
        let mut html = pages::catalog_search_observed_with_topic(
            &cards,
            pages::CatalogPageQuery {
                query: query.q.as_deref().unwrap_or(""),
                language: query.language.as_deref(),
                genre: query.genre.as_deref(),
                tag: query.tag.as_deref(),
                fandom: query.fandom.as_deref(),
                cursor: page.next_cursor.as_deref(),
                previous_cursor: page.previous_cursor.as_deref(),
                page_number,
                sort,
                total,
                options: options.as_ref(),
            },
            &covers,
            issuer.as_ref().map(|e| e.0.as_ref()),
            pages::CatalogDisplay {
                view,
                age,
                age_access,
                metadata: Some(&metadata),
                extra: Some(&extra),
            },
            presentation.as_ref(),
        );
        if state.team_directory_enabled {
            html.0 = html.0.replacen(
                r#"<div class="catalog-v5__layout">"#,
                r#"<nav class="team-directory__catalog-link" aria-label="Каталоги"><a class="ui-button ui-button--ghost" href="/teams">Команды переводчиков</a></nav><div class="catalog-v5__layout">"#,
                1,
            );
        }
        let correction_markup = correction
            .as_deref()
            .map(correction_link)
            .unwrap_or_default();
        html.0 = html
            .0
            .replacen("<!--SEARCH_CORRECTION-->", &correction_markup, 1);
        let ids = cards.iter().map(|card| card.id).collect::<Vec<_>>();
        let (html, origin) = cover_http::opt_in_cdn_html(state.covers.as_ref(), html, &ids).await?;
        let response = if digest.is_some() {
            // Personalized 18+/21+ metadata must never be cached for guests.
            auth_cookies::private_response(html, &[])
        } else {
            html.into_response()
        };
        return Ok(cover_http::cdn_image_csp(response, origin.as_deref()));
    }
    if query.q.is_some()
        || query.after.is_some()
        || query.before.is_some()
        || query.page.is_some()
        || query.language.is_some()
        || query.genre.is_some()
        || query.tag.is_some()
        || query.fandom.is_some()
        || query.sort.is_some()
        || query.view.is_some()
        || query.age.is_some()
        || query.original_language.is_some()
        || query.project_status.is_some()
        || query.include_genres.is_some()
        || query.include_tags.is_some()
        || query.include_fandoms.is_some()
        || query.exclude_genres.is_some()
        || query.exclude_tags.is_some()
        || query.min_chapters.is_some()
        || query.max_chapters.is_some()
        || query.price.is_some()
        || query.translator.is_some()
        || query.exclude_fandoms.is_some()
        || query.price_min.is_some()
        || query.price_max.is_some()
        || query.library.is_some()
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(
        pages::catalog(&public_cards(state.books.as_ref(), DEFAULT_PAGE_SIZE).await?)
            .into_response(),
    )
}

fn correction_link(term: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::new();
    for byte in term.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").expect("write query");
        }
    }
    format!(
        r#"<p class="catalog-search-correction">Возможно, вы искали: <a href="/catalog?q={encoded}&amp;sort=relevance">{}</a></p>"#,
        pages::escape_html(term)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_single_facet_can_select_topic_presentation() {
        let query = CatalogQuery {
            tag: Some("система".to_owned()),
            ..Default::default()
        };
        let path = "/catalog?tag=%D1%81%D0%B8%D1%81%D1%82%D0%B5%D0%BC%D0%B0";
        assert!(query.topic(path).is_some());
        for extra in ["&q=", "&sort=oldest", "&page=1", "&age=basic", "&unknown=1"] {
            assert!(query.topic(&format!("{path}{extra}")).is_none());
        }
        let combined = CatalogQuery {
            tag: Some("система".to_owned()),
            genre: Some("фэнтези".to_owned()),
            ..Default::default()
        };
        assert!(combined.topic(path).is_none());
    }

    #[test]
    fn corrected_query_is_a_safe_explicit_link() {
        let html = correction_link("Марвел & <tag>");
        assert!(html.contains("%20%26%20%3Ctag%3E"));
        assert!(html.contains("Марвел &amp; &lt;tag&gt;"));
        assert!(!html.contains("<tag>"));
    }

    #[test]
    fn b_18_exactly_twenty_books_and_page_query_is_validated() {
        assert_eq!(DEFAULT_PAGE_SIZE, 20);
        assert_eq!(
            DEFAULT_PAGE_SIZE,
            tor_search::domain::seo_urls::TOPIC_FIRST_PAGE_SIZE
        );
        let mut request = CatalogQuery::default();
        assert_eq!(requested_page(&request), Ok(1));
        request.page = Some(3);
        assert_eq!(requested_page(&request), Err(StatusCode::BAD_REQUEST));
        request.page = None;
        request.after = Some("20".to_owned());
        assert_eq!(requested_page(&request), Ok(2));
        request.page = Some(1);
        assert_eq!(requested_page(&request), Err(StatusCode::BAD_REQUEST));
        request.page = Some(2);
        assert_eq!(requested_page(&request), Ok(2));
        request.before = Some("21".to_owned());
        assert_eq!(requested_page(&request), Err(StatusCode::BAD_REQUEST));
        request.after = None;
        request.page = None;
        assert_eq!(requested_page(&request), Err(StatusCode::BAD_REQUEST));
        request.page = Some(1);
        assert_eq!(requested_page(&request), Ok(1));
        request.page = Some(1_000_001);
        assert_eq!(requested_page(&request), Err(StatusCode::BAD_REQUEST));
        request.before = None;
        request.page = Some(0);
        assert_eq!(requested_page(&request), Err(StatusCode::BAD_REQUEST));
    }
}
