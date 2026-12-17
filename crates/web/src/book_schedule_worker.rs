//! S058: bounded chapter and book-level cadence dispatcher. Automatic in a
//! ready authenticated PostgreSQL runtime; never activated by HTTP routes.
//!
//! The worker may decide which due occurrence to attempt, but B remains the
//! sole authority for book ACL, exact edition, release and retry fencing.
use std::env;
use tor_accounts::services::security::generate_session_token;
use tor_books::{
    repositories::postgres::{book_delayed_schedule::BookSlotFrontier, PgAuthoring},
    services::authoring::AuthorError,
};
use tor_web::worker_runtime::{self, Outcome, Worker};

const MAX_BOOK_OCCURRENCES_PER_TICK: usize = 16;

fn selection(
    setting: Option<&str>,
    demo: bool,
    database: bool,
    auth: bool,
) -> Result<(bool, bool), &'static str> {
    let ready = !demo && database && auth;
    match setting {
        None => Ok((ready, false)),
        Some("0") => Ok((false, false)),
        Some("1") if ready => Ok((true, true)),
        Some("1") => Err("S058 worker requires authenticated PostgreSQL runtime"),
        Some(_) => Err("TOR_SCHEDULED_RELEASE_WORKER_ENABLED must be 0 or 1"),
    }
}

pub fn requested(demo: bool) -> Result<(bool, bool), &'static str> {
    let setting = match env::var("TOR_SCHEDULED_RELEASE_WORKER_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("Invalid S058 worker setting"),
    };
    selection(
        setting.as_deref(),
        demo,
        env::var_os("DATABASE_URL").is_some(),
        env::var("TOR_AUTH_ENABLED").as_deref() == Ok("1"),
    )
}

pub fn record_startup(mode: (bool, bool), ready: bool) {
    worker_runtime::record_startup(
        Worker::Schedule,
        env::var("TOR_SCHEDULED_RELEASE_WORKER_ENABLED").as_deref() == Ok("0"),
        mode.0,
        ready,
    );
}

fn ready(probe: Result<(), &'static str>, required: bool) -> Result<bool, &'static str> {
    match probe {
        Ok(()) => Ok(true),
        Err(reason) if required => Err(reason),
        Err(reason) => {
            tracing::warn!(
                reason,
                "automatic S058 worker unavailable; restart after remediation"
            );
            Ok(false)
        }
    }
}

pub struct Pending {
    author: PgAuthoring,
    allow_paid: bool,
}

pub async fn prepare(
    mode: (bool, bool),
    author: PgAuthoring,
    destination_ready: bool,
    allow_paid: bool,
) -> Result<Option<Pending>, &'static str> {
    let (requested, required) = mode;
    if !requested {
        return Ok(None);
    }
    // Preserve legacy explicit operation. A new automatic start in the
    // full S3 build must have its configured FREE publication destination.
    if !required && !destination_ready {
        tracing::warn!("automatic S058 worker requires configured FREE S3 publisher");
        return Ok(None);
    }
    let probe = async {
        author
            .probe_scheduled_releases()
            .await
            .map_err(|_| "S058 scheduled release migration is not applied")?;
        author
            .probe_book_schedule_worker()
            .await
            .map_err(|_| "S058 book-level slot migrations are not applied")?;
        Ok(())
    }
    .await;
    Ok(ready(probe, required)?.then_some(Pending { author, allow_paid }))
}

async fn drain_due_book_slots(
    author: &PgAuthoring,
    allow_paid: bool,
    jitter: bool,
) -> Result<bool, AuthorError> {
    let mut processed = false;
    for _ in 0..MAX_BOOK_OCCURRENCES_PER_TICK {
        // A fresh, unguessable token fences this attempt against a later
        // worker reclaiming the same occurrence after its lease expires.
        let token = generate_session_token();
        let Some(claim) = author
            .claim_due_book_slot_scoped_with_jitter(&token, allow_paid, jitter)
            .await?
        else {
            break;
        };
        processed = true;
        match author
            .bind_book_slot_frontier_scoped(&claim, &token, allow_paid)
            .await?
        {
            BookSlotFrontier::Ready(_) => {
                // This single B transaction commits the published pointer,
                // first-release fact, outbox and the next schedule cursor.
                author
                    .release_bound_book_slot_scoped(&claim, &token, allow_paid)
                    .await?;
            }
            // B already records the terminal outcome. An empty occurrence
            // advances to its next slot; a blocked one remains inspectable
            // without skipping an inaccessible frontier.
            BookSlotFrontier::Empty | BookSlotFrontier::Blocked { .. } => {}
        }
    }
    Ok(processed)
}

/// Start the existing bounded release loop from the authenticated runtime.
pub fn start(pending: Pending) -> tokio::task::JoinHandle<()> {
    let Pending { author, allow_paid } = pending;
    worker_runtime::started(Worker::Schedule);
    println!("TOR S058 scheduled release worker enabled");
    println!("TOR S058 paid schedule release enabled={allow_paid}");
    let jitter = env::var("TOR_SCHEDULE_JITTER_ENABLED").as_deref() == Ok("1");
    println!("TOR S058 schedule jitter enabled={jitter}");
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let cycle = worker_runtime::cycle(Worker::Schedule);
            let mut processed = false;
            let mut failed = false;
            for _ in 0..16 {
                let released = author.process_one_due_scheduled_release().await;
                match released {
                    Ok(Some((_chapter, _outcome))) => processed = true,
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(?error, "S058 worker failed; lease retry pending");
                        failed = true;
                        break;
                    }
                }
            }
            match drain_due_book_slots(&author, allow_paid, jitter).await {
                Ok(value) => processed |= value,
                Err(error) => {
                    failed = true;
                    tracing::warn!(?error, "S058 book-slot worker failed; lease retry pending");
                }
            }
            cycle.finish(if failed {
                Outcome::Failure
            } else if processed {
                Outcome::Progress
            } else {
                Outcome::Idle
            });
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{ready, selection};

    #[test]
    fn automatic_selection_requires_authenticated_postgresql() {
        for demo in [false, true] {
            for database in [false, true] {
                for auth in [false, true] {
                    let available = !demo && database && auth;
                    assert_eq!(
                        selection(None, demo, database, auth),
                        Ok((available, false))
                    );
                    let select = |setting| selection(setting, demo, database, auth);
                    assert_eq!(select(Some("0")), Ok((false, false)));
                    assert_eq!(select(Some("1")).is_ok(), available);
                }
            }
        }
        assert!(selection(Some("yes"), false, true, true).is_err());
    }

    #[test]
    fn missing_schema_is_optional_only_for_automatic_start() {
        assert_eq!(ready(Ok(()), false), Ok(true));
        assert_eq!(ready(Ok(()), true), Ok(true));
        assert_eq!(ready(Err("missing"), false), Ok(false));
        assert_eq!(ready(Err("missing"), true), Err("missing"));
    }
}
