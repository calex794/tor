//! Compose actor-scoped domain projections before storing the ordered IDs.
//! Never evaluate a ranking again on individual pages of an existing snapshot.
use super::AuthState;
use tor_books::services::{
    authoring::AuthorError,
    owned_book_list::{rank_owned_book_metrics, OwnedBookListSpec, OwnedBookSort},
};
use tor_commerce::repositories::creator_finance::PgCreatorFinance;
use tor_reading::repositories::book_stats::PgBookStats;

pub(super) async fn apply(
    state: &AuthState,
    actor: i64,
    spec: &OwnedBookListSpec,
    ids: &mut Vec<i64>,
) -> Result<(), AuthorError> {
    if ids.is_empty() {
        return Ok(());
    }
    let threshold = spec.reserve_threshold();
    if threshold.is_some() || spec.sort == OwnedBookSort::Reserve {
        let values = state
            .authoring
            .workspace_queue_order_keys(actor, ids)
            .await?;
        if !rank_owned_book_metrics(
            ids,
            &values,
            spec.descending,
            threshold,
            spec.sort == OwnedBookSort::Reserve,
        ) {
            return Err(AuthorError::Unavailable);
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    let values = match spec.sort {
        OwnedBookSort::DailyViews => PgBookStats::new(state.accounts.pool().clone())
            .workspace_order_opens(actor, ids)
            .await
            .map_err(|_| AuthorError::Unavailable)?,
        OwnedBookSort::MonthIncome => PgCreatorFinance::new(state.accounts.pool().clone())
            .workspace_order_income(actor, ids)
            .await
            .map_err(|_| AuthorError::Unavailable)?,
        _ => return Ok(()),
    };
    // An active collaborator without a share or their own current earnings
    // has no income key. Unknown sorts last, never as fabricated zero.
    let values = if spec.sort == OwnedBookSort::MonthIncome {
        ids.iter()
            .map(|id| (*id, values.get(id).copied()))
            .collect()
    } else {
        values
            .into_iter()
            .map(|(id, value)| (id, Some(value)))
            .collect()
    };
    if !rank_owned_book_metrics(ids, &values, spec.descending, None, true) {
        return Err(AuthorError::Unavailable);
    }
    Ok(())
}
