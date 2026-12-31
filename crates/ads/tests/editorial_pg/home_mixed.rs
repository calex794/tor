use super::*;
use std::collections::{BTreeMap, HashSet};
use tor_ads::services::home::HomeShelf;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn mixed_home_caps_sources_and_owners_with_live_hide_and_pause() {
    let mut fixture = Fixture::new().await;
    let result = check_mixed_home(&mut fixture).await;
    // A failed shelf read must not leave active promotions visible to later
    // tests sharing this disposable database. Still fail the original test.
    fixture.clean().await;
    result.expect("mixed HOME shelf read");
}

async fn check_mixed_home(fixture: &mut Fixture) -> Result<(), (&'static str, EditorialError)> {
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
    let started = std::time::Instant::now();
    let cards = shelf.cards(Some(&viewer)).await.map_err(|error| {
        eprintln!(
            "HOME initial shelf unavailable after {:?}",
            started.elapsed()
        );
        ("initial", error)
    })?;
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
    assert!(cards
        .windows(2)
        .all(|pair| !(pair[0].is_editorial() && pair[1].is_editorial())));
    assert!(counts.values().all(|&count| count <= 12));

    // Reserve already displayed canonical books, including a real promotion.
    let excluded = [*assigned.keys().next().unwrap(), organic[2]];
    let started = std::time::Instant::now();
    let refilled = shelf
        .cards_excluding(Some(&viewer), None, None, &excluded)
        .await
        .map_err(|error| {
            eprintln!(
                "HOME excluded shelf unavailable after {:?}",
                started.elapsed()
            );
            ("excluded", error)
        })?;
    assert_eq!(refilled.len(), 40);
    assert!(refilled.iter().all(|card| {
        let id = card.book_id();
        !excluded.contains(&id) && id != hidden && id != held
    }));
    assert!(refilled.iter().filter(|card| card.is_editorial()).count() <= 10);
    assert!(refilled
        .windows(2)
        .all(|pair| !(pair[0].is_editorial() && pair[1].is_editorial())));
    let mut refilled_counts = BTreeMap::new();
    for card in &refilled {
        *refilled_counts
            .entry(owners.get(&card.book_id()).copied())
            .or_insert(0_u32) += 1;
    }
    assert!(refilled_counts.values().all(|&count| count <= 12));

    // The same serving allocator accepts a prepared positive organic signal.
    // It may change organic lottery odds, never the existing authority,
    // uniqueness, promotion ceiling or feasible owner cap.
    use tor_ads::domain::home_pacing::{OrganicReadingSnapshot, PacingSnapshot};
    let now: i64 = sqlx::query_scalar("SELECT floor(extract(epoch FROM now()))::bigint")
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    let boosted =
        OrganicReadingSnapshot::new(now, organic.iter().copied().take(20).collect()).unwrap();
    let ranking = PacingSnapshot::default().with_reading(boosted);
    let qualified = shelf
        .cards_excluding(Some(&viewer), Some(&ranking), None, &excluded)
        .await
        .unwrap();
    assert_eq!(qualified.len(), 40);
    let mut ids = HashSet::new();
    let mut qualified_counts = BTreeMap::new();
    for card in &qualified {
        let id = card.book_id();
        assert!(ids.insert(id));
        assert!(!excluded.contains(&id) && id != hidden && id != held);
        *qualified_counts
            .entry(owners.get(&id).copied())
            .or_insert(0_u32) += 1;
    }
    assert!(qualified_counts.values().all(|&count| count <= 12));
    assert!(qualified.iter().filter(|card| card.is_editorial()).count() <= 10);
    assert!(qualified
        .windows(2)
        .all(|pair| !(pair[0].is_editorial() && pair[1].is_editorial())));

    assert!(matches!(
        shelf.cards_excluding(None, None, None, &[0]).await,
        Err(EditorialError::Invalid)
    ));
    let full = [i64::MAX; tor_contracts::recommendation::MAX_HOME_RESERVATIONS];
    assert!(shelf
        .cards_excluding(Some(&viewer), None, None, &full)
        .await
        .is_ok());
    let over = [1; tor_contracts::recommendation::MAX_HOME_RESERVATIONS + 1];
    assert!(matches!(
        shelf.cards_excluding(None, None, None, &over).await,
        Err(EditorialError::Invalid)
    ));
    for (slots, cap) in [(10, 0), (20, 3), (30, 7)] {
        let policy =
            tor_ads::domain::home_policy::HomePolicy::new(slots, cap, 0, 30, slots - cap).unwrap();
        let configured = shelf
            .cards_configured(Some(&viewer), None, None, &excluded, policy)
            .await
            .unwrap();
        assert_eq!(configured.len(), slots as usize);
        assert!(configured.iter().filter(|card| card.is_editorial()).count() <= cap as usize);
        assert!(configured
            .windows(2)
            .all(|pair| !(pair[0].is_editorial() && pair[1].is_editorial())));
        assert!(configured.iter().all(|card| {
            let id = card.book_id();
            !excluded.contains(&id) && id != hidden && id != held
        }));
    }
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
    Ok(())
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn mixed_home_reaches_old_books_beyond_the_newest_pool() {
    let mut fixture = Fixture::new().await;
    for index in 0..4 {
        let owner = user(
            &fixture.pool,
            &format!("home-walk-owner-{}-{index}", fixture.stamp),
            false,
        )
        .await;
        fixture.extra_owners.push(owner.user_id);
    }

    // 400 newest books belong to one owner. 400 older books are distributed
    // across three other owners and interleaved by ID, not by creation time.
    // The old fixed 256-newest pool could never include the older inventory.
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "INSERT INTO books(source_identity,target_language,title,visibility,
                           access_level,owner_user_id,created_at)
         SELECT $1||g::text,'ru','Home walk '||g::text,'public','basic',
                ($2::bigint[])[CASE WHEN mod(g,2)=0 THEN 1 ELSE 2+mod(g/2,3) END],
                CASE WHEN mod(g,2)=0 THEN now() ELSE TIMESTAMPTZ '2020-01-01' END
         FROM generate_series(0,799) g
         RETURNING id,owner_user_id",
    )
    .bind(format!("ci:editorial:{}:walk-", fixture.stamp))
    .bind(&fixture.extra_owners)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    let older: HashSet<i64> = rows
        .iter()
        .filter(|(_, owner)| *owner != fixture.extra_owners[0])
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(older.len(), 400);

    let cards = HomeShelf::new(&fixture.store).cards(None).await.unwrap();
    assert_eq!(cards.len(), 40);
    assert!(cards.iter().all(|card| !card.is_editorial()));
    let unique: HashSet<i64> = cards.iter().map(HomeCard::book_id).collect();
    assert_eq!(unique.len(), 40);
    let newest: HashSet<i64> = rows
        .iter()
        .filter(|(_, owner)| *owner == fixture.extra_owners[0])
        .map(|(id, _)| *id)
        .collect();
    let latest: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM rec_materializable_books WHERE access_level='basic'
         ORDER BY created_at DESC,id DESC LIMIT 256",
    )
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    // Assert the old newest-only pool really is monopolized by the fixture.
    assert_eq!(latest.len(), 256);
    assert!(latest.iter().all(|id| newest.contains(id)));
    // A rotating window may land in the pre-existing 50k-book corpus, not
    // necessarily in our 400 old fixtures. Check discovery beyond the actual
    // newest pool. Even if the remaining inventory has only one owner group,
    // a balanced 20/20 fill is feasible; the soft 12 cap need not be feasible.
    assert!(unique.intersection(&newest).count() <= 20);
    assert!(unique.iter().any(|id| !latest.contains(id)));

    fixture.clean().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn mixed_home_prioritizes_interests_beyond_recent_pool() {
    use tor_contracts::recommendation::ReaderInterests;

    let mut fixture = Fixture::new().await;
    for index in 0..4 {
        let owner = user(
            &fixture.pool,
            &format!("home-rec-owner-{}-{index}", fixture.stamp),
            false,
        )
        .await;
        fixture.extra_owners.push(owner.user_id);
    }
    let viewer = user(
        &fixture.pool,
        &format!("home-rec-viewer-{}", fixture.stamp),
        false,
    )
    .await;
    fixture.extra_owners.push(viewer.user_id);
    let tag = format!("home-rec-{}", fixture.stamp);
    let weak_tag = format!("home-rec-weak-{}", fixture.stamp);
    let matched: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,
                           owner_user_id,created_at,tags)
         SELECT $1||g::text,'ru','Relevant old book','public','basic',
                ($2::bigint[])[1+mod(g,4)],TIMESTAMPTZ '2020-01-01',ARRAY[$3::text]
         FROM generate_series(0,79) g RETURNING id",
    )
    .bind(format!("ci:editorial:{}:relevant-", fixture.stamp))
    .bind(&fixture.extra_owners[..4])
    .bind(&tag)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    let weak: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,
                           owner_user_id,tags)
         SELECT $1||g::text,'ru','Weakly relevant newer book','public','basic',
                ($2::bigint[])[1+mod(g,4)],ARRAY[$3::text]
         FROM generate_series(0,799) g RETURNING id",
    )
    .bind(format!("ci:editorial:{}:unrelated-", fixture.stamp))
    .bind(&fixture.extra_owners[..4])
    .bind(&weak_tag)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    let interests = ReaderInterests::with_weighted_topics(
        vec![],
        vec![(tag.clone(), 8), (weak_tag, 1)],
        vec![],
    );
    let cards = HomeShelf::new(&fixture.store)
        .cards_with_interests(Some(&viewer), None, Some(&interests))
        .await
        .unwrap();
    assert_eq!(cards.len(), 40);
    assert!(cards
        .iter()
        .take(4)
        .all(|card| matched.contains(&card.book_id())));
    assert!(
        cards
            .iter()
            .filter(|card| matched.contains(&card.book_id()))
            .count()
            >= 32
    );
    assert_eq!(
        cards
            .iter()
            .map(HomeCard::book_id)
            .collect::<HashSet<_>>()
            .len(),
        40
    );

    // A hard exclusion wins over an already calculated positive profile,
    // the promotion weight and the exploratory branch.
    let campaign = fixture
        .active(matched[0], PromotionSlot::HomePromoStrip, 7100)
        .await;
    assert!(Editorial::new(&fixture.store)
        .cards(None, PromotionSlot::HomePromoStrip, None)
        .await
        .unwrap()
        .iter()
        .any(|card| card.campaign_id == campaign.campaign_id));
    sqlx::query(
        "INSERT INTO rec_topic_preferences(user_id,revision,excluded_tags) VALUES($1,1,$2)",
    )
    .bind(viewer.user_id)
    .bind(std::slice::from_ref(&tag))
    .execute(&fixture.pool)
    .await
    .unwrap();
    let reserved = [weak[0], weak[weak.len() - 1]];
    let cards = HomeShelf::new(&fixture.store)
        .cards_excluding(Some(&viewer), None, Some(&interests), &reserved)
        .await
        .unwrap();
    assert_eq!(cards.len(), 40);
    assert!(cards.iter().all(|card| !matched.contains(&card.book_id())));
    assert!(cards.iter().all(|card| !reserved.contains(&card.book_id())));
    assert!(Editorial::new(&fixture.store)
        .cards(Some(&viewer), PromotionSlot::HomePromoStrip, None)
        .await
        .unwrap()
        .iter()
        .all(|card| card.campaign_id != campaign.campaign_id));
    fixture.clean().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn owner_exclusion_blocks_all_of_an_owners_campaigns_and_organic_books() {
    let mut fixture = Fixture::new().await;
    let owner = user(
        &fixture.pool,
        &format!("home-block-owner-{}", fixture.stamp),
        false,
    )
    .await;
    let viewer = user(
        &fixture.pool,
        &format!("home-block-viewer-{}", fixture.stamp),
        false,
    )
    .await;
    fixture.extra_owners.extend([owner.user_id, viewer.user_id]);
    let first = fixture
        .owned_book("owner-one", "basic", Some(owner.user_id))
        .await;
    let second = fixture
        .owned_book("owner-two", "basic", Some(owner.user_id))
        .await;
    let campaign = fixture
        .active(first, PromotionSlot::HomePromoStrip, 8300)
        .await;
    assert!(Editorial::new(&fixture.store)
        .cards(Some(&viewer), PromotionSlot::HomePromoStrip, None)
        .await
        .unwrap()
        .iter()
        .any(|card| card.campaign_id == campaign.campaign_id));
    // Make the organic book observable before the exclusion, independently
    // of the catalogue already present in the disposable database.
    let tag = format!("home-block-{}", fixture.stamp);
    sqlx::query("UPDATE books SET tags=ARRAY[$1::text] WHERE id=ANY($2::bigint[])")
        .bind(&tag)
        .bind([first, second].as_slice())
        .execute(&fixture.pool)
        .await
        .unwrap();
    let interests = tor_contracts::recommendation::ReaderInterests::new(vec![], vec![tag.clone()]);
    let shelf = HomeShelf::new(&fixture.store);
    let before = shelf
        .cards_with_interests(Some(&viewer), None, Some(&interests))
        .await
        .unwrap();
    assert!(before.iter().any(|card| card.book_id() == second));

    // Guarantee enough eligible candidates and independent owners for the
    // requested 40-card shelf, rather than relying on unrelated fixtures.
    let mut allowed_owners = Vec::new();
    for index in 0..4 {
        let allowed = user(
            &fixture.pool,
            &format!("home-block-allowed-{}-{index}", fixture.stamp),
            false,
        )
        .await;
        allowed_owners.push(allowed.user_id);
        fixture.extra_owners.push(allowed.user_id);
    }
    sqlx::query(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,
                           owner_user_id,tags)
         SELECT $1||g::text,'ru','Allowed book','public','basic',
                ($2::bigint[])[1+mod(g,4)],ARRAY[$3::text]
         FROM generate_series(0,47) g",
    )
    .bind(format!("ci:editorial:{}:allowed-", fixture.stamp))
    .bind(&allowed_owners)
    .bind(&tag)
    .execute(&fixture.pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO rec_topic_preferences(user_id,revision,excluded_owner_ids)
         VALUES($1,1,ARRAY[$2::bigint])",
    )
    .bind(viewer.user_id)
    .bind(owner.user_id)
    .execute(&fixture.pool)
    .await
    .unwrap();
    let cards = shelf
        .cards_with_interests(Some(&viewer), None, Some(&interests))
        .await
        .unwrap();
    assert_eq!(cards.len(), 40);
    assert!(cards
        .iter()
        .all(|card| ![first, second].contains(&card.book_id())));
    assert!(Editorial::new(&fixture.store)
        .cards(Some(&viewer), PromotionSlot::HomePromoStrip, None)
        .await
        .unwrap()
        .iter()
        .all(|card| card.campaign_id != campaign.campaign_id));
    assert!(Editorial::new(&fixture.store)
        .cards(None, PromotionSlot::HomePromoStrip, None)
        .await
        .unwrap()
        .iter()
        .any(|card| card.campaign_id == campaign.campaign_id));
    fixture.clean().await;
}
