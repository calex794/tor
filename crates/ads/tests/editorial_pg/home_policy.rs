use super::*;
use tor_ads::{
    domain::home_policy::{HomePolicy, HomePolicyChange, HomePolicyCommand},
    services::home_policy::HomePolicies,
};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_policy_revision_cas_retry_restore_and_live_authority() {
    let mut fixture = Fixture::new().await;
    let service = HomePolicies::new(&fixture.store);
    let initial = service.current().await.unwrap();
    let first_policy = HomePolicy::new(20, 4, 65, 35, 16).unwrap();
    let second_policy = HomePolicy::new(30, 5, 90, 25, 25).unwrap();
    let first = HomePolicyCommand {
        expected_revision: initial.revision,
        change: HomePolicyChange::Replace(first_policy),
    };
    let second = HomePolicyCommand {
        expected_revision: initial.revision,
        change: HomePolicyChange::Replace(second_policy),
    };
    let first_key = key_string(9801);
    let second_key = key_string(9802);
    let (a, b) = tokio::join!(
        service.execute(&fixture.admin, &first_key, first),
        service.execute(&fixture.admin, &second_key, second),
    );
    let (winner, winning_key, winning_command, losing_command) = match (a, b) {
        (Ok(winner), Err(EditorialError::Conflict)) => (winner, &first_key, first, second),
        (Err(EditorialError::Conflict), Ok(winner)) => (winner, &second_key, second, first),
        other => panic!("expected exactly one revision winner: {other:?}"),
    };
    assert_eq!(winner.revision, initial.revision + 1);
    assert_eq!(winner.previous_revision, Some(initial.revision));
    assert_eq!(winner.actor_id, Some(fixture.admin.user_id));
    assert_eq!(winner.restored_from, None);
    assert_eq!(service.current().await.unwrap(), winner);
    assert_eq!(
        service
            .execute(&fixture.admin, winning_key, winning_command)
            .await
            .unwrap(),
        winner
    );
    assert_eq!(
        service
            .execute(&fixture.admin, winning_key, losing_command)
            .await,
        Err(EditorialError::Conflict)
    );
    assert_eq!(
        service
            .execute(&fixture.admin, &key_string(9803), losing_command)
            .await,
        Err(EditorialError::Conflict)
    );

    let non_admin = user(
        &fixture.pool,
        &format!("home-policy-denied-{}", fixture.stamp),
        false,
    )
    .await;
    fixture.extra_owners.push(non_admin.user_id);
    let non_admin = Administrator {
        user_id: non_admin.user_id,
        session_digest: non_admin.session_digest,
    };
    let restore = HomePolicyCommand {
        expected_revision: winner.revision,
        change: HomePolicyChange::Restore {
            revision: initial.revision,
        },
    };
    assert_eq!(
        service
            .execute(&non_admin, &key_string(9804), restore)
            .await,
        Err(EditorialError::Denied)
    );
    let restored = service
        .execute(&fixture.admin, &key_string(9805), restore)
        .await
        .unwrap();
    assert_eq!(restored.revision, winner.revision + 1);
    assert_eq!(restored.restored_from, Some(initial.revision));
    assert_eq!(restored.policy, initial.policy);
    assert_eq!(service.current().await.unwrap(), restored);
    let history = service.page(None).await.unwrap();
    assert_eq!(history.current, restored);
    assert_eq!(history.history.first(), Some(&winner));
    assert!(history.history.len() <= 20);
    let older = service.page(Some(winner.revision)).await.unwrap();
    assert_eq!(older.current, restored);
    assert_eq!(older.history.first(), Some(&initial));
    assert!(matches!(
        service.page(Some(0)).await,
        Err(EditorialError::Invalid)
    ));
    assert_eq!(
        service
            .execute(&fixture.admin, winning_key, winning_command)
            .await
            .unwrap(),
        winner
    );

    // A row cannot be rewritten, even by a caller with table DML access.
    let immutable = sqlx::query("UPDATE home_policy_revisions SET slots=slots WHERE revision=$1")
        .bind(winner.revision)
        .execute(&fixture.pool)
        .await
        .unwrap_err();
    assert_eq!(
        immutable
            .as_database_error()
            .and_then(|e| e.code())
            .as_deref(),
        Some("23514")
    );
    sqlx::query(
        "UPDATE account_roles SET is_active=false WHERE user_id=$1 AND role='administrator'",
    )
    .bind(fixture.admin.user_id)
    .execute(&fixture.pool)
    .await
    .unwrap();
    // Revocation also blocks an otherwise idempotent retry.
    assert_eq!(
        service
            .execute(&fixture.admin, winning_key, winning_command)
            .await,
        Err(EditorialError::Denied)
    );
    assert_eq!(service.current().await.unwrap(), restored);
    fixture.clean().await;
}
