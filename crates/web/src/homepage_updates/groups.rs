//! Small public previews, not individual book cards or paid entitlements.
use super::visibility::Visibility;
use crate::{pages, AppState};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;
use tor_commerce::{
    domain::layer_feedback::LayerRatingSummary,
    repositories::{
        layer_feedback::PgLayerFeedback,
        layer_storefront::{self, LayerHomePreview},
    },
};
use tor_search::repositories::showcases::PgShowcases;
use tor_social::repositories::book_collections::{CollectionHomePreview, PgBookCollections};

#[derive(Default)]
pub(super) struct Groups {
    pub packages: Vec<LayerHomePreview>,
    pub collections: Vec<CollectionHomePreview>,
}

impl Groups {
    pub fn ids(&self) -> Vec<u64> {
        self.packages
            .iter()
            .flat_map(|p| p.book_ids.iter())
            .chain(self.collections.iter().flat_map(|c| c.book_ids.iter()))
            .filter_map(|&id| u64::try_from(id).ok())
            .collect()
    }
}

pub(super) async fn select(
    state: &AppState,
    digest: Option<[u8; 32]>,
    visible: Visibility,
) -> Groups {
    if !visible.shows("packages") && !visible.shows("collections") {
        return Groups::default();
    }
    let Some(catalog) = state.postgres.as_ref() else {
        return Groups::default();
    };
    let pool = catalog.pool();
    let collections = PgBookCollections::new(pool.clone());
    let (packages, public_collections) = tokio::join!(
        async {
            if visible.shows("packages") {
                layer_storefront::home_previews(&pool).await
            } else {
                Ok(Vec::new())
            }
        },
        async {
            if visible.shows("collections") {
                collections.home_previews(digest.as_ref()).await
            } else {
                Ok(Vec::new())
            }
        }
    );
    let mut result = Groups {
        packages: packages.unwrap_or_default(),
        collections: public_collections.unwrap_or_default(),
    };
    // Collection previews already apply live age and preference filters before
    // counting and selecting covers. The legacy package filter stays Basic-only.
    let ids = package_keys(&result.packages);
    match PgShowcases::new(pool)
        .with_session_digest(digest)
        .home_preview_ids(&ids)
        .await
    {
        Ok(allowed) => {
            let allowed = allowed.into_iter().collect::<HashSet<_>>();
            for package in &mut result.packages {
                package.book_ids.retain(|id| allowed.contains(id));
            }
            result.packages.retain(|p| !p.book_ids.is_empty());
        }
        Err(_) => result.packages.clear(),
    }
    result
}

fn package_keys(packages: &[LayerHomePreview]) -> Vec<i64> {
    let mut ids = packages
        .iter()
        .flat_map(|package| package.book_ids.iter().copied())
        .collect::<Vec<_>>();
    // Deduplicate only the authorization lookup keys. The package's own
    // order, composition and displayed count remain unchanged.
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn previews(ids: &[i64], covers: &HashSet<u64>) -> String {
    let mut html = String::from(r#"<div class="home-group-covers" aria-hidden="true">"#);
    for id in ids.iter().take(4) {
        let has_cover = u64::try_from(*id).is_ok_and(|id| covers.contains(&id));
        html.push_str(&pages::book_card_parts::mini_cover(*id, has_cover));
    }
    html.push_str("</div>");
    html
}

/// Load ratings only after the package selection and viewer visibility pass.
/// The caller runs this beside the optional cover batch under its existing
/// remaining time budget; an unavailable rating must not hide a card.
pub(super) async fn package_ratings(
    state: &AppState,
    rows: &[LayerHomePreview],
) -> BTreeMap<i64, LayerRatingSummary> {
    let Some(catalog) = state.postgres.as_ref() else {
        return BTreeMap::new();
    };
    let ids = rows.iter().map(|row| row.id).collect::<Vec<_>>();
    PgLayerFeedback::new(catalog.pool().clone())
        .public_basic_summaries(&ids)
        .await
        .unwrap_or_default()
}

pub(super) fn packages(
    rows: &[LayerHomePreview],
    covers: &HashSet<u64>,
    ratings: &BTreeMap<i64, LayerRatingSummary>,
) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        r#"<section class="section home-group-section"><div class="container"><h2 class="home-group-title">Пакеты</h2><div class="home-group-track" tabindex="0" aria-label="Пакеты книг">"#,
    );
    for row in rows {
        let term = match row.term_kind.as_str() {
            "prepaid_30d" => "30 дней · без автопродления",
            "lifetime" => "Бессрочный доступ",
            _ => continue,
        };
        let rating = ratings
            .get(&row.id)
            .filter(|value| value.count > 0 && (1.0..=5.0).contains(&value.average))
            .map_or_else(String::new, |value| {
                let average = value.average;
                format!(
                    r#"<small class="home-group-rating" aria-label="Оценка пакета {average:.2} из 5" title="Оценок: {}">★ {average:.2}</small>"#,
                    value.count
                )
            });
        write!(
            html,
            r#"<a class="home-group-card" href="/layers/{id}">{images}<strong>{title}</strong><small>{owner}</small><small>Доступных книг: {count}</small>{rating}<small>{term}</small><span class="home-group-action">Открыть пакет</span></a>"#,
            id = row.id,
            images = previews(&row.book_ids, covers),
            title = pages::escape_html(&row.title),
            owner = pages::escape_html(&row.owner_name),
            count = row.visible_count,
        )
        .expect("write package preview");
    }
    html.push_str("</div></div></section>");
    html
}

