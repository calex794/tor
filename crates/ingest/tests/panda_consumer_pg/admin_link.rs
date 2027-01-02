//! Durable encrypted event -> exact challenge evidence, never a binding.
use serde_json::{json, Value};
use sqlx::PgPool;
use tor_ingest::{
    domain::{
        panda_admin_link::LinkConsumption,
        panda_admin_test::Target,
        panda_inbox::{credential_digest, Scope},
    },
    repositories::panda_inbox::PgPandaInbox,
    services::panda_inbox::{EnvelopeKey, PandaInbox},
};

const BOT: i64 = 77999114;
const CHAT: i64 = 77999115;

fn message(id: i64, chat: i64, date: i64, text: &str) -> Value {
    json!({
        "update_id": id,
        "message": {
            "message_id": id, "date": date,
            "chat": {"id": chat, "type": "private"},
            "from": {"id": chat, "is_bot": false},
            "text": text
        }
    })
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL /tor_ci"]
async fn admin_link_consumes_exact_private_events_in_order_without_granting_rights() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci"), "disposable database required");
    let pool = PgPool::connect(&url).await.unwrap();
    let service_digest = credential_digest(&"a".repeat(43)).unwrap();
    let session_digest = credential_digest(&"b".repeat(43)).unwrap();
    let token = "c".repeat(43);
    let challenge_digest = credential_digest(&token).unwrap();
    let target = Target::new(BOT, CHAT).unwrap();
    let scope = Scope::new(BOT, "admin", "test").unwrap();
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO public.users(email_normalized,display_name,password_hash)
         VALUES('admin-link-consumer@example.invalid','Fixture','$argon2id$fixture') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO public.account_roles(user_id,role,is_active)
         VALUES($1,'administrator',true)",
    )
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO public.sessions(token_hash,user_id,expires_at)
         VALUES($1,$2,clock_timestamp()+interval '1 hour')",
    )
    .bind(session_digest.as_slice())
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO public.panda_poll_streams(bot_id,profile,stage,enabled)
         VALUES($1,'admin','test',true)",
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
    .bind(service_digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    let challenge: String =
        sqlx::query_scalar("SELECT public.panda_admin_test_issue_link($1,$2,$3)::text")
            .bind(BOT)
            .bind(challenge_digest.as_slice())
            .bind(session_digest.as_slice())
            .fetch_one(&pool)
            .await
            .unwrap();
    let date: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
            .fetch_one(&pool)
            .await
            .unwrap();
    let attach = format!("/start panda_link_{token}");
    let confirm = format!("/confirm_link {token}");
    let mut forwarded = message(3, CHAT, date, &attach);
    forwarded["message"]["forward_origin"] = json!({"type": "user"});
    let service = PandaInbox::new(
        PgPandaInbox::new(pool.clone()),
        EnvelopeKey::new([7; 32]).unwrap(),
    );
    let claim = json!({"bot_id": BOT, "profile": "admin", "stage": "test"});
    let cursor = service.claim(&service_digest, scope, &claim).await.unwrap();
    let mut commit = claim;
    commit["generation"] = json!(cursor.generation);
    commit["offset"] = json!(cursor.offset);
    commit["updates"] = json!([
        message(1, CHAT, date, &confirm),
        message(2, CHAT + 1, date, &attach),
        forwarded,
        message(4, CHAT, date - 60, &attach),
        message(5, CHAT, date, &attach),
        message(6, CHAT, date, &attach),
        message(7, CHAT, date, &confirm),
        message(8, CHAT, date, &confirm),
        message(9, CHAT, date, "unrelated")
    ]);
    assert_eq!(
        service
            .commit(&service_digest, scope, &commit)
            .await
            .unwrap()
            .offset,
        10
    );
    assert_eq!(
        service.pending_admin_link_ids(target, -1, 2).await.unwrap(),
        [1, 2]
    );
    let envelope: Vec<u8> = sqlx::query_scalar(
        "SELECT envelope FROM public.panda_inbox WHERE bot_id=$1 AND update_id=5",
    )
    .bind(BOT)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!envelope
        .windows(token.len())
        .any(|window| window == token.as_bytes()));
    assert_eq!(
        service.consume_admin_link(target, 1).await.unwrap(),
        LinkConsumption::Ignored
    );
    for id in [2, 3] {
        assert_eq!(
            service.consume_admin_link(target, id).await.unwrap(),
            LinkConsumption::Unsupported
        );
    }
    assert_eq!(
        service.consume_admin_link(target, 4).await.unwrap(),
        LinkConsumption::Ignored
    );
    let (a, b) = tokio::join!(
        service.consume_admin_link(target, 5),
        service.consume_admin_link(target, 5)
    );
    assert!(matches!(
        (a.unwrap(), b.unwrap()),
        (LinkConsumption::Attached, LinkConsumption::Missing)
            | (LinkConsumption::Missing, LinkConsumption::Attached)
    ));
    assert_eq!(
        service.consume_admin_link(target, 6).await.unwrap(),
        LinkConsumption::Ignored
    );
    let state: (i64, Option<i64>, bool) = sqlx::query_as(
        "SELECT admin_test_attached_update_id,admin_test_confirmed_update_id,
                bot_confirmed_at IS NOT NULL
         FROM public.panda_link_challenges WHERE id=$1::text::uuid",
    )
    .bind(&challenge)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, (5, None, false));
    // A full page of unrelated events cannot starve the later confirmation.
    assert!(service.scan_admin_links(target, -1, 33).await.is_err());
    let after = service.scan_admin_links(target, -1, 2).await.unwrap();
    assert_eq!(after, 3);
    let next = service.scan_admin_links(target, after, 1).await.unwrap();
    assert_eq!(next, 7);
    assert_eq!(
        service.consume_admin_link(target, 7).await.unwrap(),
        LinkConsumption::Missing
    );
    assert_eq!(
        service.consume_admin_link(target, 8).await.unwrap(),
        LinkConsumption::Ignored
    );
    let state: (i64, i64, bool, bool) = sqlx::query_as(
        "SELECT admin_test_attached_update_id,admin_test_confirmed_update_id,
                bot_confirmed_at IS NOT NULL,consumed_at IS NULL
         FROM public.panda_link_challenges WHERE id=$1::text::uuid",
    )
    .bind(&challenge)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, (5, 7, true, true));
    let bindings: i64 =
        sqlx::query_scalar("SELECT count(*) FROM public.panda_identity_bindings WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(bindings, 0);
    assert_eq!(
        service
            .pending_admin_link_ids(target, -1, 32)
            .await
            .unwrap(),
        [2, 3, 9]
    );
    assert_eq!(service.scan_admin_links(target, next, 2).await.unwrap(), -1);
    assert_eq!(service.scan_admin_links(target, -1, 2).await.unwrap(), 3);
    sqlx::query("UPDATE public.panda_service_principals SET enabled=false WHERE bot_id=$1")
        .bind(BOT)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        service.consume_admin_link(target, 9).await.unwrap(),
        LinkConsumption::Missing
    );
    for statement in [
        "DELETE FROM public.panda_inbox WHERE bot_id=$1",
        "DELETE FROM public.panda_link_challenges WHERE bot_id=$1",
        "DELETE FROM public.panda_service_principals WHERE bot_id=$1",
        "DELETE FROM public.panda_poll_streams WHERE bot_id=$1",
    ] {
        sqlx::query(statement)
            .bind(BOT)
            .execute(&pool)
            .await
            .unwrap();
    }
    for statement in [
        "DELETE FROM public.sessions WHERE user_id=$1",
        "DELETE FROM public.account_roles WHERE user_id=$1",
        "DELETE FROM public.users WHERE id=$1",
    ] {
        sqlx::query(statement)
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
    }
    pool.close().await;
}
