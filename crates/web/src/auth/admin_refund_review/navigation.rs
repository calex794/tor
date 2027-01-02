//! Typed finance navigation. No arbitrary return URLs.
use crate::pages;
use axum::http::StatusCode;
use std::fmt::Write as _;

#[derive(Clone, Copy)]
pub(crate) enum QueueKind {
    Refund,
    Payout,
}

impl QueueKind {
    fn path(self) -> &'static str {
        match self {
            Self::Refund => "/odmen/finance/refunds",
            Self::Payout => "/odmen/finance/payouts",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Refund => "purchase_id",
            Self::Payout => "user_id",
        }
    }

    fn accepts(self, status: &str) -> bool {
        match self {
            Self::Refund => matches!(
                status,
                "pending" | "processing" | "approved" | "rejected" | "all"
            ),
            Self::Payout => matches!(status, "pending" | "posted" | "rejected" | "all"),
        }
    }
}

pub(crate) fn validate_cursors(before: Option<i64>, after: Option<i64>) -> Result<(), StatusCode> {
    if (before.is_some() && after.is_some())
        || before.is_some_and(|id| id <= 0)
        || after.is_some_and(|id| id <= 0)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(())
}

pub(crate) fn queue_path(
    kind: QueueKind,
    status: &str,
    key: Option<i64>,
    before: Option<i64>,
    after: Option<i64>,
) -> String {
    let mut path = format!("{}?status={status}", kind.path());
    if let Some(id) = before {
        write!(path, "&before={id}").expect("older cursor");
    }
    if let Some(id) = after {
        write!(path, "&after={id}").expect("newer cursor");
    }
    if let Some(id) = key {
        write!(path, "&{}={id}", kind.key()).expect("queue filter");
    }
    path
}

pub(crate) fn return_token(
    status: &str,
    key: Option<i64>,
    before: Option<i64>,
    after: Option<i64>,
) -> String {
    format!(
        "{status}:{}:{}:{}",
        key.unwrap_or(0),
        before.unwrap_or(0),
        after.unwrap_or(0),
    )
}

pub(crate) fn return_field(token: &str) -> String {
    format!(
        r#"<input type="hidden" name="queue_return" value="{}">"#,
        pages::escape_html(token),
    )
}

fn optional_id(raw: &str) -> Result<Option<i64>, StatusCode> {
    if raw == "0" {
        return Ok(None);
    }
    raw.parse::<i64>()
        .ok()
        .filter(|id| *id > 0 && raw.bytes().all(|byte| byte.is_ascii_digit()))
        .map(Some)
        .ok_or(StatusCode::BAD_REQUEST)
}

pub(crate) fn buyer_token(buyer: i64, before: Option<i64>) -> String {
    format!("buyer:{buyer}:{}", before.unwrap_or(0))
}

fn buyer_path(buyer: i64, before: Option<i64>) -> String {
    let mut path = format!("/odmen/finance/refunds/user/{buyer}");
    if let Some(id) = before {
        write!(path, "?before={id}").expect("buyer cursor");
    }
    path
}

