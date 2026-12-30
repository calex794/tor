use super::*;
use tor_contracts::exposure::ExposureSurface;

fn card(book_id: i64) -> CardObservation {
    CardObservation {
        book_id,
        surface: ExposureSurface::Home,
        editorial: None,
    }
}

#[test]
fn private_binding_requires_same_page_actor_key_and_live_session() {
    let key = AccountReachKey::new(1, [7; 32]).unwrap();
    let page = [1; 32];
    let binding = key.bind(page, Some(11)).unwrap();
    let first = key.admit(page, &binding, Some(11)).unwrap();
    for actor in [None, Some(0), Some(12)] {
        assert!(key.admit(page, &binding, actor).is_none());
    }
    assert!(key.admit([2; 32], &binding, Some(11)).is_none());
    let other_key = AccountReachKey::new(2, [7; 32]).unwrap();
    assert!(other_key.admit(page, &binding, Some(11)).is_none());
    let wrong_key = AccountReachKey::new(1, [8; 32]).unwrap();
    assert!(wrong_key.admit(page, &binding, Some(11)).is_none());
    assert!(key.contribution(page, binding.tag(), Some(12)).is_none());
    assert!(key.contribution(page, binding.tag(), None).is_none());
    assert!(wrong_key
        .contribution(page, binding.tag(), Some(11))
        .is_none());
    let bytes = key.contribution(page, binding.tag(), Some(11)).unwrap();
    assert_eq!(bytes.len(), 15);
    let singleton = ReachSketch::decode(&bytes).unwrap();
    assert_eq!(first.singleton().unwrap(), singleton);
    let other_binding = wrong_key.bind(page, Some(11)).unwrap();
    let other = wrong_key.admit(page, &other_binding, Some(11)).unwrap();
    assert_ne!(other.domain, first.domain);
    let other_page = [2; 32];
    let other_binding = key.bind(other_page, Some(11)).unwrap();
    let second = key.admit(other_page, &other_binding, Some(11)).unwrap();
    assert_ne!(binding.tag, other_binding.tag);
    assert_eq!(first.hash, second.hash);
    assert_eq!(first.domain, second.domain);
    assert!(key.bind(page, None).is_none());
    assert!(AccountReachKey::new(0, [7; 32]).is_none());
    assert!(AccountReachKey::new(1, [0; 32]).is_none());
}

#[test]
fn reach_preserves_first_view_coverage_and_exact_projection() {
    let key = AccountReachKey::new(1, [7; 32]).unwrap();
    let page = [1; 32];
    let binding = key.bind(page, Some(11)).unwrap();
    let eligible = key.admit(page, &binding, Some(11));
    let cards = [card(1), card(1), card(2), card(3)];
    let receipts = [
        ([1, 1, 0], None),
        ([7, 7, 8], eligible),
        ([7, 7, 8], eligible),
    ];
    let projected =
        project_account_reach(page, DAY_MS + 1, &cards, [0; 3], true, &receipts).unwrap();
    assert_eq!(projected.day_ms, DAY_MS);
    assert_eq!(projected.exact.masks, [15, 7, 8]);
    assert_eq!(
        projected.exact.deltas.iter().map(|d| d.views).sum::<i64>(),
        3
    );
    assert_eq!(projected.scopes.len(), 3);
    assert_eq!(projected.scopes[&ReachScope::Site].covered_views, 2);
    assert_eq!(projected.scopes[&ReachScope::Book(1)].covered_views, 1);
    assert_eq!(projected.scopes[&ReachScope::Book(2)].covered_views, 1);
    assert!(!projected.scopes.contains_key(&ReachScope::Book(3)));
    let mut union = projected.scopes[&ReachScope::Book(1)].sketch.clone();
    union
        .merge(&projected.scopes[&ReachScope::Book(2)].sketch)
        .unwrap();
    assert_eq!(union, projected.scopes[&ReachScope::Site].sketch);
    let replay = project_account_reach(
        page,
        DAY_MS + 1,
        &cards,
        projected.exact.masks,
        false,
        &receipts,
    )
    .unwrap();
    assert!(replay.scopes.is_empty());
    assert_eq!(replay.exact.masks, projected.exact.masks);
}

#[test]
fn repeated_book_occurrences_keep_exact_coverage_but_one_sketch() {
    let key = AccountReachKey::new(1, [7; 32]).unwrap();
    let page = [1; 32];
    let binding = key.bind(page, Some(11)).unwrap();
    let eligible = key.admit(page, &binding, Some(11));
    let cards = [card(1), card(1)];
    let receipts = [([3, 3, 0], eligible)];
    let projected = project_account_reach(page, 0, &cards, [0; 3], true, &receipts).unwrap();
    let site = &projected.scopes[&ReachScope::Site];
    let book = &projected.scopes[&ReachScope::Book(1)];
    assert_eq!(site.covered_views, 2);
    assert_eq!(book.covered_views, 2);
    assert_eq!(site.sketch, book.sketch);
    let mut one = ReachSketch::new(DEFAULT_REACH_PRECISION, book.sketch.domain()).unwrap();
    one.insert_hash(eligible.unwrap().hash);
    assert_eq!(book.sketch, one);
    let wrong_page = project_account_reach([2; 32], 0, &cards, [0; 3], true, &receipts).unwrap();
    assert!(wrong_page.scopes.is_empty());
    assert_eq!(wrong_page.exact.masks, [3, 3, 0]);
}
