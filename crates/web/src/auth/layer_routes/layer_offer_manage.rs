//! S031: owner-only explicit price publication; never an automatic charge.
use super::{deny, layer_books, session_user, AuthState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::post,
    Router,
};
use serde::Deserialize;
use tor_commerce::{repositories::layers::PgLayers, services::layers::LayerService};
use tor_contracts::paid_delivery::PositiveId;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OfferForm {
    expected_version_id: i64,
    expected_offer_id: i64,
    price_rub: Option<String>,
    price_pc: Option<String>,
    term_kind: String,
    confirm_pricing: Option<String>,
    confirm_lifetime: Option<String>,
    csrf_token: Option<String>,
}

pub(super) fn routes() -> Router<AuthState> {
    Router::new().route("/me/layers/{layer_id}/offer", post(publish))
}

/// Keep the legacy decimal offer contract, including its original size limit.
fn exact_minor(raw: &str) -> Option<i64> {
    let input = raw.trim();
    if input.is_empty() || input.len() > 18 {
        return None;
    }
    crate::pc_amount::parse_pc(input)
        .ok()
        .filter(|&amount| amount > 0)
}

fn submitted_price(legacy: Option<&str>, pc: Option<&str>) -> Option<i64> {
    match (legacy, pc) {
        (Some(value), None) | (None, Some(value)) => exact_minor(value),
        _ => None,
    }
}

pub(super) async fn publish(
    State(state): State<AuthState>,
    Path(raw_layer): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<OfferForm>,
) -> Response {
    if !layer_books::enabled() {
        return deny(StatusCode::NOT_FOUND);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let (Ok(actor), Ok(layer), Ok(expected_version), Some(price_minor)) = (
        PositiveId::new(actor),
        PositiveId::new(raw_layer),
        PositiveId::new(form.expected_version_id),
        submitted_price(form.price_rub.as_deref(), form.price_pc.as_deref()),
    ) else {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    };
    let expected_offer = if form.expected_offer_id == 0 {
        None
    } else {
        match PositiveId::new(form.expected_offer_id) {
            Ok(offer) => Some(offer),
            Err(_) => return deny(StatusCode::UNPROCESSABLE_ENTITY),
        }
    };
    let lifetime = match form.term_kind.as_str() {
        "prepaid_30d" => false,
        "lifetime" => true,
        _ => return deny(StatusCode::UNPROCESSABLE_ENTITY),
    };
    if form.confirm_pricing.as_deref() != Some("yes")
        || (lifetime && form.confirm_lifetime.as_deref() != Some("yes"))
    {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let service = LayerService::new(PgLayers::new(state.accounts.pool().clone()));
    let offered = service
        .offer_if_current(
            actor,
            layer,
            expected_version,
            expected_offer,
            price_minor,
            lifetime,
        )
        .await;
    match offered {
        Ok(_) => private_response(Redirect::to(&format!("/me/layers/{raw_layer}/books")), &[]),
        Err(error) => deny(layer_books::status(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d_05_owner_offer_price_rejects_ambiguous_units() {
        assert_eq!(submitted_price(Some("149,50"), None), Some(14950));
        assert_eq!(submitted_price(None, Some("149,50")), Some(14950));
        assert_eq!(submitted_price(Some("149,50"), Some("149,50")), None);
        assert_eq!(submitted_price(None, None), None);
    }

    #[test]
    fn d_05_owner_offer_price_is_exact_pc() {
        for (raw, expected) in [
            ("149", Some(14900)),
            ("0,01", Some(1)),
            ("149,99", Some(14999)),
            ("149.9", Some(14990)),
            ("  1,00  ", Some(100)),
            ("0", None),
            ("0,00", None),
            ("-1", None),
            ("+1", None),
            ("1.001", None),
            ("1,2,3", None),
            ("1.", None),
            (".10", None),
            ("NaN", None),
            ("92233720368547758,08", None),
        ] {
            assert_eq!(exact_minor(raw), expected, "bad exact PC price {raw:?}");
        }
    }
}
