//! PG acceptance: checkpoint survives a replacement repository and a lost lease.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg,
};
use tor_books::repositories::{
    guest_prefix::{GuestPrefixCheckpointOutcome, PgGuestPrefix},
    postgres::PgAuthoring,
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_checkpoint_claim_resume_and_restart_pass() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let prefix = PgGuestPrefix::new(pool.clone());
    prefix.probe_sweep_checkpoint().await.unwrap();
    prefix.probe_preparation_schema().await.unwrap();
    pg(
        &url,
        &format!("UPDATE books SET guest_policy_revision=0 WHERE id={book}"),
    );
    let source = "Visible beginning. The private tail belongs only to the full chapter.";
    let saved = publish(&author, owner, book, 7, 'a', source).await;
    pg(
        &url,
        &format!(
            "UPDATE books SET guest_policy_revision=1 WHERE id={book};
             UPDATE guest_prefix_sweep_checkpoint SET book_id={},policy_revision=0,
                 after_chapter_no=0,lease_until=NULL,next_step_at=clock_timestamp()
             WHERE singleton",
            book - 1
        ),
    );
    let (first, second) = tokio::join!(
        prefix.checkpoint_sweep_step(),
        prefix.checkpoint_sweep_step()
    );
    let results = [first.unwrap(), second.unwrap()];
    assert!(results.contains(&GuestPrefixCheckpointOutcome::Idle));
    assert!(results.contains(&GuestPrefixCheckpointOutcome::Advanced {
        enqueued: 0,
        pass_complete: false,
    }));
    assert_eq!(
        pg(
            &url,
            "SELECT book_id::text || ':' || policy_revision::text || ':' ||
                    after_chapter_no::text FROM guest_prefix_sweep_checkpoint WHERE singleton"
        ),
        format!("{book}:1:0")
    );
    // A replacement process must not touch an unexpired claim.
    pg(
        &url,
        "UPDATE guest_prefix_sweep_checkpoint SET next_step_at=clock_timestamp(),
             lease_until=clock_timestamp()+interval '30 seconds' WHERE singleton",
    );
    let restarted = PgGuestPrefix::new(pool);
    assert_eq!(
        restarted.checkpoint_sweep_step().await.unwrap(),
        GuestPrefixCheckpointOutcome::Idle
    );
    pg(
        &url,
        "UPDATE guest_prefix_sweep_checkpoint
         SET lease_until=clock_timestamp()-interval '1 second' WHERE singleton",
    );
    assert_eq!(
        restarted.checkpoint_sweep_step().await.unwrap(),
        GuestPrefixCheckpointOutcome::Advanced {
            enqueued: 1,
            pass_complete: false,
        }
    );
    assert_eq!(
        pg(
            &url,
            "SELECT book_id::text || ':' || policy_revision::text || ':' ||
                    after_chapter_no::text FROM guest_prefix_sweep_checkpoint WHERE singleton"
        ),
        format!("{book}:0:0")
    );
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={};
             UPDATE guest_prefix_sweep_checkpoint SET book_id=9223372036854775807,
                 next_step_at=clock_timestamp() WHERE singleton",
            saved.chapter_id
        ),
    );
    assert_eq!(
        restarted.checkpoint_sweep_step().await.unwrap(),
        GuestPrefixCheckpointOutcome::Advanced {
            enqueued: 0,
            pass_complete: true,
        }
    );
    assert_eq!(
        restarted.checkpoint_sweep_step().await.unwrap(),
        GuestPrefixCheckpointOutcome::Idle
    );
    assert_eq!(
        pg(
            &url,
            "SELECT book_id::text || ':' || policy_revision::text || ':' ||
                    after_chapter_no::text FROM guest_prefix_sweep_checkpoint WHERE singleton"
        ),
        "0:0:0"
    );
}
