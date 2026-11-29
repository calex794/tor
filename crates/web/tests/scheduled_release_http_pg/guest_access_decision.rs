//! PG acceptance for the canonical guest/session decision, without rollout.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg,
};
use std::num::NonZeroU32;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::postgres::PgAuthoring;
use tor_reading::repositories::{
    demand::DemandError,
    postgres::{CurrentFreeDecision, CurrentFreeText},
    PgContinuationDemand, PgReader, PgReadingProgress, PgReadingSync,
};
use tor_reading::services::{progress::ReadingPlace, sync::SyncError};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_current_free_decision_checks_policy_and_live_session() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let reader = PgReader::new(pool.clone());
    let accounts = PgAccounts::from_pool(pool.clone());
    let sync = PgReadingSync::new(pool.clone());
    let progress = PgReadingProgress::new(pool.clone());
    let demand = PgContinuationDemand::new(pool);
    // Keep the rollout fence closed and avoid producing prefix jobs here.
    pg(
        &url,
        &format!("UPDATE books SET guest_policy_revision=0 WHERE id={book}"),
    );
    let saved = publish(&author, owner, book, 11, 'a', "Exact current FREE source").await;
    let expected = CurrentFreeDecision {
        book_id: book as u64,
        chapter_id: saved.chapter_id as u64,
        version_id: saved.version_id as u64,
        policy_revision: 0,
        text: CurrentFreeText::FullOpen,
    };
    assert_eq!(
        reader
            .current_free_decision(expected.chapter_id, None)
            .await
            .unwrap(),
        Some(expected)
    );
    assert_eq!(reader.current_free_decision(0, None).await.unwrap(), None);

    let token = generate_session_token();
    let digest = session_token_digest(&token);
    let account = accounts
        .register_with_session(
            &format!("guest-decision-{book}@tor-ci.example"),
            "Guest decision reader",
            &hash_password("GuestDecisionCI2026").unwrap(),
            &digest,
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let digest_sql = format!("decode('{}','hex')", hex::encode(digest));
    let restricted = |tier: &str, session: &str| {
        pg(
            &url,
            &format!(
                "SELECT coalesce(auth_read_free_decision(
                    'login_preview',10,20::smallint,1,11,'{tier}',{session}
                 ),'denied')"
            ),
        )
    };
    assert_eq!(restricted("basic", "NULL"), "guest_excerpt");
    assert_eq!(restricted("basic", &digest_sql), "full_restricted");
    assert_eq!(
        restricted("basic", "decode(repeat('00',32),'hex')"),
        "guest_excerpt"
    );
    assert_eq!(restricted("adult", "NULL"), "denied");
    assert_eq!(restricted("adult", &digest_sql), "denied");
    assert_eq!(restricted("pro_adult", &digest_sql), "denied");
    assert_eq!(restricted("unknown", &digest_sql), "denied");
    let place = ReadingPlace {
        block_index: 1,
        char_offset: 5,
    };
    assert!(matches!(
        sync.save_free_for_session(
            owner,
            saved.chapter_id,
            saved.version_id,
            place,
            0,
            Some(&digest),
        )
        .await,
        Err(SyncError::NotFound)
    ));
    let receipt = sync
        .save_free_for_session(
            account,
            saved.chapter_id,
            saved.version_id,
            place,
            0,
            Some(&digest),
        )
        .await
        .unwrap();
    assert_eq!(receipt.revision, 1);
    // A partial position cannot create a continuation event.
    assert_eq!(
        demand
            .record_verified_continuation_for_session(
                account,
                book,
                saved.chapter_id,
                Some(&digest),
            )
            .await,
        Err(DemandError::NotEligible)
    );
    let receipt = sync
        .save_free_for_session(
            account,
            saved.chapter_id,
            saved.version_id,
            ReadingPlace {
                block_index: 1,
                char_offset: "Exact current FREE source".encode_utf16().count() as i32,
            },
            receipt.revision,
            Some(&digest),
        )
        .await
        .unwrap();
    demand
        .record_verified_continuation_for_session(account, book, saved.chapter_id, Some(&digest))
        .await
        .unwrap();
    assert_eq!(
        demand
            .record_verified_continuation_for_session(
                owner,
                book,
                saved.chapter_id,
                Some(&digest),
            )
            .await,
        Err(DemandError::NotEligible)
    );
    assert_eq!(
        pg(
            &url,
            "SELECT count(*) FROM (VALUES
               ('open',0,20,0,300,'full'),
               ('login_preview',10,10,1,10,'full'),
               ('login_preview',10,20,1,11,'excerpt'),
               ('login_preview',10,30,1,300,'excerpt'),
               ('login_preview',0,50,1,1,'excerpt'),
               ('login_preview',10,15,1,11,NULL),
               ('login_preview',10,20,-1,11,NULL),
               ('login_preview',-1,20,1,11,NULL),
               ('open',0,20,0,0,NULL),
               ('unknown',10,20,1,11,NULL)
             ) AS cases(mode,n,percent,rev,number,want)
             WHERE auth_read_guest_extent(mode,n,percent::smallint,rev::bigint,number)
                   IS NOT DISTINCT FROM want"
        ),
        "10"
    );
    pg(
        &url,
        &format!("UPDATE users SET adult_enabled=TRUE WHERE id={account}"),
    );
    assert_eq!(restricted("adult", &digest_sql), "full_restricted");
    pg(
        &url,
        &format!("UPDATE sessions SET revoked_at=clock_timestamp() WHERE token_hash={digest_sql}"),
    );
    assert_eq!(restricted("basic", &digest_sql), "guest_excerpt");
    assert_eq!(
        demand
            .record_verified_continuation_for_session(
                account,
                book,
                saved.chapter_id,
                Some(&digest),
            )
            .await,
        Err(DemandError::NotEligible)
    );
    let later = ReadingPlace {
        block_index: 1,
        char_offset: 10,
    };
    assert!(matches!(
        sync.save_free_for_session(
            account,
            saved.chapter_id,
            saved.version_id,
            later,
            receipt.revision,
            Some(&digest),
        )
        .await,
        Err(SyncError::NotFound)
    ));
    assert!(progress
        .save_position_for_session(
            account,
            saved.chapter_id,
            saved.version_id,
            later,
            Some(&digest),
        )
        .await
        .is_err());
    assert_eq!(restricted("adult", &digest_sql), "denied");

    // The metadata decision must retain hard denials independently of policy.
    pg(
        &url,
        &format!(
            "UPDATE chapters SET admin_hold=TRUE WHERE id={}",
            saved.chapter_id
        ),
    );
    assert_eq!(
        reader
            .current_free_decision(expected.chapter_id, Some(&digest))
            .await
            .unwrap(),
        None
    );
}
