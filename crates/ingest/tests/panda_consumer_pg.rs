//! Real PG first consumer, including competing readers and a committed replay.
use serde_json::json;
use sqlx::PgPool;
use tor_ingest::{
    domain::{
        panda_community::Consumption,
        panda_inbox::{credential_digest, InboxError, Scope},
    },
    repositories::panda_inbox::PgPandaInbox,
    services::panda_inbox::{EnvelopeKey, PandaInbox},
};

#[path = "panda_consumer_pg/admin_link.rs"]
mod admin_link;

const BOT: i64 = 77999113;

fn membership(id: i64, chat: i64) -> serde_json::Value {
    json!({
        "update_id": id,
        "my_chat_member": {
            "chat": {"id": chat, "type": "supergroup"},
            "date": 17,
            "old_chat_member": {"user": {"id": BOT, "is_bot": true}, "status": "administrator"},
            "new_chat_member": {"user": {"id": BOT, "is_bot": true}, "status": "left"}
        }
    })
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL /tor_ci"]
async fn promo_consumer_atomically_invalidates_and_retains_unhandled_work() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci"), "disposable database required");
    let pool = PgPool::connect(&url).await.unwrap();
    let digest = credential_digest(&"a".repeat(43)).unwrap();
    let scope = Scope::new(BOT, "promo", "test").unwrap();
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO public.users(email_normalized,display_name,password_hash)
         VALUES('promo-consumer-fixture@example.invalid','Fixture','$argon2id$fixture') RETURNING id",
    ).fetch_one(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO public.panda_poll_streams(bot_id,profile,stage,enabled)
                 VALUES($1,'promo','test',true)",
    )
    .bind(BOT)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO public.panda_service_principals(bot_id,credential_sha256,enabled)
                 VALUES($1,$2,true)",
    )
    .bind(BOT)
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    let binding: i64 = sqlx::query_scalar(
        "INSERT INTO public.panda_identity_bindings(stage,user_id,telegram_user_id)
         VALUES('test',$1,1234567) RETURNING id",
    )
    .bind(user)
    .fetch_one(&pool)
    .await
    .unwrap();
    // Verified state is deliberately a fixture, not an enrollment API.
    sqlx::query("INSERT INTO public.panda_community_connections
        (bot_id,stage,chat_id,owner_binding_id,owner_telegram_id,state,verified_until,guard_desired,autopost_desired)
        VALUES($1,'test',-42,$2,1234567,'verified',now()+interval '1 hour',true,true),
              ($1,'test',-43,$2,1234567,'verified',now()+interval '1 hour',true,true)")
        .bind(BOT).bind(binding).execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO public.panda_community_connections
        (bot_id,stage,chat_id,owner_binding_id,owner_telegram_id)
        VALUES($1,'test',-44,$2,1234567)",
    )
    .bind(BOT)
    .bind(binding)
    .execute(&pool)
    .await
    .unwrap();
    let service = PandaInbox::new(
        PgPandaInbox::new(pool.clone()),
        EnvelopeKey::new([7; 32]).unwrap(),
    );
    let claim = json!({"bot_id":BOT,"profile":"promo","stage":"test"});
    let cursor = service.claim(&digest, scope, &claim).await.unwrap();
    let mut commit = claim;
    commit["generation"] = json!(cursor.generation);
    commit["offset"] = json!(cursor.offset);
    commit["updates"] = json!([
        membership(1,-42),
        membership(2,-99),
        {"update_id":3,"future_event":{"text":"private"}},
        {"update_id":4,"message":{"text":"book command"}},
        membership(5,-42),
        {"update_id":6,"poll":{"id":"fixture-poll","is_anonymous":true,"total_voter_count":3}},
        membership(7,-44)
    ]);
    assert_eq!(
        service
            .commit(&digest, scope, &commit)
            .await
            .unwrap()
            .offset,
        8
    );
    assert_eq!(
        service.pending_promo_ids(scope, -1, 2).await.unwrap(),
        [1, 2]
    );
    assert_eq!(
        service.pending_promo_ids(scope, 2, 32).await.unwrap(),
        [3, 4, 5, 6, 7]
    );
    assert_eq!(
        service.pending_promo_ids(scope, -1, 33).await,
        Err(InboxError::Invalid)
    );
    assert_eq!(
        service
            .consume_promo(Scope::new(BOT, "admin", "test").unwrap(), 1)
            .await,
        Err(InboxError::Unauthorized)
    );
    let envelope: Vec<u8> = sqlx::query_scalar(
        "SELECT envelope FROM public.panda_inbox WHERE bot_id=$1 AND update_id=5",
    )
    .bind(BOT)
    .fetch_one(&pool)
    .await
    .unwrap();
    let wrong: Option<String> = sqlx::query_scalar(
        "SELECT public.panda_finish_promo_event($1,'test',5,$2,'membership',-42)",
    )
    .bind(BOT)
    .bind(&[1_u8, 2][..])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(wrong, None);
    let mut transaction = pool.begin().await.unwrap();
    let outcome: Option<String> = sqlx::query_scalar(
        "SELECT public.panda_finish_promo_event($1,'test',5,$2,'membership',-42)",
    )
    .bind(BOT)
    .bind(&envelope)
    .fetch_one(&mut *transaction)
    .await
    .unwrap();
    assert_eq!(outcome.as_deref(), Some("invalidated"));
    transaction.rollback().await.unwrap();
    assert_eq!(service.pending_promo_ids(scope, 4, 1).await.unwrap(), [5]);
    let revision: i64 = sqlx::query_scalar(
        "SELECT revision FROM public.panda_community_connections WHERE bot_id=$1 AND chat_id=-42",
    )
    .bind(BOT)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(revision, 1);
    let (a, b) = tokio::join!(
        service.consume_promo(scope, 5),
        service.consume_promo(scope, 5)
    );
    assert!(matches!(
        (a.unwrap(), b.unwrap()),
        (Consumption::Invalidated, Consumption::Missing)
            | (Consumption::Missing, Consumption::Invalidated)
    ));
    // A delayed older update cannot increment the revision again.
    assert_eq!(
        service.consume_promo(scope, 1).await.unwrap(),
        Consumption::Ignored
    );
    assert_eq!(
        service.consume_promo(scope, 2).await.unwrap(),
        Consumption::Ignored
    );
    assert_eq!(
        service.consume_promo(scope, 3).await.unwrap(),
        Consumption::Diagnostic
    );
    assert_eq!(
        service.consume_promo(scope, 4).await.unwrap(),
        Consumption::Unsupported
    );
    assert_eq!(
        service.consume_promo(scope, 6).await.unwrap(),
        Consumption::Unsupported
    );
    assert_eq!(
        service.consume_promo(scope, 7).await.unwrap(),
        Consumption::Invalidated
    );
    assert_eq!(
        service.pending_promo_ids(scope, -1, 32).await.unwrap(),
        [4, 6]
    );
    type ConnectionState = (i64, String, i64, bool, bool, bool, Option<i64>);
    let rows: Vec<ConnectionState> = sqlx::query_as(
        "SELECT chat_id,state,revision,verified_until IS NOT NULL,guard_desired,
         autopost_desired,last_membership_update_id FROM public.panda_community_connections
         WHERE bot_id=$1 ORDER BY chat_id DESC",
    )
    .bind(BOT)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            (-42, "suspended".into(), 2, false, true, true, Some(5)),
            (-43, "verified".into(), 1, true, true, true, None),
            (-44, "pending".into(), 2, false, false, false, Some(7))
        ]
    );
    // An uncertain or replayed finish never revives or repeats a completed event.
    assert_eq!(
        service.consume_promo(scope, 5).await.unwrap(),
        Consumption::Missing
    );
    assert_eq!(
        service.commit(&digest, scope, &commit).await,
        Err(InboxError::Conflict)
    );
    sqlx::query("UPDATE public.panda_service_principals SET enabled=false WHERE bot_id=$1")
        .bind(BOT)
        .execute(&pool)
        .await
        .unwrap();
    assert!(service
        .pending_promo_ids(scope, -1, 32)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        service.consume_promo(scope, 4).await.unwrap(),
        Consumption::Missing
    );
    for statement in [
        "DELETE FROM public.panda_inbox WHERE bot_id=$1",
        "DELETE FROM public.panda_community_connections WHERE bot_id=$1",
        "DELETE FROM public.panda_service_principals WHERE bot_id=$1",
        "DELETE FROM public.panda_poll_streams WHERE bot_id=$1",
    ] {
        sqlx::query(statement)
            .bind(BOT)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM public.users WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}
