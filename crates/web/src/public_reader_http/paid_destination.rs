//! Navigation from the public chapter URL, only after the public metadata
//! check. Private readers independently verify the session and entitlement.
use super::{auth_cookies, AppState};
use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{Redirect, Response},
};
use tor_commerce::repositories::{
    entitlements::PgDirectEntitlements, layer_entitlements::PgReaderEntitlements,
};
use tor_contracts::paid_delivery::{Actor, EntitlementDecision, EntitlementPort, PositiveId};

fn redirect(path: &str) -> Response {
    let mut response = auth_cookies::private_response(Redirect::to(path), &[]);
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

pub(super) async fn resolve(
    state: &AppState,
    digest: Option<&[u8; 32]>,
    chapter: u64,
) -> Result<Option<Response>, StatusCode> {
    let (true, Some(control), Some(digest)) = (
        state.paid_reader_browser_enabled,
        state.follow_control.as_ref(),
        digest,
    ) else {
        return Ok(None);
    };
    let (accounts, _) = control.browser_context();
    let Some(user) = accounts
        .active_session_user(digest)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    else {
        return Ok(None);
    };
    let user_id = PositiveId::new(user).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let id = i64::try_from(chapter).map_err(|_| StatusCode::NOT_FOUND)?;
    let chapter_id = PositiveId::new(id).map_err(|_| StatusCode::NOT_FOUND)?;

    // Prefer the same pinned edition as the buyer's Book page. No version
    // or purchase supplied by the browser is ever used to choose this URL.
    let links = PgDirectEntitlements::new(accounts.pool().clone())
        .readable_purchase_links_for_book_page(user_id, &[id])
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if let Some(link) = links.first() {
        if link.chapter_id != id || link.purchase_id <= 0 || links.len() != 1 {
            return Err(StatusCode::CONFLICT);
        }
        return Ok(Some(redirect(&format!(
            "/read/paid/{chapter}?purchase_id={}",
            link.purchase_id
        ))));
    }

    if std::env::var("TOR_LAYER_READER_ENABLED").as_deref() != Ok("1") {
        return Ok(None);
    }
    // A locked or inconsistent direct purchase must never fall through
    // to Layer. Use D's combined decision before offering that path.
    let decision = PgReaderEntitlements::new(accounts.pool().clone())
        .resolve_entitlement(Actor { user_id }, chapter_id, None)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    match decision {
        EntitlementDecision::Allowed { pinned } if pinned.chapter_id == chapter_id => {
            Ok(Some(redirect(&format!("/read/layer/{chapter}"))))
        }
        EntitlementDecision::Denied { .. } => Ok(None),
        EntitlementDecision::Allowed { .. } => Err(StatusCode::CONFLICT),
    }
}
