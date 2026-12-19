//! Allocate organic homepage cards before rendering and exposure proof issuance.
use super::visibility::Visibility;
use crate::pages::PublicBookCard;
use std::collections::HashSet;

const SHELF_SIZE: usize = 12;

pub(super) struct BaseShelves {
    pub latest: Vec<PublicBookCard>,
    pub releases: Vec<PublicBookCard>,
    pub rising: Vec<PublicBookCard>,
    pub genres: Vec<PublicBookCard>,
}

fn claim(cards: &mut Vec<PublicBookCard>, seen: &mut HashSet<u64>, limit: usize) {
    let mut remaining = limit;
    cards.retain(|book| {
        if remaining == 0 || !seen.insert(book.id) {
            return false;
        }
        remaining -= 1;
        true
    });
}

/// Fixed allocation priority is independent of the user's visual shelf order.
/// Only already authorized rows are eligible; rank order within each shelf stays
/// stable. A shortage shrinks a shelf rather than borrowing unrelated cards.
pub(super) fn allocate_visible(
    mut latest: Vec<PublicBookCard>,
    mut releases: Vec<PublicBookCard>,
    mut rising: Vec<PublicBookCard>,
    day: &mut Vec<PublicBookCard>,
    discovery: &mut Vec<PublicBookCard>,
    reserved: &[i64],
    visible: Visibility,
) -> BaseShelves {
    let mut seen = reserved
        .iter()
        .filter_map(|&id| u64::try_from(id).ok())
        .collect::<HashSet<_>>();
    let mut genres = if visible.shows("genres") {
        latest.clone()
    } else {
        Vec::new()
    };
    if !visible.shows("latest") {
        latest.clear();
    }
    claim(discovery, &mut seen, SHELF_SIZE);
    claim(day, &mut seen, SHELF_SIZE);
    claim(&mut rising, &mut seen, SHELF_SIZE);
    claim(&mut releases, &mut seen, SHELF_SIZE);
    claim(&mut latest, &mut seen, SHELF_SIZE);
    claim(&mut genres, &mut seen, SHELF_SIZE);
    BaseShelves {
        latest,
        releases,
        rising,
        genres,
    }
}

#[cfg(test)]
fn allocate(
    latest: Vec<PublicBookCard>,
    releases: Vec<PublicBookCard>,
    rising: Vec<PublicBookCard>,
    day: &mut Vec<PublicBookCard>,
    discovery: &mut Vec<PublicBookCard>,
    reserved: &[i64],
) -> BaseShelves {
    allocate_visible(
        latest,
        releases,
        rising,
        day,
        discovery,
        reserved,
        Visibility::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards(ids: impl IntoIterator<Item = u64>) -> Vec<PublicBookCard> {
        ids.into_iter()
            .map(|id| PublicBookCard {
                id,
                title: id.to_string(),
                language: "ru".into(),
                author_name: None,
                genres: vec!["Fantasy".into()],
            })
            .collect()
    }

    fn ids(cards: &[PublicBookCard]) -> Vec<u64> {
        cards.iter().map(|book| book.id).collect()
    }

    #[test]
    fn suppressed_latest_does_not_consume_genre_candidates() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::COOKIE,
            axum::http::HeaderValue::from_static("tor-home-hidden-v1=latest"),
        );
        let visible = Visibility::from_headers(&headers);
        let base = allocate_visible(
            cards(1..=12),
            Vec::new(),
            Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &[],
            visible,
        );
        assert!(base.latest.is_empty());
        assert_eq!(ids(&base.genres), (1..=12).collect::<Vec<_>>());
    }

    #[test]
    fn priority_stability_and_bounded_backfill() {
        let mut discovery = cards([2, 1, 2]);
        let mut day = cards([1, 3, 4]);
        let base = allocate(
            cards(1..=24),
            cards([3, 6, 8, 7]),
            cards([4, 5, 6]),
            &mut day,
            &mut discovery,
            &[],
        );
        assert_eq!(ids(&discovery), vec![2, 1]);
        assert_eq!(ids(&day), vec![3, 4]);
        assert_eq!(ids(&base.rising), vec![5, 6]);
        assert_eq!(ids(&base.releases), vec![8, 7]);
        assert_eq!(ids(&base.latest), (9..=20).collect::<Vec<_>>());
        assert_eq!(ids(&base.genres), vec![21, 22, 23, 24]);
    }

    #[test]
    fn sparse_inventory_never_reuses_cards() {
        let mut discovery = cards([1, 2]);
        let mut day = cards([2, 1]);
        let base = allocate(
            cards([1, 2]),
            cards([1]),
            cards([2]),
            &mut day,
            &mut discovery,
            &[],
        );
        assert!(day.is_empty());
        assert!(base.rising.is_empty());
        assert!(base.releases.is_empty());
        assert!(base.latest.is_empty());
        assert!(base.genres.is_empty());
    }

    #[test]
    fn unselected_rows_remain_available_to_later_shelves() {
        let mut discovery = cards(1..=13);
        let mut day = cards([13, 14]);
        let base = allocate(
            cards(1..=24),
            Vec::new(),
            Vec::new(),
            &mut day,
            &mut discovery,
            &[],
        );
        assert_eq!(discovery.len(), SHELF_SIZE);
        assert_eq!(ids(&day), vec![13, 14]);
        assert_eq!(ids(&base.latest), (15..=24).collect::<Vec<_>>());
    }

    #[test]
    fn reserved_promotions_and_separators_never_enter_organic_shelves() {
        let mut discovery = cards([1, 3]);
        let mut day = cards([2, 4]);
        let base = allocate(
            cards(1..=8),
            cards([1, 5]),
            cards([2, 6]),
            &mut day,
            &mut discovery,
            &[1, 2],
        );
        assert_eq!(ids(&discovery), vec![3]);
        assert_eq!(ids(&day), vec![4]);
        assert_eq!(ids(&base.releases), vec![5]);
        assert_eq!(ids(&base.rising), vec![6]);
        assert_eq!(ids(&base.latest), vec![7, 8]);
        assert!(base.genres.is_empty());
    }

    #[test]
    fn allocated_genre_cards_render_once_across_overlapping_genres() {
        let latest = cards([20]);
        let mut genres = cards([12, 11]);
        genres[0].genres = vec!["A".into(), "B".into()];
        genres[1].genres = vec!["B".into()];
        let html = crate::pages::home_observed(&latest, &HashSet::new(), &[], &[], &genres, None).0;
        for id in [20, 12, 11] {
            let href = format!("href=\"/books/{id}\"");
            assert_eq!(html.matches(href.as_str()).count(), 1);
        }
    }
}
