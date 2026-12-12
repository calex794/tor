use super::*;
use tor_ads::services::home::HomeShelf;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn target_is_revisioned_idempotent_optional_and_only_for_upper_shelf() {
    let f = Fixture::new().await;
    let book = f.book("pacing-target", "basic").await;
    let service = Editorial::new(&f.store);
    let mut command = create(book, PromotionSlot::HomePromoStrip);
    command.details.as_mut().unwrap().daily_view_target = Some(500);
    let receipt = service
        .execute(&f.admin, &key_string(7000), &command)
        .await
        .unwrap();
    assert_eq!(
        service
            .execute(&f.admin, &key_string(7000), &command)
            .await
            .unwrap(),
        receipt
    );
    let mut different = command.clone();
    different.details.as_mut().unwrap().daily_view_target = Some(750);
    assert_eq!(
        service
            .execute(&f.admin, &key_string(7000), &different)
            .await,
        Err(EditorialError::Conflict)
    );
    different.details.as_mut().unwrap().slot = PromotionSlot::HomeFeatured;
    assert_eq!(
        service
            .execute(&f.admin, &key_string(7001), &different)
            .await,
        Err(EditorialError::Invalid)
    );

    let live = f.act(&receipt, Action::Activate, 7002).await.unwrap();
    let targets = HomeShelf::new(&f.store).pacing_targets().await.unwrap();
    assert!(targets
        .iter()
        .all(|target| target.campaign_id != live.campaign_id));
    let mut update = command.clone();
    update.action = Action::Update;
    update.campaign_id = Some(live.campaign_id);
    update.expected_revision = live.revision;
    update.details.as_mut().unwrap().daily_view_target = Some(750);
    assert_eq!(
        service.execute(&f.admin, &key_string(7003), &update).await,
        Err(EditorialError::Conflict)
    );
    let paused = f.act(&live, Action::Pause, 7004).await.unwrap();
    update.expected_revision = paused.revision;
    let updated = service
        .execute(&f.admin, &key_string(7005), &update)
        .await
        .unwrap();
    let list = service.campaigns(None).await.unwrap();
    let item = list
        .items
        .iter()
        .find(|item| item.id == updated.campaign_id)
        .unwrap();
    assert_eq!(item.daily_view_target, Some(750));
    assert_eq!(item.revision, updated.revision);
    update.expected_revision = updated.revision;
    update.details.as_mut().unwrap().daily_view_target = None;
    service
        .execute(&f.admin, &key_string(7006), &update)
        .await
        .unwrap();
    let actual: Option<i64> =
        sqlx::query_scalar("SELECT daily_view_target FROM editorial_campaigns WHERE id=$1")
            .bind(receipt.campaign_id)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(actual, None);
    f.clean().await;
}
