//! Exact-buyer purchase history. The existing refund command endpoints own
//! preparation, approval, rejection, password verification and money movement.
use super::registry::Lookup;
use crate::auth::AuthState;
use axum::http::StatusCode;
use tor_commerce::repositories::admin_support_refunds::{PgSupportRefunds, SupportRefundError};

pub(super) async fn render(
    state: &AuthState,
    digest: &[u8; 32],
    query: &Lookup,
    target: i64,
    csrf: &str,
) -> Result<String, StatusCode> {
    let before = query.purchase_cursor()?;
    let store = PgSupportRefunds::new(state.accounts.pool().clone());
    let detail = tokio::time::timeout(
        std::time::Duration::from_millis(1500),
        store.user_purchases(digest, target, before),
    )
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .map_err(|error| match error {
            SupportRefundError::Invalid => StatusCode::BAD_REQUEST,
            SupportRefundError::Forbidden => StatusCode::FORBIDDEN,
            SupportRefundError::NotFound => StatusCode::NOT_FOUND,
            SupportRefundError::Conflict => StatusCode::CONFLICT,
            SupportRefundError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })?
        .ok_or(StatusCode::NOT_FOUND)?;
    if detail.user.id != target {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let path = query.finance_path(target, before);
    let account_query = path
        .strip_prefix("/odmen/users?")
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let token = format!("account:{account_query}");
    let next_prefix = format!("{}&purchase_before=", query.finance_path(target, None));
    let cards = crate::auth::admin_refund_review::account_purchase_cards(
        state,
        &detail,
        csrf,
        &next_prefix,
        &token,
    );
    Ok(format!(
        r#"<section class="admin-user-finance"><h2>Покупки глав</h2><p><a href="/odmen/finance/refunds?tab=history&amp;user_id={target}">История финансовых решений пользователя</a></p>{cards}<p><a href="/odmen/finance/refunds">Общая очередь возвратов</a></p></section>"#
    ))
}