pub(super) fn collections(rows: &[CollectionHomePreview], covers: &HashSet<u64>) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        r#"<section class="section home-group-section"><div class="container"><div class="home-group-header"><h2 class="home-group-title">Коллекции</h2><a href="/collections">Смотреть всё</a></div><div class="home-group-track" tabindex="0" aria-label="Коллекции книг">"#,
    );
    for row in rows {
        write!(
            html,
            r#"<a class="home-group-card" href="/collections/{id}">{images}<strong>{title}</strong><small>Доступных книг: {count}</small></a>"#,
            id = row.id,
            images = previews(&row.book_ids, covers),
            title = pages::escape_html(&row.title),
            count = row.visible_count,
        )
        .expect("write collection preview");
    }
    html.push_str("</div></div></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_packages_share_lookup_keys_and_keep_display_order() {
        let packages = (1..=8)
            .map(|id| LayerHomePreview {
                id,
                title: String::new(),
                owner_name: String::new(),
                term_kind: "prepaid_30d".into(),
                visible_count: 7,
                book_ids: vec![30, 20, 10, id],
            })
            .collect::<Vec<_>>();
        let keys = package_keys(&packages);
        assert_eq!(keys, vec![1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 30]);
        for package in packages {
            assert_eq!(package.book_ids, vec![30, 20, 10, package.id]);
            assert_eq!(package.visible_count, 7);
        }
    }

    #[test]
    fn previews_are_escaped_group_links_not_book_observations() {
        let package = LayerHomePreview {
            id: 8,
            title: "<unsafe>".into(),
            owner_name: "<nick>".into(),
            term_kind: "prepaid_30d".into(),
            visible_count: 7,
            book_ids: vec![21],
        };
        let html = packages(
            std::slice::from_ref(&package),
            &HashSet::from([21]),
            &BTreeMap::new(),
        );
        assert!(!html.contains("Оценка пакета"));
        let rated = packages(
            &[package],
            &HashSet::from([21]),
            &BTreeMap::from([(
                8,
                LayerRatingSummary {
                    count: 2,
                    average: 3.5,
                },
            )]),
        );
        assert!(rated.contains("Оценка пакета 3.50 из 5"));
        assert!(rated.contains("Оценок: 2"));
        assert!(html.contains("/layers/8"));
        assert!(html.contains("&lt;unsafe&gt;"));
        assert!(html.contains("&lt;nick&gt;"));
        assert!(html.contains("/covers/21/card.webp"));
        assert!(!html.contains("data-flow-proof"));
        assert!(!html.contains("href=\"/books/"));
        assert!(collections(&[], &HashSet::new()).is_empty());
    }
}
