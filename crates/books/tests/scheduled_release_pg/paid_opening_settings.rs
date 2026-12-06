use super::*;
use tor_books::{
    repositories::postgres::{PaidOpeningCadence, PaidOpeningWrite},
    services::paid_free_opening::OpeningCap,
};

async fn actor(pool: &PgPool) -> (i64, [u8; 32]) {
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('enot-opening-settings-' || gen_random_uuid()::text || '@tor-ci.example',
                'Opening policy owner','$argon2id$test') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let mut digest = [0x9a; 32];
    digest[..8].copy_from_slice(&user.to_be_bytes());
    sqlx::query(
        "INSERT INTO sessions(user_id,token_hash,expires_at)
         VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(user)
    .bind(digest.as_slice())
    .execute(pool)
    .await
    .unwrap();
    (user, digest)
}

async fn book(pool: &PgPool, actor: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id)
         VALUES('ci:opening-settings:' || gen_random_uuid()::text,'ru','Opening settings','draft',$1)
         RETURNING id",
    )
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_settings_save_authenticated_revisions_without_work() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let (_, foreign) = actor(&pool).await;
    let inherited = book(&pool, owner).await;
    let custom = book(&pool, owner).await;
    let unset = book(&pool, owner).await;
    let default = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 3,
        interval_days: 2,
        moscow_minute: 1430,
        configured_cap: 2,
    };
    assert_eq!(
        service
            .save_paid_opening_book_settings(&foreign, inherited, (1, 0), PaidOpeningWrite::Inherit)
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 0, default)
            .await,
        Ok(1)
    );
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 0, default)
            .await,
        Err(AuthorError::Conflict)
    );
    assert!(service
        .owned_paid_opening_settings(&digest, unset)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        service
            .save_paid_opening_book_settings(&digest, inherited, (1, 0), PaidOpeningWrite::Inherit)
            .await,
        Ok(1)
    );
    let overwrite = PaidOpeningWrite::Override(PaidOpeningCadence {
        configured_cap: 1,
        ..default
    });
    let (left, right) = tokio::join!(
        service.save_paid_opening_book_settings(&digest, custom, (1, 0), overwrite),
        service.save_paid_opening_book_settings(&digest, custom, (1, 0), overwrite),
    );
    assert!(
        (left == Ok(1) && right == Err(AuthorError::Conflict))
            || (right == Ok(1) && left == Err(AuthorError::Conflict))
    );
    let before = service
        .owned_paid_opening_settings(&digest, inherited)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.budget(0, OpeningCap::Remaining(2)), 2);
    assert_eq!(
        service
            .save_paid_opening_account_default(
                &digest,
                1,
                PaidOpeningCadence {
                    enabled: false,
                    ..default
                },
            )
            .await,
        Ok(2)
    );
    let after = service
        .owned_paid_opening_settings(&digest, inherited)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.budget(0, OpeningCap::Remaining(2)), 0);
    assert_eq!(before.require_current(after), Err(AuthorError::Conflict));
    let independent = service
        .owned_paid_opening_settings(&digest, custom)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(independent.budget(0, OpeningCap::Remaining(2)), 1);

    // Draft settings do not materialize execution state or publish content.
    let books = vec![inherited, custom, unset];
    let actual: (i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id=ANY($1)),
           (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id=ANY($1)),
           (SELECT count(*) FROM chapters WHERE book_id=ANY($1))",
    )
    .bind(&books)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actual, (0, 0, 0));
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(digest.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        service
            .save_paid_opening_book_settings(&digest, inherited, (1, 1), PaidOpeningWrite::Off)
            .await,
        Err(AuthorError::Forbidden)
    );
}
