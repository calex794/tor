use super::*;
use std::collections::{BTreeMap, HashSet};
use tor_ads::services::home::HomeShelf;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn mixed_home_caps_sources_and_owners_with_live_hide_and_pause() {
    let mut fixture = Fixture::new().await;
    for index in 0..4 {
        let owner = user(
            &fixture.pool,
            &format!("mixed-owner-{}-{index}", fixture.stamp),
            false,
        )
        .await;
        fixture.extra_owners.push(owner.user_id);
    }
    let mut assigned = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut organic = Vec::new();
    for index in 0..60_u32 {
        let owner = fixture.extra_owners[(index % 4) as usize];
        let id = fixture
            .owned_book(&format!("mixed-home-{index}"), "basic", Some(owner))
            .await;
        owners.insert(id, owner);
        if index < 16 {
            let campaign = fixture
                .active(id, PromotionSlot::HomePromoStrip, 3000 + index * 2)
                .await;
            assigned.insert(id, campaign);
        } else {
            organic.push(id);
        }
    }
    let hidden = organic[0];
    let held = organic[1];
    let viewer = user(
        &fixture.pool,
        &format!("mixed-viewer-{}", fixture.stamp),
        false,
    )
    .await;
    fixture.extra_owners.push(viewer.user_id);
    sqlx::query("INSERT INTO rec_preference_accounts(user_id) VALUES($1)")
        .bind(viewer.user_id)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
         VALUES($1,$2,true,1,now()+interval '1 day')",
    )
    .bind(viewer.user_id)
    .bind(hidden)
    .execute(&fixture.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(held)
        .execute(&fixture.pool)
        .await
        .unwrap();

    let shelf = HomeShelf::new(&fixture.store);
    let cards = shelf.cards(Some(&viewer)).await.unwrap();
    assert_eq!(cards.len(), 40);
    let mut unique = HashSet::new();
    let mut counts = BTreeMap::new();
    let mut promoted = 0;
    for card in &cards {
        let id = card.book_id();
        assert!(unique.insert(id));
        assert_ne!(id, hidden);
        assert_ne!(id, held);
        *counts.entry(owners.get(&id).copied()).or_insert(0_u32) += 1;
        match card {
            HomeCard::Editorial(card) => {
                promoted += 1;
                let campaign = &assigned[&id];
                assert_eq!(card.campaign_id, campaign.campaign_id);
                assert_eq!(card.revision, campaign.revision);
            }
            HomeCard::Organic { .. } => assert!(!assigned.contains_key(&id)),
        }
    }
    assert!(promoted <= 10);
    assert!(counts.values().all(|&count| count <= 12));
    let invalid = Viewer {
        user_id: viewer.user_id,
        session_digest: [0; 32],
    };
    assert!(shelf.cards(Some(&invalid)).await.unwrap().is_empty());

    for (index, campaign) in assigned.values().enumerate() {
        fixture
            .act(campaign, Action::Pause, 4000 + index as u32)
            .await
            .unwrap();
    }
    let cards = shelf.cards(Some(&viewer)).await.unwrap();
    assert_eq!(cards.len(), 40);
    assert!(cards.iter().all(|card| !card.is_editorial()));
    assert!(cards
        .iter()
        .all(|card| card.book_id() != hidden && card.book_id() != held));
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(viewer.session_digest.as_slice())
        .execute(&fixture.pool)
        .await
        .unwrap();
    assert!(shelf.cards(Some(&viewer)).await.unwrap().is_empty());
    fixture.clean().await;
}