fn purchase_return(
    raw: &str,
    expected_buyer: Option<i64>,
) -> Result<String, StatusCode> {
    if let Some(query) = raw.strip_prefix("account:") {
        return super::super::admin_entry::finance_return(query, expected_buyer);
    }
    let mut parts = raw.split(':');
    if parts.next() != Some("buyer") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let buyer = optional_id(parts.next().ok_or(StatusCode::BAD_REQUEST)?)?
        .ok_or(StatusCode::BAD_REQUEST)?;
    let before = optional_id(parts.next().ok_or(StatusCode::BAD_REQUEST)?)?;
    if parts.next().is_some() || expected_buyer.is_some_and(|id| id != buyer) {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(buyer_path(buyer, before))
}

pub(crate) fn prepare_return(
    buyer: i64,
    raw: Option<&str>,
) -> Result<String, StatusCode> {
    match raw {
        None => Ok(buyer_path(buyer, None)),
        Some(raw) => purchase_return(raw, Some(buyer)),
    }
}

/// A validated queue or exact-buyer presentation context can influence only
/// the return destination. It grants no financial authority.
pub(crate) fn return_path(kind: QueueKind, raw: Option<&str>) -> Result<String, StatusCode> {
    let Some(raw) = raw else {
        return Ok(kind.path().to_owned());
    };
    if matches!(kind, QueueKind::Refund)
        && (raw.starts_with("buyer:") || raw.starts_with("account:"))
    {
        return purchase_return(raw, None);
    }
    if raw.len() > 80 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut parts = raw.split(':');
    let status = parts.next().ok_or(StatusCode::BAD_REQUEST)?;
    if !kind.accepts(status) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let key = optional_id(parts.next().ok_or(StatusCode::BAD_REQUEST)?)?;
    let before = optional_id(parts.next().ok_or(StatusCode::BAD_REQUEST)?)?;
    let after = optional_id(parts.next().ok_or(StatusCode::BAD_REQUEST)?)?;
    if parts.next().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    validate_cursors(before, after)?;
    Ok(queue_path(kind, status, key, before, after))
}

pub(crate) fn pagination(
    first: &str,
    previous: Option<&str>,
    next: Option<&str>,
    on_cursor: bool,
) -> String {
    let mut html = String::new();
    if on_cursor || previous.is_some() || next.is_some() {
        html.push_str(r#"<nav class="admin-report-pagination" aria-label="Страницы">"#);
        if on_cursor {
            write!(
                html,
                r#"<a href="{}">Первая страница</a> "#,
                pages::escape_html(first)
            )
            .expect("first page");
        }
        if let Some(path) = previous {
            write!(
                html,
                r#"<a href="{}">Предыдущая страница</a> "#,
                pages::escape_html(path)
            )
            .expect("previous page");
        }
        if let Some(path) = next {
            write!(
                html,
                r#"<a href="{}">Следующая страница</a>"#,
                pages::escape_html(path)
            )
            .expect("next page");
        }
        html.push_str("</nav>");
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_context_is_local_and_typed() {
        let token = return_token("pending", Some(17), Some(9), None);
        assert_eq!(
            return_path(QueueKind::Refund, Some(&token)).unwrap(),
            "/odmen/finance/refunds?status=pending&before=9&purchase_id=17"
        );
        assert_eq!(
            return_path(QueueKind::Payout, Some("all:23:0:8")).unwrap(),
            "/odmen/finance/payouts?status=all&after=8&user_id=23"
        );
        for value in [
            "https://evil.invalid",
            "pending:1:2:3",
            "pending:-1:0:0",
            "pending:1:0:0:5",
            "posted:0:0:0",
        ] {
            assert_eq!(
                return_path(QueueKind::Refund, Some(value)),
                Err(StatusCode::BAD_REQUEST)
            );
        }
        assert_eq!(
            return_path(QueueKind::Payout, None).unwrap(),
            "/odmen/finance/payouts"
        );
    }

    #[test]
    fn purchase_context_is_restricted_to_refunds_and_validated_buyer() {
        let token = buyer_token(42, Some(7));
        assert_eq!(
            return_path(QueueKind::Refund, Some(&token)).unwrap(),
            "/odmen/finance/refunds/user/42?before=7"
        );
        assert_eq!(
            prepare_return(42, None).unwrap(),
            "/odmen/finance/refunds/user/42"
        );
        assert!(prepare_return(43, Some(&token)).is_err());
        assert!(prepare_return(42, Some("pending:17:0:0")).is_err());
        assert!(return_path(QueueKind::Payout, Some(&token)).is_err());
        let account = "account:size=50&user_id=42&tab=finance&purchase_before=7";
        assert_eq!(
            prepare_return(42, Some(account)).unwrap(),
            "/odmen/users?size=50&user_id=42&tab=finance&purchase_before=7"
        );
        assert!(prepare_return(43, Some(account)).is_err());
        assert!(return_path(QueueKind::Refund, Some("account://evil.invalid")).is_err());
        assert!(return_path(QueueKind::Refund, Some("buyer:0:0")).is_err());
    }

    #[test]
    fn cursor_and_paths_preserve_filters() {
        assert_eq!(
            queue_path(QueueKind::Refund, "pending", Some(17), Some(9), None),
            "/odmen/finance/refunds?status=pending&before=9&purchase_id=17"
        );
        assert_eq!(
            queue_path(QueueKind::Payout, "all", Some(23), None, Some(8)),
            "/odmen/finance/payouts?status=all&after=8&user_id=23"
        );
        assert_eq!(validate_cursors(Some(1), Some(2)), Err(StatusCode::BAD_REQUEST));
        assert_eq!(validate_cursors(None, Some(0)), Err(StatusCode::BAD_REQUEST));
        assert!(pagination("/test", None, None, true).contains("Первая страница"));
    }
}
