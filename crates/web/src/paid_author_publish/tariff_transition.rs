//! DROP-U2c2: explicit trusted composition of B owner command and G selected
//! source. No HTTP, scheduler, public reading entitlement or startup caller.
use tor_books::{
    repositories::paid_storage::{ManualTariffChange, PgPaidStorage, ScheduledTariffOpening},
    services::authoring::AuthorError,
};
use tor_contracts::paid_delivery::{DeliveryError, VerifiedChapterSourcePort};
use tor_storage::{
    repositories::paid_delivery::PgSelectedChapterSource, services::provider::PrivateObjectStore,
};

/// The expected snapshot is B-owned, not a deserialized browser object.
/// The concrete G source enforces selected SINGLE/PACK with no fallback.
/// No transaction holds locks across provider I/O; B repeats the full CAS.
pub async fn switch_verified_manual_tariff<S: PrivateObjectStore>(
    books: &PgPaidStorage,
    source: &PgSelectedChapterSource<S>,
    command: ManualTariffChange<'_>,
) -> Result<i64, AuthorError> {
    if let Some(id) = books.replay_manual_tariff(command).await? {
        return Ok(id);
    }
    let expected = command.expected;
    let live = books
        .inspect_owned_tariff_candidate(command.actor, command.book, expected.pinned)
        .await?
        .ok_or(AuthorError::Conflict)?;
    if live != *expected {
        // The same command may have committed between the first receipt
        // lookup and the current snapshot. Never redo a stale transition.
        return books
            .replay_manual_tariff(command)
            .await?
            .ok_or(AuthorError::Conflict);
    }
    let body = source
        .read_verified_chapter(live.pinned, live.encrypted(), &live.plaintext_sha256)
        .await
        .map(zeroize::Zeroizing::new)
        .map_err(map_delivery)?;
    books
        .commit_manual_tariff_after_verified_read(command, body.as_str())
        .await
}

/// Inactive exact text occurrence. No selection, worker or legacy copy.
/// Preflight releases Book/Slot/Cap before reading selected bytes.
pub async fn open_verified_scheduled_tariff<S: PrivateObjectStore>(
    books: &PgPaidStorage,
    source: &PgSelectedChapterSource<S>,
    opening: ScheduledTariffOpening<'_>,
) -> Result<i64, AuthorError> {
    if let Some(id) = books.preflight_scheduled_tariff(opening).await? {
        return Ok(id);
    }
    let old = opening.expected;
    let body = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        source.read_verified_chapter(old.pinned, old.encrypted(), &old.plaintext_sha256),
    )
    .await
    .map_err(|_| AuthorError::Unavailable)?
    .map(zeroize::Zeroizing::new)
    .map_err(map_delivery)?;
    books
        .commit_scheduled_tariff_after_verified_read(opening, body.as_str())
        .await
}

pub(super) fn map_delivery(error: DeliveryError) -> AuthorError {
    match error {
        DeliveryError::Conflict | DeliveryError::Invalid => AuthorError::Conflict,
        DeliveryError::Denied | DeliveryError::Hidden | DeliveryError::Unauthenticated => {
            AuthorError::Forbidden
        }
        DeliveryError::Unavailable | DeliveryError::RateLimited => AuthorError::Unavailable,
    }
}
