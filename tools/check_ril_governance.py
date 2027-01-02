#!/usr/bin/env python3
"""RIL-08: fail-closed static mapping of every Axum route to its guard evidence.

This is a source-level regression alarm, NOT an authorization proof. It is
paired with real PostgreSQL/browser tests; it must never grant access.
The JSON inventory is bound to exact handler names and source locations.
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
INVENTORY = Path("docs/contracts/ril-route-guards-v1.json")
METHODS = r"get|post|put|patch|delete|head|options|trace"
POLICIES = {"panda_inbox", "admin_book_creation", "admin_system_mail", "postbox_relay", "admin_editorial", "observation", "recovery", "public", "deny", "entry", "csrf_only", "session", "scoped", "owner", "token", "operator", "administrator", "admin_reader", "admin_mail", "admin_refund", "admin_refund_prepare", "admin_refund_approve", "admin_refund_reject", "admin_payout", "admin_share_reports", "admin_book_reports", "admin_comment_appeals", "admin_paid_comment_reports", "admin_paid_comment_appeals", "admin_free_comment_reports", "admin_free_comment_appeals", "support_requester", "support_admin", "admin_outbox_retry", "admin_g09", "admin_surprises", "admin_s3_connection", "admin_session_management", "admin_traffic_readonly", "admin_seo_rollout"}
WRITES = {"POST", "PUT", "PATCH", "DELETE"}
PROTECTED = {"admin_book_creation", "admin_editorial", "session", "scoped", "owner", "administrator", "admin_reader", "admin_mail", "admin_refund", "admin_refund_prepare", "admin_refund_approve", "admin_refund_reject", "admin_payout", "admin_share_reports", "admin_book_reports", "admin_comment_appeals", "admin_paid_comment_reports", "admin_paid_comment_appeals", "admin_free_comment_reports", "admin_free_comment_appeals", "support_admin", "admin_outbox_retry", "admin_g09", "admin_surprises", "admin_s3_connection", "admin_session_management", "admin_traffic_readonly", "admin_seo_rollout"}
ADMIN_MAIL_HANDLERS = {
    ("GET", "/odmen/mail", "admin_mail::index"): "users",
    ("GET", "/odmen/mail/users/{user_id}", "admin_mail::user"): "mailbox",
    ("GET", "/odmen/mail/{id}", "admin_mail::conversation"): "messages",
    ("GET", "/odmen/mail/groups", "admin_mail::groups"): "groups",
    ("GET", "/odmen/mail/groups/{id}", "admin_mail::group"): "group",
    ("GET", "/odmen/mail/book-rooms", "admin_mail::book_rooms"): "book_rooms",
    ("GET", "/odmen/mail/book-rooms/{id}", "admin_mail::book_room"): "book_room",
}
SURPRISE_ADMIN_HANDLERS = {
    ("GET", "/odmen/surprises", "page"),
    ("POST", "/odmen/surprises/policy", "policy"),
    ("POST", "/odmen/surprises/create", "create"),
    ("POST", "/odmen/surprises/{id}/state", "set_state"),
}
SUPPORT_ADMIN_HANDLERS = {
    ("GET", "/odmen/support", "index"),
    ("GET", "/odmen/support/{id}", "page"),
    ("GET", "/odmen/support/{id}/messages", "messages"),
    ("POST", "/odmen/support/{id}/messages", "submit"),
    ("POST", "/odmen/support/{id}/read", "mark_read"),
    ("POST", "/odmen/support/{id}/close", "close"),
    ("POST", "/odmen/support/{id}/reopen", "reopen"),
}
SUPPORT_REQUESTER_HANDLERS = {
    ("GET", "/support", "page"),
    ("GET", "/support/widget", "widget"),
    ("GET", "/support/messages", "messages"),
    ("POST", "/support/messages", "submit"),
    ("GET", "/api/v1/support/tickets", "widget"),
    ("POST", "/api/v1/support/tickets", "json_submit"),
}

# These exact compatibility bindings cannot mutate an analytics scope any more.
# They keep their existing policies; 410 is not an alternative authorization path.
RETIRED_COLLECTION_ROUTES = {
    ("POST", "/me/behavior", "crates/web/src/auth.rs", "behavior_consent::set_behavior_consent"): "session",
    ("POST", "/me/recommendations/consent", "crates/web/src/recommendation_http/mod.rs", "pages::consent"): "scoped",
    ("POST", "/me/recommendations/flow-consent", "crates/web/src/recommendation_http/mod.rs", "pages::consent"): "scoped",
    ("POST", "/api/v1/recommendations/impressions", "crates/web/src/recommendation_http/mod.rs", "api::impressions"): "scoped",
    ("POST", "/api/v1/recommendations/activate", "crates/web/src/recommendation_http/mod.rs", "api::activate"): "scoped",
    ("POST", "/api/v1/discovery/activate", "crates/web/src/recommendation_http/mod.rs", "organic::activate"): "scoped",
    ("GET", "/api/v1/odmen/recommendations/quality", "crates/web/src/recommendation_http/mod.rs", "admin::quality"): "administrator",
    ("POST", "/api/v1/odmen/recommendations/control", "crates/web/src/recommendation_http/mod.rs", "admin::control"): "administrator",
    ("POST", "/odmen/recommendations/manage", "crates/web/src/recommendation_http/mod.rs", "admin::form_control"): "administrator",
}

SCOPE_CALLS = {
    "consent", "set_consent", "set_flow_consent", "set_feedback", "hidden_books", "impressions", "activate",
    "activate_organic",
    "list_books", "continue_reading", "free_state", "save_free",
    "archived_free_state", "save_archived_free",
    "purchased_state", "purchased_body_for_validation", "save_purchased",
    "own_ratings", "set_rating", "visible_free_summary", "thank_visible_free",
    "visible_summary", "set_like",
    "purchased_s3_completion_state", "complete_purchased_s3",
    "saved_place", "saved_state", "save_position", "add_book", "remove_book",
    "pinned_free_chapter", "pinned_free_chapters", "saved_archive_chapters", "saved_archive_toc_window", "purchased_only_books",
    "purchased_s3_completion_state", "complete_purchased_s3",
    "set_ril_behavior_consent", "readable_purchases", "confirm_edition", "mixed_book_toc_window",
    "mixed_book_toc_window_at_revision", "layer_toc_window", "layer_toc_window_at_revision",
    # D-05: this helper checks the historical paid term and exact frozen
    # FREE edition. The grant invokes it before and after S3 signing.
    "authorized_free_source", "authorized_pack_plan",
    "record_verified_continuation", "follow", "unfollow", "set_read_state",
    "save_rating", "add_comment", "delete_comment",
    "delivery_preference", "set_delivery_preference",
    "issue_proof", "confirm_opt_in", "revoke",
    "active_role", "create_free", "create_free_with_source", "create_paid",
    "manageable_related_books", "find_related_candidates", "add_related_book", "remove_related_book",
    "manageable_project_status", "update_project_status", "update_project_details",
    "owned_book_titles", "update_book_titles",
    "manageable_origin_metadata", "update_origin_metadata",
    "manageable_book_description", "update_book_description",
    "manageable_book_source_links", "update_book_source_links",
    "manageable_lifecycle", "update_lifecycle",
    "manageable_access_level", "verified_upgrade_book_access_level",
    "moderation_books", "moderation_overdue_inbox",
    "moderate_book_hold", "moderate_book_visibility",
    "moderate_book_hold_with_reason", "moderate_book_visibility_with_reason",
    "moderation_pending_deletions", "moderation_pending_deletions_filtered",
    "moderation_pending_deletions_with_access_level",
    "moderation_pending_deletions_with_wait_age", "moderate_ordinary_deletion",
    "pending_count", "pending", "pending_filtered", "pending_with_access_level",
    "pending_with_wait_age",
    "preview", "decide", "private_history",
    "moderation_registration_pending_count", "moderation_registration_queue",
    "moderation_registration_queue_filtered", "moderation_registration_queue_with_access_level",
    "moderation_registration_queue_with_wait_age",
    "moderate_book_registration", "private_book_registration_approver",
    "mailbox", "messages", "send", "send_html", "send_to_peer", "start", "inbox", "receiver_action",
    "send_unkeyed", "set_block", "request", "remove", "request_once",
}
OWNER_CALLS = {
    "recommendation_settings", "update_recommendation_settings",
    "list_owned_books", "create_owned_book", "owned_book", "owner_registration_status",
    "owner_book_view", "ordinary_deletion_view", "advance_ordinary_deletion",
    "owned_book_is_public", "list_owned_chapters",
    "owned_unpublished_free_chapter", "pending_free_chapter",
    "edit_unpublished_free_chapter", "release_queue_head",
    "schedule_pending_free_chapter", "cancel_scheduled_free_chapter",
    "release_book",
    "list_books", "book", "list_chapters", "chapter", "create_book", "update_book", "create_chapter", "update_chapter",

    "status_for_owner", "latest_active_for_owner", "cancel_source_for_owner",
    "owned_layers", "addable_books", "current_books", "owner_offer_state",
    "owner_view", "owner_can_upload",
    "package_sale_page", "set_package_paid_mode",
    "add_book", "remove_book_if_current", "create_once",
    "update_metadata_if_current", "offer_if_current", "delete_owned_collection",
}
FUNC = re.compile(
    r"(?m)^(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([a-zA-Z_]\w*)\s*\("
)
CALL = re.compile(rf"(?<!\w)(?:routing::)?({METHODS})\s*\(\s*([\w:]+)")
REGISTRATION = re.compile(r"\.route\s*\(")


def _production(source: str) -> str:
    return source.split("#[cfg(test)]", 1)[0]


def _route_calls(source: str, file: str) -> tuple[list[dict[str, str]], list[str]]:
    entries: list[dict[str, str]] = []
    issues = []
    for found in REGISTRATION.finditer(_production(source)):
        at = found.end()
        depth, quoted, escaped = 1, False, False
        i = at
        while i < len(source) and depth:
            c = source[i]
            i += 1
            if quoted:
                if escaped:
                    escaped = False
                elif c == "\\":
                    escaped = True
                elif c == '"':
                    quoted = False
            elif c == '"':
                quoted = True
            elif c == "(":
                depth += 1
            elif c == ")":
                depth -= 1
        if depth:
            issues.append(f"{file}: unterminated route registration")
            continue
        args = re.match(r'\s*"([^"\n]+)"\s*,(.*)\Z', source[at:i - 1], re.S)
        if not args:
            issues.append(f"{file}: dynamic route registration needs explicit audit")
            continue
        template, declaration = args.groups()
        found_methods = list(CALL.finditer(declaration))
        if not found_methods:
            issues.append(f"{file}: no literal method/handler for {template}")
        for match in found_methods:
            entries.append({
                "source": file,
                "template": template,
                "method": match.group(1).upper(),
                "handler": match.group(2),
            })
    return entries, issues


def _strip_comments(code: str) -> str:
    code = re.sub(r"/\*[\s\S]*?\*/", "", code)
    return "\n".join(
        "" if line.lstrip().startswith("//") else line.split(" //", 1)[0]
        for line in code.splitlines()
    )


def _functions(code: str) -> dict[str, str]:
    source = _production(code)
    spans = list(FUNC.finditer(source))
    return {
        item.group(1): _strip_comments(source[item.start():spans[i + 1].start()
                         if i + 1 < len(spans) else len(source)])
        for i, item in enumerate(spans)
    }


def _layer_asset_binding(entry: dict[str, str]) -> bool:
    return (
        entry.get("source") == "crates/web/src/free_reader_http.rs"
        and (entry.get("method"), entry.get("template"), entry.get("handler"))
        == ("POST", "/api/v1/reader/layer/free/{id}/assets/{version}/{asset}",
            "layer_archive::asset::image")
    )


def _handler_file(root: Path, entry: dict[str, str]) -> Path:
    source = root / entry["source"]
    handler = entry["handler"]
    if "::" not in handler:
        return source
    module, _ = handler.rsplit("::", 1)
    # BR-060: only the two reviewed archive progress handlers may delegate
    # from the private archive router to its sibling sync_actions module.
    # Retain fail-closed resolution for all other nested handlers.
    if (source == root / "crates/web/src/auth/saved_free_chapters.rs"
            and handler in {
                "super::sync_actions::get_archived_free",
                "super::sync_actions::put_archived_free",
            }):
        return source.parent / "sync_actions.rs"
    # Only these reviewed nested handlers may share the existing live-admin gate.
    if (source == root / "crates/web/src/recommendation_http/mod.rs"
            and handler in {"admin::contextual::page", "admin::contextual::status",
                            "admin::contextual::control", "admin::contextual::form"}):
        return source.parent / "admin/contextual.rs"
    if (source == root / "crates/web/src/recommendation_http/mod.rs"
            and handler == "admin::shelf::page"):
        return source.parent / "admin/shelf.rs"
    if _layer_asset_binding(entry):
        return source.parent / "free_reader_http/layer_archive/asset.rs"
    # All current registrations use one same-crate module prefix.
    if "::" in module:
        return root / "__unsupported_nested_handler__"
    if (source == root / "crates/web/src/auth.rs"
            and handler == "session_security::logout"):
        return source.parent / "auth/session_security.rs"
    if source == root / "crates/web/src/auth/settings_routes.rs":
        # This router explicitly imports sibling account handlers with super::.
        allowed = {"profile_http", "notification_settings", "password_reset", "password_change", "session_security", "email_confirmation"}
        if module not in allowed:
            return root / "__unsupported_account_handler__"
        return source.parent / f"{module}.rs"
    if source == root / "crates/web/src/auth/layer_storefront.rs":
        return (source.parent / "layer_checkout_api.rs"
                if module == "layer_checkout_api"
                else root / "__unsupported_layer_handler__")
    if source == root / "crates/web/src/auth/book_shares.rs" and module == "admin_reports":
        return source.parent / "book_share_reports.rs"
    if source == root / "crates/web/src/auth/book_shares.rs" and module == "content_reports":
        return source.parent / "book_content_reports.rs"
    if source == root / "crates/web/src/auth/book_shares.rs" and module == "comment_appeals":
        return source.parent / "book_comment_appeals.rs"
    if source == root / "crates/web/src/auth/book_shares.rs" and module == "paid_comment_reviews":
        return source.parent / "book_paid_comment_reviews.rs"
    if source == root / "crates/web/src/auth/book_shares.rs" and module == "free_comment_reports":
        return source.parent / "book_free_comment_reports.rs"
    if source == root / "crates/web/src/auth/book_shares.rs" and module == "free_comment_reviews":
        return source.parent / "book_free_comment_reviews.rs"
    if source == root / "crates/web/src/auth/book_shares.rs" and module == "free_comment_appeals":
        return source.parent / "book_free_comment_appeals.rs"
    if source == root / "crates/web/src/auth/book_shares.rs" and module == "paid_comment_appeals":
        return source.parent / "book_paid_comment_appeals.rs"
    if source == root / "crates/web/src/auth/admin_mail_routes.rs":
        # The extracted member route wiring keeps the exact original handlers
        # and policies; permit only these explicitly reviewed sibling modules.
        allowed = {"admin_mail", "mail", "mail_api", "group_mail", "book_rooms"}
        return (source.parent / f"{module}.rs"
                if module in allowed
                else root / "__unsupported_admin_mail_handler__")
    if source == root / "crates/web/src/auth/referral_routes.rs":
        # Only these three sibling handlers may be bound through the F-09 router.
        allowed = {"referral_alias", "referral_capture", "referral_dashboard"}
        if module not in allowed:
            return root / "__unsupported_referral_handler__"
        return source.parent / f"{module}.rs"
    if source.name in {"lib.rs", "mod.rs"}:
        return source.parent / f"{module}.rs"
    return source.with_suffix("") / f"{module}.rs"


# REUSE-02A is restricted to these two registered JSON grant endpoints.
def _paid_grant_auth_binding(entry: dict[str, str]) -> bool:
    return (
        entry.get("source") == "crates/web/src/paid_grants_http.rs"
        and (entry.get("method"), entry.get("template"), entry.get("handler")) in {
            ("POST", "/api/v1/reader/chapters/{chapter_id}/delivery-grants", "chapter_grants::grant"),
            ("POST", "/api/v1/reader/chapters/{chapter_id}/assets/{object_id}/delivery-grants", "asset_grants::grant_asset"),
        }
    )


def _paid_grant_auth_proof(body: str, helper: str) -> bool:
    # The reviewed gate must be the first action of the handler and return
    # immediately on every failed authentication. Check the live helper's
    # complete fail-closed sequence rather than accepting its name or a
    # policy label. Whitespace and comments do not constitute evidence.
    caller = re.sub(r"\s+", "", body).partition("->Response{")[2]
    if not caller.startswith(
        "let(session,actor)=matchsuper::request_auth::authenticate_grant(&state,&headers).await{"
        "Ok(authenticated)=>authenticated,Err(status)=>returndeny(status),};"
    ):
        return False
    implementation = re.sub(r"\s+", "", helper).partition("->Result<(String,i64),StatusCode>{")[2]
    return implementation == (
        "letsession=state.cookies.session_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;"
        "letactor=matchstate.accounts.active_session_user(&session_token_digest(&session)).await{"
        "Ok(Some(actor))=>actor,Ok(None)=>returnErr(StatusCode::UNAUTHORIZED),"
        "Err(_)=>returnErr(StatusCode::SERVICE_UNAVAILABLE),};"
        "ifheaders.get(header::ORIGIN).and_then(|v|v.to_str().ok())"
        "!=Some(state.cookies.origin.as_str())||!state.cookies.same_origin(headers)"
        '||!headers.get("x-csrf-token").and_then(|v|v.to_str().ok())'
        ".is_some_and(|csrf|state.cookies.valid_csrf(headers,csrf)){"
        "returnErr(StatusCode::FORBIDDEN);}Ok((session,actor))}"
    )


def _with_known_helpers(body: str, functions: dict[str, str]) -> str:
    # Explicit delegation, not arbitrary source file scanning: proof disappears
    # when the handler stops invoking its trusted shared helper.
    # Private ranking handlers delegate trusted session and CSRF to explicit
    # local helpers; never trust a descriptive policy row alone.
    for helper in ("write", "csrf", "change_choice", "resume", "actor", "csrf_valid", "owner", "load", "administrator", "form_allowed"):
        if re.search(rf"(?<!\w){helper}\s*\(", body) and helper in functions:
            body += "\n" + functions[helper]
    return body


# REUSE-02B: only the reviewed S049 browser routes import this parent helper.
S049_SHARED_SESSION_POLICIES = {
    ("GET", "/books/{id}/report", "content_reports::form"): "scoped",
    ("POST", "/books/{id}/report", "content_reports::submit"): "scoped",
    ("GET", "/odmen/book-reports", "content_reports::queue"): "admin_book_reports",
    ("POST", "/odmen/book-reports/{report_id}/decision", "content_reports::decide"): "admin_book_reports",
    ("GET", "/me/comment-appeals", "comment_appeals::author_page"): "scoped",
    ("POST", "/me/comment-appeals/{hide_event_id}", "comment_appeals::submit"): "scoped",
    ("GET", "/odmen/book-comment-appeals", "comment_appeals::queue"): "admin_comment_appeals",
    ("POST", "/odmen/book-comment-appeals/{appeal_id}/decision", "comment_appeals::decide"): "admin_comment_appeals",
    ("GET", "/odmen/paid-comment-reports", "paid_comment_reviews::queue"): "admin_paid_comment_reports",
    ("POST", "/odmen/paid-comment-reports/{report_id}/decision", "paid_comment_reviews::decide"): "admin_paid_comment_reports",
    ("GET", "/me/paid-comment-appeals", "paid_comment_appeals::author_page"): "scoped",
    ("POST", "/me/paid-comment-appeals/{hide_event_id}", "paid_comment_appeals::submit"): "scoped",
    ("GET", "/odmen/paid-comment-appeals", "paid_comment_appeals::queue"): "admin_paid_comment_appeals",
    ("POST", "/odmen/paid-comment-appeals/{appeal_id}/decision", "paid_comment_appeals::decide"): "admin_paid_comment_appeals",
    ("GET", "/reader/{chapter_id}/comments/{comment_id}/report", "free_comment_reports::form"): "scoped",
    ("POST", "/reader/{chapter_id}/comments/{comment_id}/report", "free_comment_reports::submit"): "scoped",
    ("GET", "/odmen/free-comment-reports", "free_comment_reviews::queue"): "admin_free_comment_reports",
    ("POST", "/odmen/free-comment-reports/{report_id}/decision", "free_comment_reviews::decide"): "admin_free_comment_reports",
    ("GET", "/me/free-comment-appeals", "free_comment_appeals::author_page"): "scoped",
    ("POST", "/me/free-comment-appeals/{hide_event_id}", "free_comment_appeals::submit"): "scoped",
    ("GET", "/odmen/free-comment-appeals", "free_comment_appeals::queue"): "admin_free_comment_appeals",
    ("POST", "/odmen/free-comment-appeals/{appeal_id}/decision", "free_comment_appeals::decide"): "admin_free_comment_appeals",
}


def _s049_shared_session_policy(entry: dict[str, str]) -> str | None:
    if entry.get("source") != "crates/web/src/auth/book_shares.rs":
        return None
    return S049_SHARED_SESSION_POLICIES.get(
        (entry.get("method"), entry.get("template"), entry.get("handler"))
    )


def _s049_shared_session_proof(entry: dict[str, str], body: str, helper: str) -> bool:
    # A POST must still reject CSRF first; unlike the paid JSON grants,
    # these historical HTML forms retain their existing denial precedence.
    caller = re.sub(r"\s+", "", body).partition("->Response{")[2]
    if entry["method"] == "POST":
        csrf = (
            "if!s.cookies.same_origin(&headers)||"
            "!s.cookies.valid_csrf(&headers,&form.csrf_token){"
            "returndeny(StatusCode::FORBIDDEN);}"
        )
        if not caller.startswith(csrf):
            return False
        caller = caller[len(csrf):]
    call = (
        r"letdigest=matchsession_user\(&s,&headers\)\.await\{"
        r"Ok\(digest\)=>digest,Err\((code|error)\)=>returndeny\(\1\),\};"
    )
    if not re.match(call, caller):
        return False
    implementation = re.sub(r"\s+", "", helper).partition("->Result<[u8;32],StatusCode>{")[2]
    return implementation == (
        "lettoken=s.cookies.session_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;"
        "letdigest=session_token_digest(&token);"
        "s.accounts.active_session_user(&digest).await"
        ".map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?.ok_or(StatusCode::UNAUTHORIZED)?;"
        "Ok(digest)}"
    )


def _contains_scoped_call(body: str, names: set[str]) -> bool:
    for name in names:
        if re.search(rf"\b{name}\s*\(\s*(?:actor_id|actor|user_id)\b", body):
            return True
    return False



def _retired_policy(entry: dict[str, str]) -> str | None:
    key = tuple(entry.get(field, "") for field in ("method", "template", "source", "handler"))
    return RETIRED_COLLECTION_ROUTES.get(key)


def _retired_no_write(body: str, evidence: str, functions: dict[str, str]) -> bool:
    # The only successful branch is the common zero-argument private 410 helper.
    # Ordinary A/CSRF/role checks still run below in _verify, including failures.
    if "crate::recommendation_http::retired()" in body:
        terminal = re.search(
            r"match\s+session_user\(&state,\s*&headers\)\.await\s*\{\s*"
            r"Ok\(Some\(_\)\)\s*=>\s*crate::recommendation_http::retired\(\),\s*"
            r"Ok\(None\)\s*=>\s*deny\(StatusCode::UNAUTHORIZED\),\s*"
            r"Err\(status\)\s*=>\s*deny\(status\),?\s*\}\s*\}\s*$",
            body,
        )
        max_awaits = 1
    else:
        terminal = re.search(r"(?<!\w)(?:api::)?retired\(\)\s*\}\s*$", body)
        rejection = re.search(
            r"if\s+let\s+Err\(status\)\s*=\s*(?:api::)?actor"
            r"\(&state,\s*&headers\)\.await\s*\{\s*return\s+deny\(status\);\s*\}",
            body,
        )
        if rejection is None:
            return False
        max_awaits = 2
    helper = functions.get("__retired_response", "")
    if not (
        terminal
        and re.search(r"fn\s+retired\(\)\s*->\s*Response", helper)
        and "StatusCode::GONE" in helper
        and 'code: "COLLECTION_RETIRED"' in helper
        and "private_response(" in helper
        and '"x-robots-tag"' in helper
        and '"noindex, nofollow"' in helper
    ):
        return False
    # Input validation is allowed; analytics reads/writes, task spawn, and extra
    # asynchronous work are not. This is a narrow source alarm, paired with PG.
    forbidden = (
        r"\b(?:sqlx|Pg\w+|tokio)::|"
        r"\.\s*(?:store|publishing|recommendations|visits|funnel|pool)\b|"
        r"\.\s*(?:set_\w+|issue_\w+|record\w*|capture\w*|accept\w*|"
        r"tick\w*|execute|query\w*|begin|commit|rollback|spawn)\s*\("
    )
    if re.search(forbidden, evidence):
        return False
    return len(re.findall(r"\.\s*await\b", evidence)) <= max_awaits


def _audience_returns_are_bounded(body: str) -> bool:
    # All three branches share one unconditional live guard and request budget.
    # A guarded global/book read must not hide a bypass in the group branch.
    guard = re.search(
        r"\)\s*->\s*Response\s*\{\s*"
        r"let\s+deadline\s*=\s*Instant::now\(\)\s*\+\s*Duration::from_millis\(950\);\s*"
        r"match\s+timeout_at\(deadline,\s*administrator\(&state,\s*&headers\)\)\.await\s*\{\s*"
        r"Ok\(Ok\(\(\)\)\)\s*=>\s*\{\s*\}\s*"
        r"Ok\(Err\(status\)\)\s*=>\s*return\s+secure\(status\),\s*"
        r"Err\(_\)\s*=>\s*return\s+secure\(StatusCode::SERVICE_UNAVAILABLE\),?\s*\}",
        body,
    )
    if guard is None or len(re.findall(r"\blet\s+(?:mut\s+)?deadline\b", body)) != 1:
        return False
    for method, arguments in (
        ("returns_report", r"days"),
        ("book_returns_report", r"book,\s*days"),
        ("group_book_returns_report", r"&group_query"),
    ):
        calls = list(re.finditer(rf"\.{method}\s*\(", body))
        bounded = re.search(
            rf"timeout_at\(\s*deadline,\s*state\.returns\.{method}"
            rf"\(\s*{arguments}\s*\)\s*,?\s*\)\s*\.await",
            body,
        )
        if len(calls) != 1 or bounded is None or bounded.start() < guard.end():
            return False
    return True


def _audience_funnel_is_bounded(body: str) -> bool:
    guard = re.search(
        r"\)\s*->\s*Response\s*\{\s*"
        r"let\s+deadline\s*=\s*Instant::now\(\)\s*\+\s*Duration::from_millis\(950\);\s*"
        r"match\s+timeout_at\(deadline,\s*administrator\(&state,\s*&headers\)\)\.await\s*\{\s*"
        r"Ok\(Ok\(\(\)\)\)\s*=>\s*\{\s*\}\s*"
        r"Ok\(Err\(status\)\)\s*=>\s*return\s+secure\(status\),\s*"
        r"Err\(_\)\s*=>\s*return\s+secure\(StatusCode::SERVICE_UNAVAILABLE\),?\s*\}",
        body,
    )
    bounded = re.search(
        r"timeout_at\(\s*deadline,\s*state\.funnel\.report\(\s*days\s*\)\s*,?\s*\)\s*\.await",
        body,
    )
    return bool(
        guard and bounded and bounded.start() > guard.end()
        and len(re.findall(r"\blet\s+(?:mut\s+)?deadline\b", body)) == 1
        and len(re.findall(r"\.report\s*\(", body)) == 1
        and all(re.match(r"\s*secure\s*\(", body[returned.end():])
                for returned in re.finditer(r"\breturn\b", body))
        and re.search(r"\bsecure\(\(.*\)\)\s*\}\s*$", body, re.DOTALL)
    )


# MAIL-01: exact route bindings, not general administrator or token exceptions.
SYSTEM_MAIL_ADMIN = {
    ("GET", "/odmen/system-mail", "crates/web/src/auth/admin_mail_cost/mod.rs", "page"): ".admin_view(&digest)",
    ("POST", "/odmen/system-mail", "crates/web/src/auth/admin_mail_cost/mod.rs", "save"): ".admin_save_limits(&digest,",
    ("POST", "/odmen/system-mail/stop", "crates/web/src/auth/admin_mail_cost/mod.rs", "stop"): ".admin_stop(&digest)",
    ("POST", "/odmen/system-mail/reconcile", "crates/web/src/auth/admin_mail_cost/mod.rs", "reconcile"): ".admin_reconcile_month(&digest,",
    ("POST", "/odmen/system-mail/profile", "crates/web/src/auth/admin_mail_cost/mod.rs", "save_profile"): ".admin_save_candidate(&digest,",
    ("POST", "/odmen/system-mail/probe", "crates/web/src/auth/admin_mail_cost/mod.rs", "probe_profile"): ".admin_load_candidate(&digest,",
    ("POST", "/odmen/system-mail/activation/review", "crates/web/src/auth/admin_mail_cost/mod.rs", "activation::review"): ".admin_review_candidate(&digest)",
    ("POST", "/odmen/system-mail/activation/confirm", "crates/web/src/auth/admin_mail_cost/mod.rs", "activation::confirm"): ".admin_review_candidate(&digest)",
}
POSTBOX_RELAY = (
    "POST", "/internal/mail/postbox-feedback",
    "crates/web/src/auth/postbox_feedback.rs", "receive",
)


# Panda is a separate, default-off service listener, not a browser session.
PANDA_INBOX_ROUTES = {
    ("POST", "/internal/panda/v1/inbox/claim", "crates/web/src/panda_inbox_http.rs", "claim"): "false",
    ("POST", "/internal/panda/v1/inbox/commit", "crates/web/src/panda_inbox_http.rs", "commit"): "true",
}


def _panda_inbox_policy(entry: dict[str, str], body: str,
                        functions: dict[str, str], root: Path) -> list[str] | None:
    binding = tuple(entry[field] for field in ("method", "template", "source", "handler"))
    label = f'{entry["method"]} {entry["template"]} [{entry["handler"]}]'
    if binding not in PANDA_INBOX_ROUTES:
        return [f"{label}: Panda policy reserved for exact private inbox bindings"] if entry["policy"] == "panda_inbox" else None

    def compact(source: str) -> str:
        return re.sub(r"\s+", "", _strip_comments(_production(source)))

    def read(path: str) -> str:
        try:
            return compact((root / path).read_text(encoding="utf-8"))
        except OSError:
            return ""

    def ordered(code: str, *markers: str) -> bool:
        cursor = 0
        for marker in markers:
            position = code.find(compact(marker), cursor)
            if position < 0:
                return False
            cursor = position + len(compact(marker))
        return True

    mode = PANDA_INBOX_ROUTES[binding]
    handler = compact(body)
    http = compact(functions.get("handle", ""))
    router = compact(functions.get("private_router", ""))
    service = read("crates/ingest/src/services/panda_inbox.rs")
    repo = read("crates/ingest/src/repositories/panda_inbox.rs")
    runtime = read("crates/web/src/flow_runtime/panda.rs")
    site = read("crates/web/src/lib.rs")
    guarded = (
        entry["policy"] == "panda_inbox"
        and handler.endswith(f"{{handle(state,request,{mode}).await}}")
        and "Semaphore::new(2)" in router
        and ordered(http,
            "state.permits.try_acquire()", "return StatusCode::SERVICE_UNAVAILABLE.into_response()",
            "tokio::time::timeout(Duration::from_secs(4)", "get_all(header::AUTHORIZATION).iter().count() != 1",
            "return Err(InboxError::Unauthorized)", '.strip_prefix("Bearer ")',
            ".ok_or(InboxError::Unauthorized)?", "credential_digest(key)?",
            "state.service.authenticate(&digest).await?", "to_bytes(request.into_body(), limit)",
            "serde_json::from_slice(&bytes)", "state.service.commit(&digest, principal, &body).await?",
            "state.service.claim(&digest, principal, &body).await?")
        and "ifcommit{MAX_HTTP_BODY}else{1024}" in http
        and "Ok(Err(InboxError::Unauthorized))=>StatusCode::UNAUTHORIZED.into_response()" in http
        and ordered(service, "pub async fn claim(", "if Scope::parse(body)? != principal",
            "return Err(InboxError::Unauthorized)", "self.repository.claim(digest, principal).await")
        and ordered(service, "pub async fn commit(", "if cursor.scope != principal",
            "return Err(InboxError::Unauthorized)", "updates.len() > MAX_UPDATES",
            "self.key.seal(principal, id, &payload)?", ".commit(digest, cursor, &ids, &envelopes)")
        and "WHEREp.enabledANDp.credential_sha256=$1" in repo
        and "FORSHAREOFp" in repo
        and ordered(repo, "async fn fenced_principal(", "FOR SHARE OF p",
            "if scope(row)? != expected", "return Err(InboxError::Unauthorized)")
        and ordered(repo, "pub async fn claim(", "Self::fenced_principal(&mut tx, digest, expected).await?",
            "public.panda_claim_poll", "tx.commit().await")
        and ordered(repo, "pub async fn commit(", "Self::fenced_principal(&mut tx, digest, cursor.scope).await?",
            "public.panda_commit_poll", "tx.commit().await")
        and ordered(runtime, 'std::env::var("TOR_PANDA_INBOX_ENABLED")', 'Ok("0")', "return Ok(None)",
            'Ok("1")', 'std::env::var("TOR_AUTH_ENABLED")', '!= Ok("1")',
            "UnixListener::bind(&path)", "Permissions::from_mode(0o660)",
            "crate::panda_inbox_http::private_router(service)", "axum::serve(listener, app)")
        and "panda_inbox_http::private_router" not in site
    )
    return [] if guarded else [f"{label}: Panda inbox missing private listener, bounded bearer guard or transactional scope fence"]


def _system_mail_key(entry: dict[str, str]) -> tuple[str, str, str, str]:
    return tuple(entry.get(field, "") for field in ("method", "template", "source", "handler"))


def _mail_probe_guard(helper: str) -> bool:
    probe = re.sub(r"\s+", "", _functions(helper).get("probe_candidate", ""))
    return probe == (
        "pub(super)asyncfnprobe_candidate(master:&ProfileMasterKey,candidate:&SealedProfile,)"
        "->Result<(),StatusCode>{"
        "letsecrets=master.open(candidate).map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;"
        "letcredentials=PostboxCredentials::new(secrets.access().into(),secrets.secret().into())"
        ".map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;"
        "lettransport=PostboxTransport::new(candidate.identity().sender())"
        ".map_err(|_|StatusCode::SERVICE_UNAVAILABLE)?;"
        "transport.probe(&credentials).await.map_err(|_|StatusCode::BAD_GATEWAY)?;Ok(())}"
    )


def _system_mail_policy(entry: dict[str, str], body: str,
                        functions: dict[str, str]) -> list[str] | None:
    key = _system_mail_key(entry)
    policy = entry["policy"]
    label = f'{entry["method"]} {entry["template"]} [{entry["handler"]}]'
    if key not in SYSTEM_MAIL_ADMIN and key != POSTBOX_RELAY:
        if policy in {"admin_system_mail", "postbox_relay"}:
            return [f"{label}: mail policy is reserved for exact reviewed routes"]
        return None

    if key in SYSTEM_MAIL_ADMIN:
        op = SYSTEM_MAIL_ADMIN[key]
        operator = functions.get("operator", "")
        csrf = functions.get("valid_csrf", "")
        repo = functions.get("__mail_cost_repository", "")
        guarded = all(marker in body for marker in (
            "match operator(&state, &headers).await",
            "Err(error) => return deny(error)",
            op,
        )) and body.index("operator(&state, &headers)") < body.index(op)
        live = all(marker in operator for marker in (
            ".session_token(headers)", "session_token_digest(&token)",
            ".session_actor(&digest)", "if !actor.administrator",
            "return Err(StatusCode::NOT_FOUND)", "ok_or(StatusCode::NOT_FOUND)",
        ))
        store = all(marker in repo for marker in (
            "operator(&mut tx, digest).await?", "lock_guard(&mut tx).await?",
            "r.role='administrator' AND r.is_active", "s.revoked_at IS NULL",
            "s.expires_at>clock_timestamp()", "u.account_state='active'",
            "FOR SHARE OF s,u,r", "mail_send_budget_guard",
            "INSERT INTO mail_cost_admin_audit", "WHERE singleton AND revision=$7",
            "enabled: old.enabled", "enabled: false", "tx.commit().await?",
        ))
        if entry["handler"] == "reconcile":
            reconciliation = functions.get("__mail_month_reconciliation", "")
            store = store and all(marker in reconciliation for marker in (
                "operator(&mut tx, digest).await?", "lock_guard(&mut tx).await?",
                "revision(&mut tx).await? != expected_revision",
                "snapshot.limits.enabled || snapshot.boundary_pause",
                "next.reserved_attempts < previous.reserved_attempts",
                "next.reserved_attempts < known", "WHERE singleton AND NOT enabled",
                "INSERT INTO mail_cost_month_reconciliation_audit", "tx.commit().await?",
            ))
        if entry["handler"] in {"save_profile", "probe_profile"}:
            profile = functions.get("__mail_profile_repository", "")
            helper = functions.get("__mail_profile_http", "")
            store = store and all(marker in profile for marker in (
                "operator(&mut tx, digest).await?", "stopped(&mut tx).await?",
                "r.role='administrator' AND r.is_active", "FOR SHARE OF u,r",
                "revoked_at IS NULL AND expires_at>clock_timestamp() FOR UPDATE",
                "mail_send_budget_guard WHERE singleton FOR UPDATE",
                "SELECT enabled FROM mail_cost_policy WHERE singleton", "if enabled {",
            ))
            guarded = guarded and "|| !profile::secure_origin(&state)" in body
            guarded = guarded and all(marker in helper for marker in (
                "state.cookies.secure", 'uri.scheme_str() == Some("http")',
                'matches!(uri.host(), Some("127.0.0.1" | "localhost"))',
            ))
            # Follow the exact reviewed HTTP wrapper into the shared runtime
            # loader. Environment names in unrelated code are not evidence.
            wrapper = _functions(helper).get("master_key", "")
            loader = _functions(functions.get("__mail_profile_runtime", "")).get(
                "profile_master_key", ""
            )
            wrapper = re.sub(r"\s+", "", wrapper)
            loader = re.sub(r"\s+", "", loader.split("#[cfg(", 1)[0])
            guarded = guarded and "match profile::master_key()" in body and (
                wrapper == (
                    "pub(super)fnmaster_key()->Result<ProfileMasterKey,StatusCode>{"
                    "crate::flow_runtime::mail::profile_master_key()"
                    ".map_err(|_|StatusCode::SERVICE_UNAVAILABLE)}"
                )
                and loader == (
                    "pub(crate)fnprofile_master_key()->Result<ProfileMasterKey,&'staticstr>{"
                    'letunavailable="Postboxprofilemasterkeyunavailable";'
                    'letversion=std::env::var("TOR_POSTBOX_PROFILE_KEY_VERSION")'
                    '.map_err(|_|unavailable)?.parse::<i32>().map_err(|_|unavailable)?;'
                    'letencoded=Zeroizing::new(std::env::var("TOR_POSTBOX_PROFILE_MASTER_KEY")'
                    '.map_err(|_|unavailable)?);'
                    'ProfileMasterKey::from_base64(version,&encoded).map_err(|_|unavailable)}'
                )
            )
            if entry["handler"] == "save_profile":
                guarded = guarded and all(marker in body for marker in (
                    "permit_auth_attempt(&attempt_key, 6, 600)", "verify_password_for_step_up(&password, &hash)",
                    "master.seal(identity, next_revision, &secrets)",
                    ".issue_administrator_postbox_step_up(", "&candidate.intent_digest()",
                )) and body.index("verify_password_for_step_up(") < body.index(".issue_administrator_postbox_step_up(") < body.index(op)
                store = store and all(marker in profile for marker in (
                    "step_up_used_at IS NULL", "step_up_payload_digest=$6",
                    "POSTBOX_PROFILE_STEP_UP_SCOPE", "INSERT INTO mail_postbox_profile_audit",
                    "WHERE singleton AND revision=$7",
                ))
            else:
                guarded = guarded and all(marker in body for marker in (
                    "permit_auth_attempt(&attempt_key, 3, 60)",
                    "profile::probe_candidate(&master, &candidate).await",
                    "admin_confirm_probe(&digest, &candidate)",
                )) and body.index(op) < body.index("profile::probe_candidate(") < body.index("admin_confirm_probe(")
                guarded = guarded and _mail_probe_guard(helper)
                store = store and all(marker in profile for marker in (
                    "AND revision=$1 AND identity_id=$2 AND sender=$3",
                    "AND key_version=$4 AND nonce=$5 AND ciphertext=$6",
                ))
        if entry["handler"] in {"activation::review", "activation::confirm"}:
            profile = functions.get("__mail_profile_repository", "")
            helper = functions.get("__mail_profile_http", "")
            activation = functions.get("__mail_activation_repository", "")
            launch = functions.get("__mail_launch_repository", "")
            runtime = re.sub(r"\s+", "", functions.get("__mail_profile_runtime", ""))
            compact = re.sub(r"\s+", "", body)
            scope = re.sub(r"\s+", "", functions.get("scope_for", ""))
            test_repo = re.sub(r"\s+", "", functions.get("__mail_test_repository", ""))
            sender = re.sub(r"\s+", "", functions.get("__mail_test_sender", ""))
            guarded = guarded and all(marker in scope for marker in (
                "matchmode{ActivationMode::Dispatch=>Ok(LaunchScope::Dispatch),",
                "ActivationMode::OperatorTest=>{",
                "control.test_recipient().ok_or(StatusCode::SERVICE_UNAVAILABLE)?",
                "launch.admin_test_actor(digest,recipient).await.map_err(profile::status)?",
                "Ok(LaunchScope::OperatorTest(actor))",
            )) and all(marker in test_repo for marker in (
                "letactor=operator(&muttx,digest).await?;",
                "exact_recipient(&muttx,actor,allowlisted_recipient).await?;",
                "SELECTemail_normalizedFROMusersWHEREid=$1ANDaccount_state='active'",
                "||recipient!=allowlisted_recipient",
                "returnErr(ProfileError::Forbidden)",
            )) and all(marker in runtime for marker in (
                'std::env::var("TOR_MAIL_OPERATOR_TEST_RECIPIENT")',
                "letrecipient=validate_test_recipient(value)?;",
                "delivery_address(&value).ok().as_deref()!=Some(value.as_str())",
                "self.test.as_ref().map(|test|test.recipient.as_str())",
                "self.fence.authorize_operator_test(snapshot,actor,session)",
                "test.sender.run(grant).await",
            )) and all(marker in sender for marker in (
                "self.fence.precheck_operator_test(grant,&before)",
                ".reserve_operator_test(grant,&self.allowlisted_recipient,&self.signer)",
                "self.fence.consume_operator_test_start(start)",
                "connection.submit(message).await",
            ))
            guarded = guarded and all(marker in body for marker in (
                "|| !profile::secure_origin(&state)",
                "let Some(Extension(control)) = control else",
                "return deny(StatusCode::SERVICE_UNAVAILABLE)",
                "PgMailLaunch::new(state.accounts.pool().clone())",
            ))
            guarded = guarded and all(marker in helper for marker in (
                "state.cookies.secure", 'uri.scheme_str() == Some("http")',
                'matches!(uri.host(), Some("127.0.0.1" | "localhost"))',
            ))
            guarded = guarded and (
                "pub(crate)fnfence(&self)->&LaunchFence{&self.fence}" in runtime
                and "fence:Arc<LaunchFence>" in runtime
            )
            store = store and all(marker in profile for marker in (
                "r.role='administrator' AND r.is_active", "FOR SHARE OF u,r",
                "revoked_at IS NULL AND expires_at>clock_timestamp() FOR UPDATE",
            )) and all(marker in activation for marker in (
                "operator(&mut tx, digest).await?", "lock_guard(&mut tx).await?",
                "snapshot.ready_for_review()", "candidate.intent_digest() != snapshot.profile_digest()",
                "current != intent.reviewed", "step_up_used_at IS NULL",
                "step_up_payload_digest=$6", "MAIL_ACTIVATION_STEP_UP_SCOPE",
                "WHERE singleton AND NOT enabled AND revision=$2",
                "INSERT INTO mail_launch_activation_audit", "tx.commit().await?",
            )) and "mail_send_budget_guard WHERE singleton FOR UPDATE" in launch
            if entry["handler"] == "activation::review":
                guarded = guarded and (
                    "snapshot.policy_revision()!=form.revision" in compact
                    and "letscope=matchscope_for(&launch,&control,&digest,form.mode).await" in compact
                    and "control.fence().begin_review(&snapshot,scope,digest)" in compact
                    and compact.index(".admin_review_candidate(") < compact.index("scope_for(") < compact.index(".begin_review(")
                    and ".admin_activate(" not in compact
                    and ".admin_activate_with_delivery(" not in compact
                    and ".complete_activation(" not in compact
                    and ".run_operator_test(" not in compact
                )
            else:
                sequence = (
                    ".admin_review_candidate(&digest).await",
                    "scope_for(&launch,&control,&digest,form.mode).await",
                    ".precheck_review(&challenge,&digest,&snapshot,scope,&evidence)",
                    "control.delivery_proof(code.as_str())",
                    ".admin_check_dispatch_delivery(&digest,&snapshot,proof).await",
                    "verify_password_for_step_up(&password,&hash)",
                    "profile::probe_candidate(&master,&candidate).await",
                    ".admin_review_candidate(&digest).await",
                    "matchscope_for(&launch,&control,&digest,form.mode).await",
                    ".confirm_review(",
                    ".issue_administrator_mail_activation_step_up(",
                    ".admin_activate_with_delivery(&digest,&proof,&intent,delivery).await",
                    ".snapshot().await",
                    ".complete_activation(intent,&active)",
                    "matchscope{LaunchScope::Dispatch=>",
                    "LaunchScope::OperatorTest(actor)=>{",
                    "control.run_operator_test(&active,actor,&digest).await",
                )
                cursor = 0
                for marker in sequence:
                    index = compact.find(marker, cursor)
                    if index < 0:
                        guarded = False
                        break
                    cursor = index + len(marker)
                guarded = guarded and all(marker in compact for marker in (
                    'form.reviewed!="yes"', 'LaunchScope::Dispatch',
                    "Ok(value)ifvalue==scope=>{}",
                    "Ok(_)=>returndeny(StatusCode::CONFLICT)",
                    "permit_auth_attempt(&attempt_key,6,600)",
                    "permit_auth_attempt(&probe_key,3,60)",
                    'session_token_digest(&format!("mail:postbox-probe:{actor}"))',
                    "fresh!=snapshot||fresh_candidate.intent_digest()!=candidate.intent_digest()",
                    "&candidate.intent_digest()", "&intent.proof_digest()",
                    "matchprofile::master_key()",
                )) and _mail_probe_guard(helper)
                activation_guard = re.sub(r"\s+", "", activation)
                delivery_repo = re.sub(r"\s+", "", functions.get("__mail_delivery_repository", ""))
                delivery_crypto = re.sub(r"\s+", "", functions.get("__mail_delivery_crypto", ""))
                guarded = guarded and all(marker in compact for marker in (
                    "letdelivery=match(scope,delivery_code.as_ref())",
                    "(LaunchScope::Dispatch,Some(code))=>{",
                    "(LaunchScope::OperatorTest(_),None)=>None",
                    "_=>returndeny(StatusCode::CONFLICT)",
                )) and all(marker in activation_guard for marker in (
                    "self.admin_activate_with_delivery(digest,proof,intent,None).await",
                    "match(intent.scope,delivery_code)",
                    "(LaunchScope::Dispatch,Some(code))=>{if!super::delivery::verified(&muttx,actor,&current,code).await?{returnErr(ProfileError::Conflict);}}",
                    "(LaunchScope::OperatorTest(_),None)=>{}",
                    "_=>returnErr(ProfileError::Conflict)",
                ))
                activation_sequence = (
                    "lock_guard(&muttx).await?;",
                    "current!=intent.reviewed",
                    "match(intent.scope,delivery_code)",
                    "letconsumed=sqlx::query(",
                    "UPDATEmail_cost_policySETenabled=true",
                    "INSERTINTOmail_launch_activation_audit",
                    "tx.commit().await?",
                )
                cursor = activation_guard.find("pubasyncfnadmin_activate_with_delivery(")
                if cursor < 0:
                    guarded = False
                else:
                    for marker in activation_sequence:
                        index = activation_guard.find(marker, cursor)
                        if index < 0:
                            guarded = False
                            break
                        cursor = index + len(marker)
                guarded = guarded and all(marker in runtime for marker in (
                    "self.test.as_ref().map(|test|test.sender.delivery_proof(code))",
                )) and all(marker in sender for marker in (
                    "DispatchDelivery::new(code,&self.allowlisted_recipient,&self.signer)",
                    "self.signer.operator_delivery_code(marker)",
                )) and all(marker in delivery_repo for marker in (
                    "exact_recipient(tx,actor,proof.recipient).await?",
                    "ORDERBYnew_revisionDESCLIMIT1",
                    "a.mode='operator_test'ANDa.actor_user_id=$2ANDa.test_user_id=$2",
                    "a.profile_digest=$3ANDa.month_start=$4::date",
                    "a.postmaster_epoch=$5ANDa.database_oid=$6",
                    "c.evidence_sha256<>a.evidence_sha256",
                    "c.new_reserved_attempts>a.reserved_attempts",
                    "m.status='accepted'",
                    "m.finished_at<=c.created_at",
                    "r.launch_intent_digest=a.intent_digest",
                    "r.recipient_key=$8ANDg.key_binding=$9",
                    "proof.signer.verify_operator_delivery_code(&marker,proof.code)",
                )) and all(marker in delivery_crypto for marker in (
                    'mac.update(b"tor/mail/operator-delivery/v1\\0")',
                    "mac.verify_slice(&bytes[..]).is_ok()",
                ))
                wrapper = re.sub(r"\s+", "", _functions(helper).get("master_key", ""))
                guarded = guarded and wrapper == (
                    "pub(super)fnmaster_key()->Result<ProfileMasterKey,StatusCode>{"
                    "crate::flow_runtime::mail::profile_master_key()"
                    ".map_err(|_|StatusCode::SERVICE_UNAVAILABLE)}"
                ) and all(marker in runtime for marker in (
                    'std::env::var("TOR_POSTBOX_PROFILE_KEY_VERSION")',
                    'std::env::var("TOR_POSTBOX_PROFILE_MASTER_KEY")',
                    "ProfileMasterKey::from_base64(version,&encoded)",
                ))
        write_guard = entry["method"] == "GET" or (
            "if !valid_csrf(&state, &headers, &form.csrf_token)" in body
            and "return deny(StatusCode::FORBIDDEN)" in body
            and body.index("if !valid_csrf(") < body.index(op)
            and "state.cookies.same_origin(headers) && state.cookies.valid_csrf(headers, token)" in csrf
        )
        if not (policy == "admin_system_mail" and guarded and live and store and write_guard):
            return [f"{label}: system mail missing live role, CSRF, quota lock or audit guard"]
        return []

    # This is service-to-service HMAC, not a browser session or a public write.
    # Verify the receive order and actual cryptographic/identity implementation.
    normalized = re.sub(r"\s+", "", body)
    crypto = re.sub(r"\s+", "", functions.get("__mail_relay_crypto", ""))
    router = functions.get("router", "")
    config = functions.get("router_from_env", "")
    required = (
        'single_header(&headers,"x-tor-mail-timestamp")',
        'single_header(&headers,"x-tor-mail-signature")',
        "state.auth.authenticate(timestamp,signature,&body,now.as_secs())",
        "Err(RelayError::Unauthorized)=>returnresponse(StatusCode::UNAUTHORIZED)",
        "Err(RelayError::ForeignIdentity)=>returnresponse(StatusCode::FORBIDDEN)",
        "state.permits.try_acquire()",
        "state.store.record_verified_event(&event,&state.signer)",
        "tokio::time::timeout(",
    )
    ordered = (
        all(marker in normalized for marker in required)
        and normalized.index(required[2]) < normalized.index(required[5]) < normalized.index(required[6])
    )
    checked = (
        all(marker in crypto for marker in (
            "body.len()>MAX_EVENT_BYTES", "now.abs_diff(sent)>MAX_SKEW_SECONDS",
            "mac.verify_slice(&provided)", "PostboxEvent::parse(body)",
            "event.identity_id()!=self.identity",
        ))
        and crypto.index("mac.verify_slice(&provided)") < crypto.index("PostboxEvent::parse(body)")
    )
    configured = (
        "DefaultBodyLimit::max(MAX_BODY)" in router
        and "TOR_MAIL_POSTBOX_RELAY_ENABLED" in config
        and '!= Ok("1")' in config
        and "if !secure" in config
        and "TOR_POSTBOX_RELAY_KEY" in config
        and "TOR_MAIL_QUOTA_KEY" in config
        and "TOR_POSTBOX_IDENTITY_ID" in config
        and "relay.eq_ignore_ascii_case(quota)" in functions.get("configure", "")
        and "Semaphore::new(4)" in functions.get("configure", "")
    )
    if not (policy == "postbox_relay" and ordered and checked and configured):
        return [f"{label}: Postbox relay missing signature, identity, bounded ingress or default-off guard"]
    return []


def _admin_reader_view_proof(helper: str) -> bool:
    # Only the exact shared helper, invoked with the session-bound authority,
    # can prove access. Check both current-version paths, fail-closed branches
    # and the metadata recheck before the protected HTML is produced.
    compact = re.sub(r"\s+", "", helper)
    required = (
        "authority.unsealed_version(actor,chapter_id).await.map_err(status)?",
        "Noneifs3_origin.is_some()=>matchauthority.resolve_entitlement(actor,chapter_id,None).await.map_err(status)?",
        "EntitlementDecision::Allowed{pinned}ifpinned.chapter_id==chapter_id",
        "EntitlementDecision::Denied{..}=>returnOk(None)",
        "None=>returnOk(None)",
        "authority.current_reader_view(actor,pinned,s3_origin.is_some()).await.map_err(status)?",
        "returnErr(StatusCode::CONFLICT)",
        "lethtml=reader_view(",
        "private_response(html,&cookies)",
    )
    return all(marker in compact for marker in required) and (
        compact.index("authority.unsealed_version(")
        < compact.index("authority.current_reader_view(")
        < compact.index("lethtml=reader_view(")
        < compact.index("private_response(html,&cookies)")
    )


def _verify(entry: dict[str, str], functions: dict[str, str], limiter: str, root: Path = ROOT) -> list[str]:
    label = f'{entry["method"]} {entry["template"]} [{entry["handler"]}]'
    errors = []
    handler = entry["handler"].rsplit("::", 1)[-1]
    body = functions.get(handler)
    if body is None:
        return [f"{label}: handler function missing or renamed"]
    mail_findings = _system_mail_policy(entry, body, functions)
    if mail_findings is not None:
        return mail_findings
    panda_findings = _panda_inbox_policy(entry, body, functions, root)
    if panda_findings is not None:
        return panda_findings
    evidence = _with_known_helpers(body, functions)
    # Follow the exact report delegates, not arbitrary helpers with similar names.
    flow_route = (entry["method"], entry["template"], entry["source"], entry["handler"])
    book_report_route = flow_route in {
        ("GET", "/books/{id}/stats", "crates/web/src/auth.rs", "book_stats_http::page"),
        ("GET", "/books/{id}/stats/export.csv", "crates/web/src/auth.rs", "book_stats_http::export"),
        ("GET", "/books/{id}/stats/reading", "crates/web/src/auth.rs", "book_reading_stats::page"),
    }
    if book_report_route:
        reading = entry["handler"] == "book_reading_stats::page"
        participant = functions.get("participant", "")
        if reading:
            try:
                child = (root / "crates/web/src/auth/book_reading_stats.rs").read_text(encoding="utf-8")
                if ("book_stats_http::participant" in _strip_comments(child)
                        and "participant" not in functions):
                    participant = _functions(
                        (root / "crates/web/src/auth/book_stats_http.rs").read_text(encoding="utf-8")
                    ).get("participant", "")
            except OSError:
                participant = ""
        guard = all(marker in participant for marker in (
            "match session_user(state, headers).await",
            "Ok(Some(actor)) => actor",
            'Ok(None) => return Err(Box::new(private_response(Redirect::to("/login"), &[])))',
            ".active_role(actor, id)", "if member.is_none()",
            "return Err(Box::new(deny(StatusCode::NOT_FOUND)))",
            "Ok(actor)",
        ))
        work = body if reading else functions.get("load", "")
        read = ".book_reading_report(actor, &digest, id, days, after)" if reading else ".report(id, after)"
        before = "participant(&state, &headers, id)" if reading else "participant(state, headers, id).await?"
        delegated = reading or (
            "match load(&state, &headers, id, &query).await" in body
            and "Err(response) => return *response" in body
        )
        ordered = (
            read in work and before in work and work.count(before) == 2
            and work.index(before) < work.index(read) < work.rindex(before)
            and "crate::flow_navigation::admit()" in work
            and "Duration::from_millis(950)" in work
        )
        checked = (
            "Ok(Ok(actor)) => actor" in work and "Ok(Ok(current)) if current == actor" in work
            and "Ok(Err(response)) => return *response" in work
            and "Ok(Ok(_)) => return deny(StatusCode::NOT_FOUND)" in work
        ) if reading else (
            "let actor = participant(state, headers, id).await?" in work
            and "if participant(state, headers, id).await? != actor" in work
            and "return Err(Box::new(deny(StatusCode::NOT_FOUND)))" in work
        )
        if entry["policy"] != "scoped" or not (guard and delegated and ordered and checked):
            errors.append(f"{label}: book analytics must prove live participant before and after bounded reading")
        else:
            evidence += "\n" + participant
    continuation_owner_delegate = (
        flow_route == ("GET", "/me/stats/continuations", "crates/web/src/auth.rs", "continuation_stats::owner")
        and all(marker in functions.get("owner_actor", "") for marker in (
            "crate::flow_navigation::admit_auth()", ".ok_or(StatusCode::SERVICE_UNAVAILABLE)?",
            "super::session_user(state, headers).await",
        ))
        and all(marker in body for marker in (
            "match timeout_at(work, owner_actor(&state, &headers)).await",
            "Ok(Ok(Some(actor))) => actor",
            'Ok(Ok(None)) => return private_response(Redirect::to("/login"), &[])',
            ".stats_report(Some(actor), cursor)",
            "match timeout_at(deadline, owner_actor(&state, &headers)).await",
            "Ok(Ok(Some(current))) if current == actor => {}",
            "Ok(Ok(_)) => return deny(StatusCode::UNAUTHORIZED)",
            "crate::flow_navigation::admit()", "Duration::from_millis(950)",
        ))
        and body.index("owner_actor(&state, &headers)") < body.index(".stats_report(Some(actor), cursor)") < body.rindex("owner_actor(&state, &headers)")
    )
    continuation_admin_delegate = (
        flow_route == ("GET", "/odmen/audience/continuations", "crates/web/src/auth.rs", "continuation_stats::administrator")
        and all(marker in functions.get("admin_actor", "") for marker in (
            ".session_token(headers)", "StatusCode::UNAUTHORIZED",
            "crate::flow_navigation::admit_auth()", ".session_actor(&session_token_digest(&token))",
            "if !verified.administrator", "return Err(StatusCode::FORBIDDEN)", "Ok(())",
        ))
        and all(marker in body for marker in (
            "match timeout_at(work, admin_actor(&state, &headers)).await",
            ".stats_report(None, cursor)",
            "match timeout_at(deadline, admin_actor(&state, &headers)).await",
            "crate::flow_navigation::admit()", "Duration::from_millis(950)",
        ))
        and body.count("Ok(Err(status)) => return deny(status)") == 2
        and body.count("Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE)") >= 2
        and body.index("admin_actor(&state, &headers)") < body.index(".stats_report(None, cursor)") < body.rindex("admin_actor(&state, &headers)")
    )
    if continuation_owner_delegate:
        evidence += "\n" + functions["owner_actor"]
    if continuation_admin_delegate:
        evidence += "\n" + functions["admin_actor"]
    if _layer_asset_binding(entry) and entry.get("policy") != "scoped":
        errors.append(f"{label}: archived Layer image must remain actor-scoped")
    if _paid_grant_auth_binding(entry):
        request_auth = functions.get("__paid_grant_request_auth", "")
        if entry.get("policy") != "session" or not _paid_grant_auth_proof(body, request_auth):
            errors.append(f"{label}: paid grant must reject failed shared session/Origin/CSRF gate")
        else:
            evidence += "\n" + request_auth
    # The single ASCII admin alias is audited independently. Never treat
    # the URL spelling or route policy row as proof of administrator access.
    admin_entry_route = (
        entry["method"] == "GET"
        and entry["template"] == "/odmen"
        and entry["source"] == "crates/web/src/auth.rs"
        and entry["handler"] == "admin_entry::page"
        and entry["policy"] == "administrator"
    )
    admin_entry_proof = (
        admin_entry_route
        and all(token in body for token in (
            "state.cookies.session_token(&headers)",
            "session_token_digest(&session)",
            "state.accounts.session_actor(&digest).await",
            "Ok(None) => return deny(StatusCode::NOT_FOUND)",
            "Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE)",
            "if !verified.administrator",
            "return deny(StatusCode::NOT_FOUND)",
            "let mut response = private_response(html, &[])",
            "body_with_support(counts, security.as_deref(), support)",
            "body(counts, security.as_deref())",
            "covers.pending_count(&digest)",
            ".moderation_registration_pending_count(&digest)",
            ".moderation_pending_deletion_count(&digest)",
            "tokio::time::timeout(budget, super::admin_traffic::overview())",
            "support.admin_attention(&digest)",
            "Ok(Some(actor)) if actor.administrator => {}",
            '"x-robots-tag"',
            "noindex, nofollow",
        ))
        and body.index("session_actor(&digest)") < body.index("if !verified.administrator")
        < min(body.index(token) for token in (
            "covers.pending_count(&digest)",
            ".moderation_registration_pending_count(&digest)",
            ".moderation_pending_deletion_count(&digest)",
            "tokio::time::timeout(budget, super::admin_traffic::overview())",
            "support.admin_attention(&digest)",
        ))
        and max(body.index(token) for token in (
            "covers.pending_count(&digest)",
            ".moderation_registration_pending_count(&digest)",
            ".moderation_pending_deletion_count(&digest)",
            "tokio::time::timeout(budget, super::admin_traffic::overview())",
            "support.admin_attention(&digest)",
        )) < body.rindex("session_actor(&digest)")
        < body.index("Ok(Some(actor)) if actor.administrator => {}")
        < body.index("private_response(html, &[])")
    )
    contextual = (entry["source"] == "crates/web/src/recommendation_http/mod.rs"
                  and entry["handler"] in {"admin::contextual::page", "admin::contextual::status",
                                           "admin::contextual::control", "admin::contextual::form"})
    if contextual:
        # Follow only actual delegates. A removed actor/CSRF call loses its evidence.
        evidence = body
        added = set()
        for _ in range(4):
            for helper in ("load", "execute", "actor", "csrf"):
                if helper not in added and re.search(rf"(?<!\w){helper}\s*\(", evidence):
                    evidence += "\n" + functions.get(helper, "")
                    added.add(helper)
        if not ("Duration::from_millis(950)" in evidence
                and (".contextual_status()" in evidence if entry["method"] == "GET"
                     else ".control_contextual(&body)" in evidence)):
            errors.append(f"{label}: missing bounded versioned contextual operation")
    shelf_preview = (entry["source"] == "crates/web/src/recommendation_http/mod.rs"
                     and entry["handler"] == "admin::shelf::page")
    if shelf_preview and not all(token in evidence for token in (
            "actor(&state, &headers).await", "Duration::from_millis(950)",
            "state.store.reader_end_shelf(None, book, chapter)",
            "pages::shelf_panel_observed(&feed, None)",
            "pages::secure_page(")):
        errors.append(f"{label}: unbounded or unauthorized shelf preview")
    retired_policy = _retired_policy(entry)
    retired_ok = False
    if retired_policy:
        if re.search(r"\bapi::actor\s*\(", body):
            evidence += "\n" + functions.get("__retired_actor", "")
        if re.search(r"\bapi::csrf\s*\(", body):
            evidence += "\n" + functions.get("__retired_csrf", "")
        if re.search(r"\bvalidate_control\s*\(", body):
            evidence += "\n" + functions.get("validate_control", "")
        retired_ok = _retired_no_write(body, evidence, functions)
        if entry.get("policy") != retired_policy:
            errors.append(f"{label}: retired collection route changed its reviewed policy")
        if not retired_ok:
            errors.append(f"{label}: retired collection route must terminate in private 410 without analytics work")
    audience_books = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/books", "books::page")
    )
    audience_groups = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/groups", "groups::page")
    )
    audience_returns = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/returns", "returns::page")
    )
    audience_visits = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/visits", "visits::page")
    )
    audience_funnel = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/funnel", "funnel::page")
    )
    audience_canonical = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/reading", "canonical::page")
    )
    audience_seo = (entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"]) in {
            ("GET", "/odmen/audience/seo", "seo::page"),
            ("POST", "/odmen/audience/seo/refresh", "seo::refresh"),
        })
    audience_signals = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/signals", "signals::page")
    )
    audience_pages = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/pages", "public_pages::page")
    )
    audience_commerce = (
        entry["source"] == "crates/web/src/auth/audience_http.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/commerce", "commerce::page")
    )
    audience_child = (
        "commerce" if audience_commerce else
        "books" if audience_books else "groups" if audience_groups
        else "returns" if audience_returns else "visits" if audience_visits
        else "funnel" if audience_funnel else "canonical" if audience_canonical
        else "seo" if audience_seo else "signals" if audience_signals
        else "public_pages" if audience_pages else None
    )
    if audience_child and re.search(r"\badministrator\(&state, &headers\)", body):
        # Only these reviewed child handlers import the parent's live A guard.
        # Missing delegation cannot be masked by an unrelated helper definition.
        evidence += "\n" + functions.get("__audience_administrator", "")
    # C-12 private history handlers delegate session, role and CSRF to a
    # narrowly named helper in the same Rust file. Only exact reviewed
    # admin-history bindings can use its evidence.
    history_handlers = {
        ("POST", "/api/v1/reader/chapters/{chapter_id}/odmen-history", "admin_history::list"),
        ("POST", "/api/v1/reader/chapters/{chapter_id}/odmen-history/{version_id}", "admin_history::read"),
    }
    history_binding = (entry["method"], entry["template"], entry["handler"]) in history_handlers
    sealed_handlers = {
        ("POST", "/api/v1/reader/chapters/{chapter_id}/odmen-sealed-history", "admin_sealed_history::list"),
        ("POST", "/api/v1/reader/chapters/{chapter_id}/odmen-sealed-history/{version_id}/delivery-grants", "admin_sealed_history::grant"),
        ("POST", "/api/v1/reader/chapters/{chapter_id}/odmen-sealed-history/{version_id}/assets/{object_id}/delivery-grants", "admin_sealed_history::asset"),
    }
    sealed_binding = (entry["method"], entry["template"], entry["handler"]) in sealed_handlers

    if history_binding and entry["source"] == "crates/web/src/paid_grants_http.rs":
        if not re.search(r"\bauthorize\s*\(\s*&state\s*,\s*&headers\s*\)", body):
            errors.append(f"{label}: historical reader must invoke the verified helper")
        else:
            evidence += "\n" + functions.get("authorize", "")
    if sealed_binding and entry["source"] == "crates/web/src/paid_grants_http.rs":
        if not re.search(r"\bauthenticate_sealed_admin\s*\(\s*&state\s*,\s*&headers\s*\)", body):
            errors.append(f"{label}: sealed history must invoke A/CSRF helper")
        else:
            evidence += "\n" + functions.get("authenticate_sealed_admin", "")
    # S011: new exact-version paid comment handlers share a single A+D guard
    # helper. Inspect THAT helper and the explicit call; never accept an
    # arbitrary comment route or trust a descriptive "scoped" policy alone.
    s049_paid_comment_report = (
        entry["source"] == "crates/web/src/paid_grants_http.rs"
        and entry["method"] == "POST"
        and entry["template"] == "/api/v1/reader/chapters/{chapter_id}/paid-comments/report"
        and entry["handler"] == "paid_comment_reports::submit"
    )
    if s049_paid_comment_report:
        reader = _production((ROOT / "crates/web/src/paid_grants_http/paid_comments.rs")
                             .read_text(encoding="utf-8"))
        evidence += "\n" + _functions(reader).get("authorized", "")
    paid_comment_binding = (
        entry["source"] == "crates/web/src/paid_grants_http.rs"
        and (entry["method"], entry["template"], entry["handler"]) in {
            ("GET", "/api/v1/reader/chapters/{chapter_id}/paid-comments", "paid_comments::list"),
            ("POST", "/api/v1/reader/chapters/{chapter_id}/paid-comments", "paid_comments::submit"),
        }
    )
    if paid_comment_binding:
        auth = functions.get("authorized", "")
        helper_called = re.search(
            r"\bauthorized\s*\(\s*&state,\s*&headers,\s*chapter,\s*purchase,\s*version\s*\)",
            body,
        )
        if not (
            helper_called
            and ".session_token(headers)" in auth
            and "active_session_user(&digest)" in auth
            and "StatusCode::UNAUTHORIZED" in auth
            and "resolve_entitlement(" in auth
            and "EntitlementDecision::Allowed" in auth
            and "pinned.chapter_id == chapter && pinned.version_id == version" in auth
            and "PgPaidChapterComments::new" in body
        ):
            errors.append(f"{label}: S011 paid discussion missing reviewed live A/D purchase+version guard")
        else:
            evidence += "\n" + auth
    # Logout wrapper delegates directly to its reviewed sibling handler.
    # Check the live callee: comments or policy labels cannot replace CSRF.
    if (entry["source"] == "crates/web/src/auth.rs"
            and (entry["method"], entry["template"], entry["handler"])
            == ("POST", "/logout", "logout")
            and "session_security::logout(State(state), headers, Form(form)).await" in body):
        sibling = ROOT / "crates/web/src/auth/session_security.rs"
        caller = _functions(sibling.read_text(encoding="utf-8")).get("logout", "")
        if ("state.cookies.same_origin(&headers)" in caller
                and "valid_csrf(&headers" in caller
                and "StatusCode::FORBIDDEN" in caller
                and ".revoke_session(&digest)" in caller):
            evidence += "\n" + caller
    if (entry["source"] == "crates/web/src/auth.rs"
            and (entry["method"], entry["template"], entry["handler"])
                == ("POST", "/logout", "session_security::logout")):
        if not all(marker in body for marker in (
            "state.cookies.same_origin(&headers)",
            ".valid_csrf(&headers", "StatusCode::FORBIDDEN",
            ".revoke_session(&digest)",
        )):
            errors.append(f"{label}: logout bypassed CSRF or revocable PostgreSQL session")
    policy = entry["policy"]
    if policy not in POLICIES:
        return [f"{label}: invalid policy {policy!r}"]
    if entry["method"] in WRITES and policy == "public":
        errors.append(f"{label}: state-changing route cannot be unguarded public")
    if (entry["template"].startswith(("/me", "/read/", "/api/v1/me"))
            and policy in {"public", "entry", "csrf_only"}
            and entry["template"] != "/logout"):
        errors.append(f"{label}: protected route downgraded to public/entry")
    admin_key = (entry["method"], entry["template"], entry["handler"])
    flow_source = entry["source"] == "crates/web/src/flow_exposure/mod.rs"
    observation_route = flow_source and admin_key == (
        "POST", "/api/v1/flow/observations", "ingest::event")
    exposure_admin_route = flow_source and admin_key == (
        "GET", "/odmen/audience/exposure", "report::page")
    audited_exposure = exposure_admin_route and policy == "administrator"
    if observation_route and policy != "observation":
        errors.append(f"{label}: anonymous observation policy downgraded")
    if policy == "observation":
        required = ("state.cookies.same_origin(&headers)", '"x-tor-observation"',
                    'Some("1")', "event.validate()?", "state.store.describe(&event.proof)",
                    "if !guard", ".allowed(&context.card)", "ExposureError::Forbidden",
                    ".active_session_user(&session_token_digest(&token))",
                    "state.gate.epoch().ok_or(ExposureError::Unavailable)?",
                    ".record_in_epoch(&event, &context, actor, epoch)", "Duration::from_millis(950)",
                    "state.gate.disable()", "state.counters.failed.fetch_add(1, Ordering::Release)",
                    "private_response(status, &[])")
        if not observation_route or not all(marker in body for marker in required):
            errors.append(f"{label}: missing bounded same-origin server-proof observation guard")
        repo = {name: functions.get("__flow_" + name, "") for name in (
            "register_in_epoch", "record_in_epoch", "register_inner", "record_inner", "epoch_fence",
        )}
        fence = repo.get("epoch_fence", "")
        protected = (
            "self.register_inner(proofs, Some(epoch)).await" in repo.get("register_in_epoch", "")
            and "self.record_inner(event, context, actor, Some(epoch)).await" in repo.get("record_in_epoch", "")
            and all(all(token in repo.get(operation, "") for token in (
                "epoch_fence(&mut tx, epoch, true).await?",
                "epoch_fence(&mut tx, epoch, false).await?",
            )) for operation in ("register_inner", "record_inner"))
            and all(token in fence for token in (
                "NOT retired", "lease_until_ms>floor(", "confirmed_ms>=",
                "FOR SHARE", "fetch_optional", "ExposureError::Unavailable",
            ))
        )
        worker = functions.get("__flow_store_batch", "")
        protected = protected and all(token in worker for token in (
            "self.gate.epoch()", "self.store.register_in_epoch(batch, epoch)",
            "Duration::from_millis(950)", ".settled", ".fetch_add(batch.len() as u64, Ordering::Release)",
        ))
        if not protected:
            errors.append(f"{label}: observation writes must retain the live database epoch fence")
    if exposure_admin_route:
        required = ("Duration::from_millis(950)", "session_token_digest(&token)",
                    "session_actor(", "!actor.administrator", "StatusCode::FORBIDDEN",
                    "match timeout_at(deadline, auth).await", "Ok(Err(status)) => return secure(status)",
                    "Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE)",
                    "timeout_at(deadline, guard.campaign_book(campaign))",
                    "timeout_at(deadline, query)")
        owner_reads = (
            r"\bstore\s*\.\s*report_campaign_book\(&filter,\s*book\)",
            r"\bstore\s*\.\s*report\(&filter\)",
            r"\bstore\s*\.\s*report_campaign_book_closed_with_health\(&filter,\s*book\)",
            r"\bstore\s*\.\s*report_closed_with_health\(&filter\)",
            r"\bstore\s*\.\s*report_campaign_book_closed\(&filter,\s*book\)",
            r"\bstore\s*\.\s*report_closed\(&filter\)",
        )
        bounded_owner_reads = (
            all(re.search(pattern, body) for pattern in owner_reads)
            and re.search(r'let store = state\s*\.\s*store\s*\.clone\(\)\s*\.with_compact_reads\(dataset == Some\("compact"\)\);', body)
            and "selection.dataset(state.compact_only)" in body
            and "state.compact_only && dataset == Some(\"legacy\")" in body
            and "match (window, campaign_book)" in body
            and "(ReportWindow::Closed, Some(book))" in body
            and "(ReportWindow::Closed, None)" in body
            and body.index("match timeout_at(deadline, auth)") < body.index("let query = async")
        )
        if not audited_exposure or not all(marker in body for marker in required) or not bounded_owner_reads:
            errors.append(f"{label}: exposure report must remain a bounded live administrator read")
    editorial_route = (entry["source"] == "crates/web/src/editorial_http/mod.rs"
                       and admin_key in {("GET", "/odmen/promotion/editorial", "admin::page"),
                                         ("POST", "/odmen/promotion/editorial", "admin::submit"),
                                         ("GET", "/odmen/promotion/home", "home_admin::page"),
                                         ("POST", "/odmen/promotion/home", "home_admin::submit")})
    audited_editorial = editorial_route and policy == "admin_editorial"
    if editorial_route or policy == "admin_editorial":
        required = ("administrator(&state, &headers)", "Duration::from_millis(950)",
                    "tokio::time::timeout(", "secure(StatusCode::SERVICE_UNAVAILABLE, &[])")
        home_policy = entry["template"] == "/odmen/promotion/home"
        if home_policy:
            operation = ".page(query.before)" if entry["method"] == "GET" else ".execute(&actor, &form.command_key, command)"
            if entry["method"] == "GET":
                if body.count("administrator(&state, &headers).await?") != 2 or not (
                    body.index("administrator(&state, &headers).await?") < body.find(operation)
                    < body.rindex("administrator(&state, &headers).await?")
                ):
                    errors.append(f"{label}: policy history requires live administrator before and after read")
            else:
                origin = "state.cookies.same_origin(&headers)"
                csrf = "state.cookies.valid_csrf(&headers, &form.csrf_token)"
                actor = "administrator(&state, &headers).await?"
                if not all(marker in body for marker in (origin, csrf, actor, operation)) or not (
                    body.index(actor) < body.index(origin) < body.index(csrf) < body.index(operation)
                ):
                    errors.append(f"{label}: home policy write requires actor, origin and CSRF before command")
        else:
            operation = ".filtered_campaigns(filter)" if entry["method"] == "GET" else ".execute(&actor, &form.command_key, &command)"
            if entry["method"] == "GET":
                campaign_read = _production((root / "crates/ads/src/repositories/editorial/report.rs").read_text(encoding="utf-8"))
                if not all(marker in campaign_read for marker in (
                    "filter.validate()?", "limits(&mut tx, true).await?",
                    "AND ($2::text IS NULL OR c.status=$2)",
                    "AND ($3::bigint IS NULL OR c.book_id=$3)",
                    "ORDER BY c.id DESC LIMIT 51", ".bind(filter.status)",
                    ".bind(filter.book_id)", "tx.commit().await?",
                )):
                    errors.append(f"{label}: campaign filters must be typed, bounded and bound before LIMIT")
                if not (
                    "state.store.campaign_books(lookup)" in body
                    and body.index("administrator(&state, &headers)") < body.index("state.store.campaign_books(lookup)")
                    and body.rindex("administrator(&state, &headers)") > body.index("state.store.campaign_books(lookup)")
                    and all(marker in campaign_read for marker in (
                        "lookup.validate()?", "JOIN rec_materializable_books p ON p.id=b.id",
                        "FROM rec_materializable_books WHERE id=$1 LIMIT 1",
                        ".bind(term)", ".bind(id)", "b.id DESC LIMIT 21", ".take(20)",
                    ))
                ):
                    errors.append(f"{label}: campaign book lookup must be live-role guarded, eligible and bounded")
        if not (audited_editorial and all(marker in body for marker in required)
                and operation in body and "session_actor(&digest)" in evidence
                and "!actor.administrator" in evidence and "StatusCode::FORBIDDEN" in evidence):
            errors.append(f"{label}: editorial promotion requires live administrator and bounded actor operation")
    audited_admin = (policy == "admin_mail"
                     and entry["source"] == "crates/web/src/auth/admin_mail_routes.rs"
                     and admin_key in ADMIN_MAIL_HANDLERS)
    audited_support = (
        policy == "support_admin"
        and entry["source"] == "crates/web/src/auth/support_admin.rs"
        and admin_key in SUPPORT_ADMIN_HANDLERS
    )
    refund_view_handlers = {
        ("GET", "/odmen/finance/refunds", "page"): "filtered",
        ("GET", "/odmen/finance/refunds/user/{id}", "buyer"): "user_purchases",
    }
    audited_refund = (policy == "admin_refund"
                      and entry["source"] == "crates/web/src/auth/admin_refund_review.rs"
                      and admin_key in refund_view_handlers)
    prepared_refund = (policy == "admin_refund_prepare"
                       and entry["source"] == "crates/web/src/auth/admin_refund_review.rs"
                       and admin_key == ("POST", "/odmen/finance/refunds/prepare", "prepare::submit"))
    approved_refund = (
        policy == "admin_refund_approve"
        and entry["source"] == "crates/web/src/auth/admin_refund_review.rs"
        and admin_key == ("POST", "/odmen/finance/refunds/approve", "approval::submit")
    )
    rejection_route = (
        entry["source"] == "crates/web/src/auth/admin_refund_review.rs"
        and admin_key == ("POST", "/odmen/finance/refunds/reject", "rejection::submit")
    )
    rejected_refund = rejection_route and policy == "admin_refund_reject"
    payout_admin_ops = {
        ("GET", "/odmen/finance/payouts", "queue"): "filtered",
        ("POST", "/odmen/finance/payouts/{id}/reject", "reject"): "reject_once",
        ("GET", "/odmen/finance/payouts/{id}/quote", "quote"): "approval_readiness",
        ("POST", "/odmen/finance/payouts/{id}/post", "posting::submit"): "posting_intent",
    }
    audited_payout = (
        policy == "admin_payout"
        and entry["source"] == "crates/web/src/auth/admin_creator_payouts.rs"
        and admin_key in payout_admin_ops
    )
    shared_s049_policy = _s049_shared_session_policy(entry)
    if shared_s049_policy is not None:
        if policy != shared_s049_policy or not _s049_shared_session_proof(
            entry, body, functions.get("session_user", "")
        ):
            errors.append(f"{label}: S049 must reject failed shared session gate and retain form CSRF")
    s049_report_ops = {
        ("GET", "/odmen/recommendation-reports", "admin_reports::queue"): "pending",
        ("POST", "/odmen/recommendation-reports/{share_id}/decision", "admin_reports::decide"): "decide",
    }
    audited_s049 = (
        policy == "admin_share_reports"
        and entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_report_ops
    )
    if audited_s049:
        # Only this reviewed sibling router may delegate the live cookie to
        # a PG transaction that verifies an administrator role under lock.
        evidence += "\n" + functions.get("session_digest", "")
    s049_book_user = {
        ("GET", "/books/{id}/report", "content_reports::form"): "reportable_title",
        ("POST", "/books/{id}/report", "content_reports::submit"): "submit",
    }
    s049_book_admin = {
        ("GET", "/odmen/book-reports", "content_reports::queue"): "pending",
        ("POST", "/odmen/book-reports/{report_id}/decision", "content_reports::decide"): "decide",
    }
    is_s049_book = (
        entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in (s049_book_user | s049_book_admin)
    )
    audited_s049_book_admin = (
        policy == "admin_book_reports"
        and entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_book_admin
    )
    if is_s049_book:
        evidence += "\n" + functions.get("session_user", "")
        evidence += "\n" + functions.get("store", "")
    s049_free_comment_ops = {
        ("GET", "/reader/{chapter_id}/comments/{comment_id}/report",
         "free_comment_reports::form"): "reportable",
        ("POST", "/reader/{chapter_id}/comments/{comment_id}/report",
         "free_comment_reports::submit"): "submit",
    }
    is_s049_free_comment_report = (
        entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_free_comment_ops
    )
    if is_s049_free_comment_report:
        evidence += "\n" + functions.get("session_user", "")
        evidence += "\n" + functions.get("store", "")
    s049_free_appeal_user = {
        ("GET", "/me/free-comment-appeals", "free_comment_appeals::author_page"): "author_history",
        ("POST", "/me/free-comment-appeals/{hide_event_id}", "free_comment_appeals::submit"): "submit",
    }
    s049_free_appeal_admin = {
        ("GET", "/odmen/free-comment-appeals", "free_comment_appeals::queue"): "pending",
        ("POST", "/odmen/free-comment-appeals/{appeal_id}/decision", "free_comment_appeals::decide"): "decide",
    }
    is_s049_free_appeal_user = (
        entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_free_appeal_user
    )
    audited_s049_free_appeal_admin = (
        policy == "admin_free_comment_appeals"
        and entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_free_appeal_admin
    )
    if is_s049_free_appeal_user or audited_s049_free_appeal_admin:
        evidence += "\n" + functions.get("session_user", "")
        evidence += "\n" + functions.get("store", "")
    s049_paid_appeal_user = {
        ("GET", "/me/paid-comment-appeals", "paid_comment_appeals::author_page"): "author_history",
        ("POST", "/me/paid-comment-appeals/{hide_event_id}", "paid_comment_appeals::submit"): "submit",
    }
    s049_paid_appeal_admin = {
        ("GET", "/odmen/paid-comment-appeals", "paid_comment_appeals::queue"): "pending",
        ("POST", "/odmen/paid-comment-appeals/{appeal_id}/decision", "paid_comment_appeals::decide"): "decide",
    }
    is_s049_paid_appeal_user = (
        entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_paid_appeal_user
    )
    audited_s049_paid_appeal_admin = (
        policy == "admin_paid_comment_appeals"
        and entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_paid_appeal_admin
    )
    if is_s049_paid_appeal_user or audited_s049_paid_appeal_admin:
        evidence += "\n" + functions.get("session_user", "")
        evidence += "\n" + functions.get("store", "")
    s049_free_review_ops = {
        ("GET", "/odmen/free-comment-reports", "free_comment_reviews::queue"): "pending",
        ("POST", "/odmen/free-comment-reports/{report_id}/decision",
         "free_comment_reviews::decide"): "decide",
    }
    audited_s049_free_review = (
        policy == "admin_free_comment_reports"
        and entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_free_review_ops
    )
    if audited_s049_free_review:
        evidence += "\n" + functions.get("session_user", "")
        evidence += "\n" + functions.get("store", "")
    s049_paid_review_ops = {
        ("GET", "/odmen/paid-comment-reports", "paid_comment_reviews::queue"): "pending",
        ("POST", "/odmen/paid-comment-reports/{report_id}/decision", "paid_comment_reviews::decide"): "decide",
    }
    audited_s049_paid_review = (
        policy == "admin_paid_comment_reports"
        and entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_paid_review_ops
    )
    if audited_s049_paid_review:
        evidence += "\n" + functions.get("session_user", "")
        evidence += "\n" + functions.get("store", "")
    s049_appeal_user = {
        ("GET", "/me/comment-appeals", "comment_appeals::author_page"): "author_history",
        ("POST", "/me/comment-appeals/{hide_event_id}", "comment_appeals::submit"): "submit",
    }
    s049_appeal_admin = {
        ("GET", "/odmen/book-comment-appeals", "comment_appeals::queue"): "pending",
        ("POST", "/odmen/book-comment-appeals/{appeal_id}/decision", "comment_appeals::decide"): "decide",
    }
    is_s049_appeal_user = (
        entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_appeal_user
    )
    audited_s049_appeal_admin = (
        policy == "admin_comment_appeals"
        and entry["source"] == "crates/web/src/auth/book_shares.rs"
        and admin_key in s049_appeal_admin
    )
    if is_s049_appeal_user or audited_s049_appeal_admin:
        evidence += "\n" + functions.get("session_user", "")
        evidence += "\n" + functions.get("store", "")
    audited_g09 = (
        policy == "admin_g09"
        and entry["source"] == "crates/web/src/g09_operator.rs"
        and admin_key in {
            ("GET", "/odmen/storage/g09", "page"),
            ("POST", "/odmen/storage/g09/{direction}/{scope}/{action}", "command"),
        }
    )
    if audited_g09:
        evidence += "\\n" + functions.get("authorize", "")
    audited_audience = (
        policy == "administrator"
        and admin_key in {
            ("GET", "/odmen/audience", "page"),
            ("GET", "/odmen/audience/books", "books::page"),
            ("GET", "/odmen/audience/commerce", "commerce::page"),
            ("GET", "/odmen/audience/groups", "groups::page"),
            ("GET", "/odmen/audience/returns", "returns::page"),
            ("GET", "/odmen/audience/visits", "visits::page"),
            ("GET", "/odmen/audience/funnel", "funnel::page"),
            ("GET", "/odmen/audience/reading", "canonical::page"),
            ("GET", "/odmen/audience/signals", "signals::page"),
            ("GET", "/odmen/audience/pages", "public_pages::page"),
            ("GET", "/odmen/audience/seo", "seo::page"),
            ("POST", "/odmen/audience/seo/refresh", "seo::refresh"),
        }
        and entry["source"] == "crates/web/src/auth/audience_http.rs"
    )
    # S3-ADMIN: exact operator-only Yandex connection, hard-coded public
    # endpoint, read-only HeadBucket and encrypted-only PG storage. This is
    # not a generic route exception and must not enable S3 writes/cutover.
    audited_s3_connection = (
        policy == "admin_s3_connection"
        and entry["source"] == "crates/web/src/auth/admin_s3.rs"
        and admin_key in {
            ("GET", "/odmen/storage/s3", "page"),
            ("POST", "/odmen/storage/s3", "save"),
        }
    )
    if audited_s3_connection:
        evidence += "\n" + functions.get("operator", "")
    if policy == "admin_s3_connection":
        repository = functions.get("__admin_s3_repo", "")
        auth_guard = all(v in evidence for v in (
            "session_token(headers)", "session_token_digest(&token)",
            "session_actor(&digest)", "!actor.administrator",
            "StatusCode::FORBIDDEN", "StatusCode::UNAUTHORIZED",
            "operator(&state, &headers).await",
        ))
        save = functions.get("__admin_s3_save", "")
        consume = functions.get("__admin_s3_consume", "")
        # Follow only the reviewed, exact helper call. Merely containing the
        # SQL in another module is not evidence that the save uses it.
        store_guard = (
            all(v in repository for v in (
                "TOR_S3_ADMIN_MASTER_KEY", "Aes256Gcm", "mod step_up;",
            ))
            and all(v in save for v in (
                "valid_bucket(bucket)", "connection_intent_digest(bucket, access, secret)",
                "encrypt(&key, bucket, access, secret)", "INSERT INTO admin_s3_profiles",
                "INSERT INTO admin_s3_profile_generations", "admin_s3_profile_audit",
                "active=FALSE", "tx.commit().await",
            ))
            and bool(re.search(
                r"let actor = step_up::consume\(\s*&mut tx,\s*digest,\s*proof_token,"
                r"\s*S3_CONNECTION_STEP_UP_SCOPE,\s*1,\s*&intent,\s*\)\s*\.await\?;",
                save,
            ))
            and save.index("step_up::consume(") < save.index("INSERT INTO admin_s3_profiles")
            < save.index("INSERT INTO admin_s3_profile_generations")
            < save.index("admin_s3_profile_audit") < save.index("tx.commit().await")
            and all(v in consume for v in (
                "FOR SHARE OF u,r", "account_state='active'",
                "r.role='administrator' AND r.is_active", "s.revoked_at IS NULL",
                "s.expires_at>clock_timestamp()",
                "UPDATE sessions SET step_up_used_at=clock_timestamp()",
                "step_up_proof_hash=$3", "step_up_scope=$4",
                "step_up_resource_id=1 AND step_up_revision=$6",
                "step_up_payload_digest=$5", "step_up_expires_at>clock_timestamp()",
                "step_up_used_at IS NULL", ".bind(scope)", ".bind(revision)",
                ".bind(intent.as_slice())", "if consumed != 1",
                "return Err(AdminS3Error::StepUpRequired)", "Ok(actor)",
            ))
        )
        connect_guard = (
            entry["method"] != "POST" or all(v in body for v in (
                "state.cookies.same_origin(&headers)",
                "state.cookies.valid_csrf(&headers, &csrf)",
                "master_key_ready()", "head_bucket()",
                "YANDEX_ENDPOINT", ".save_verified(&digest, &proof, &bucket",
                "permit_auth_attempt(&attempt_key, 6, 600)",
                "verify_password_for_step_up(&password, &hash)",
                "issue_administrator_s3_step_up(actor, &digest, &verified_password, &intent)",
                "connection_intent_digest(&bucket, &access, &secret)",
                "Ok(None) => return deny(StatusCode::UNAUTHORIZED)",
            )) and (
                entry["method"] != "POST" or
                body.index("verify_password_for_step_up") < body.index("issue_administrator_s3_step_up")
                < body.index("head_bucket()") < body.index(".save_verified(")
            )
        )
        if not (audited_s3_connection and auth_guard and store_guard and connect_guard):
            errors.append(f"{label}: S3 connection missing live role, CSRF, password proof, fixed provider, or encrypted persistence")
    # AUTH-04b: only the exact reviewed administrative session routes.
    creation_permission_route = (
        entry["source"] == "crates/web/src/auth/admin_entry/users.rs"
        and admin_key in {
            ("GET", "/odmen/users", "page"),
            ("POST", "/odmen/users", "save"),
        }
    )
    audited_book_creation = creation_permission_route and policy == "admin_book_creation"
    if creation_permission_route and not audited_book_creation:
        errors.append(f"{label}: account creation permission policy downgraded")
    if policy == "admin_book_creation":
        administrator_guard = functions.get("administrator", "")
        repository = functions.get("__book_creation_permission_repo", "")
        evidence += "\n" + administrator_guard
        guarded = (
            "match administrator(&state, &headers).await" in body
            and "Err(status) => return deny(status)" in body
            and all(marker in administrator_guard for marker in (
                "session_token(headers)", "session_token_digest(&token)",
                "session_actor(&digest)", "!verified.administrator",
                "StatusCode::UNAUTHORIZED", "StatusCode::FORBIDDEN",
            ))
        )
        operation = (
            ".administrator_users(&digest, filters)" if entry["method"] == "GET"
            else ".set_book_creation_permission(&digest, form.user_id, form.expected, enabled)"
        )
        write_guard = entry["method"] == "GET" or all(marker in body for marker in (
            "state.cookies.same_origin(&headers)", "state.cookies.valid_csrf(&headers, &form.csrf_token)",
        ))
        store_guard = all(marker in repository for marker in (
            "pg_advisory_xact_lock(18001,1)", "role='administrator' AND is_active FOR SHARE",
            "account_state='active' FOR SHARE", "expires_at>clock_timestamp() FOR SHARE",
            "SELECT can_create_books FROM users WHERE id=$1 FOR UPDATE",
            "UPDATE users SET can_create_books=$2 WHERE id=$1",
            "INSERT INTO account_book_creation_events", "tx.commit().await?",
        ))
        if entry["method"] == "GET":
            registry = _production((root / "crates/accounts/src/repositories/admin_users.rs")
                                   .read_text(encoding="utf-8"))
            registry_sql_match = re.search(r'const REGISTRY_SQL: &str = r#"([\s\S]*?)"#;', registry)
            registry_sql = registry_sql_match.group(1) if registry_sql_match else ""
            store_guard = store_guard and all(marker in registry for marker in (
                "filters.validate()?", "statement_timeout", "lock_timeout",
                "s.token_hash=$1 AND s.revoked_at IS NULL", "s.expires_at>now()",
                "u.account_state='active'", "r.role='administrator' AND r.is_active",
                "FOR SHARE OF s,u,r", "INSERT INTO social_mail_admin_access_audit",
                "'search_mail_users'", "tx.commit().await?",
            )) and registry.index("FOR SHARE OF s,u,r") < registry.index(".fetch_all(&mut *tx)")
            store_guard = store_guard and registry.index(".fetch_all(&mut *tx)") < registry.index(
                "INSERT INTO social_mail_admin_access_audit"
            ) < registry.index("tx.commit().await?")
            store_guard = store_guard and all(marker in registry_sql for marker in (
                "LIMIT $12", "FROM page p", "social_conversations",
            )) and all(marker not in registry_sql for marker in (
                "password_hash", "verified_ip", "social_messages", "token_hash",
            ))
            books_read = registry.split("pub async fn administrator_owned_books(", 1)
            session_repo = _production((root / "crates/accounts/src/repositories/admin_sessions.rs")
                                       .read_text(encoding="utf-8"))
            store_guard = store_guard and len(books_read) == 2 and all(
                marker in books_read[1] for marker in (
                    "lock_administrator(&mut tx, digest).await?",
                    "WHERE owner_user_id=$1 AND NOT is_deleted",
                    "LIMIT 21", ".bind(owner)", "tx.commit().await?",
                )
            ) and "lock_administrator(&mut tx, digest).await?" in books_read[0]
            store_guard = store_guard and all(marker in body for marker in (
                "let target = row.id;",
                ".administrator_owned_books(&digest, target, before, after)",
                ".administrator_session_overview(&digest, target)",
                '"sessions" if target == result.actor',
            )) and all(marker in session_repo for marker in (
                "requester.token_hash=$1", "target.id=$2",
                "target.id<>administrator.id", "requester.revoked_at IS NULL",
                "requester.expires_at>now()", "administrator.account_state='active'",
                "role.role='administrator' AND role.is_active", "LIMIT 50",
            ))
            mail_view = _production((root / "crates/web/src/auth/admin_entry/users/messages.rs")
                                    .read_text(encoding="utf-8"))
            mail_repo = _production((root / "crates/social/src/repositories/admin_mail.rs")
                                    .read_text(encoding="utf-8"))
            account_mail = _production((root / "crates/social/src/repositories/admin_mail/account.rs")
                                       .read_text(encoding="utf-8"))
            store_guard = store_guard and all(marker in body for marker in (
                "messages::render(&state, &digest, &query, target).await",
            )) and all(marker in mail_view for marker in (
                "PgAdminMail::new", ".mailbox(digest, target, mail_before, 50)",
                ".account_messages(digest, target, id, message_before, 50)",
                "escape_html(&row.body)",
            )) and all(marker in mail_repo for marker in (
                "FOR SHARE OF s,u,r", "r.role='administrator' AND r.is_active",
                "s.revoked_at IS NULL", "s.expires_at>now()",
                "INSERT INTO social_mail_admin_access_audit", "list_user_mailbox",
            )) and all(marker in account_mail for marker in (
                "authorize(&mut tx, digest).await?",
                "WHERE id=$1 AND $2 IN (user_low,user_high) FOR SHARE",
                ".bind(user_id)", "WHERE m.conversation_id=$1",
                '"read_direct_conversation"', "tx.commit().await",
            ))
            support_view = _production((root / "crates/web/src/auth/admin_entry/users/support.rs")
                                       .read_text(encoding="utf-8"))
            support_repo = _production((root / "crates/support/src/repositories/attention.rs")
                                       .read_text(encoding="utf-8"))
            finance_view = _production((root / "crates/web/src/auth/admin_entry/users/finance.rs")
                                       .read_text(encoding="utf-8"))
            finance_repo = _production((root / "crates/commerce/src/repositories/admin_support_refunds.rs")
                                       .read_text(encoding="utf-8"))
            history_view = _production((root / "crates/web/src/auth/admin_entry/users/history.rs")
                                       .read_text(encoding="utf-8"))
            history_repo = _production((root / "crates/accounts/src/repositories/admin_account_history.rs")
                                       .read_text(encoding="utf-8"))
            purchase_read = finance_repo.split("pub async fn user_purchases(", 1)
            store_guard = store_guard and all(marker in body for marker in (
                "finance::render(&state, &digest, &query, target, &csrf).await",
                "history::render(&state, &digest, &query, target).await",
            )) and all(marker in finance_view for marker in (
                ".user_purchases(digest, target, before)", "detail.user.id != target",
                "account_purchase_cards",
            )) and len(purchase_read) == 2 and all(marker in finance_repo for marker in (
                "FOR SHARE OF s,u,a", "a.role='administrator'",
                "s.revoked_at IS NULL", "s.expires_at>clock_timestamp()",
                "finance_direct_refund_admin_access_audit",
            )) and all(marker in purchase_read[1] for marker in (
                "Self::administrator(&mut tx, digest).await?",
                "WHERE p.user_id=$1", ".bind(user_id)", "LIMIT 30",
                '"view_purchases"', "tx.commit()",
            ))
            store_guard = store_guard and ".administrator_account_history(digest, target, before)" in history_view
            store_guard = store_guard and all(marker in history_repo for marker in (
                "lock_administrator(&mut tx, digest).await?", "statement_timeout",
                "FROM account_role_events WHERE user_id=$1",
                "FROM account_book_creation_events WHERE user_id=$1",
                "FROM account_admin_session_revocation_events WHERE target_user_id=$1",
                ".bind(target)", "LIMIT 31", "tx.commit().await?",
            ))
            store_guard = store_guard and "support::account_inbox(&state, &digest, target).await" in body
            store_guard = store_guard and all(marker in support_view for marker in (
                ".admin_inbox(digest, Some(target), None, \"all\", 20)",
                ".admin_attention(digest)", "row.chat.requester_id != Some(target)",
                "escape_html(&row.chat.last_message_preview)",
            )) and all(marker in support_repo for marker in (
                "authorized(&mut tx, digest).await?", "FOR SHARE OF s,u,r",
                "r.role='administrator' AND r.is_active",
                "($1::bigint IS NULL OR requester_user_id=$1)", ".bind(requester)",
                "tx.commit().await",
            ))
        if not (creation_permission_route and guarded and write_guard and store_guard
                and operation in body
                and body.index("administrator(&state, &headers).await") < body.index(operation)):
            errors.append(f"{label}: creation permission lacks live administrator, CSRF, or atomic audit")
    admin_session_route = (
        entry["source"] == "crates/web/src/auth/admin_entry/sessions.rs"
        and admin_key in {
            ("GET", "/odmen/security/sessions", "page"),
            ("POST", "/odmen/security/sessions", "revoke"),
        }
    )
    audited_admin_sessions = admin_session_route and policy == "admin_session_management"
    if admin_session_route and not audited_admin_sessions:
        errors.append(f"{label}: administrator session policy downgraded")
    if policy == "admin_session_management":
        operator_guard = functions.get("operator", "")
        guarded = (
            "match operator(&state, &headers).await" in body
            and "Err(status) => return deny(status)" in body
            and all(marker in operator_guard for marker in (
                "session_token(headers)", "session_token_digest(&token)",
                "session_actor(&digest)", "if !actor.administrator",
                "StatusCode::UNAUTHORIZED", "StatusCode::FORBIDDEN",
            ))
        )
        evidence += "\n" + operator_guard
        operation = (
            ".administrator_session_overview(&digest, target)"
            if entry["method"] == "GET" else
            ".revoke_administrator_target_sessions(&digest, form.user_id, selected, &proof)"
        )
        repo = functions.get("__admin_session_repo", "")
        repository_guard = all(marker in repo for marker in (
            "requester.revoked_at IS NULL", "requester.expires_at>now()",
            "administrator.account_state='active'", "role.role='administrator'",
            "role.is_active", "LIMIT 50",
            "pg_advisory_xact_lock(18001,1)", "FOR UPDATE",
            "role='administrator' AND is_active FOR SHARE",
            "password.matches_hash(&hash)", "expires_at>clock_timestamp()",
            "WHERE user_id=$1 AND revoked_at IS NULL",
            "INSERT INTO account_admin_session_revocation_events", "tx.commit().await?",
        ))
        write_guard = entry["method"] == "GET" or all(marker in body for marker in (
            "state.cookies.same_origin(&headers)",
            "state.cookies.valid_csrf(&headers, &form.csrf_token)",
            "permit_auth_attempt(&key, 8, 600)",
            "verify_password_for_step_up(&password, &hash)",
            "Ok(None) => return deny(StatusCode::UNAUTHORIZED)",
        ))
        if not (audited_admin_sessions and guarded and repository_guard and write_guard
                and operation in body
                and body.index("operator(&state, &headers).await") < body.index(operation)):
            errors.append(f"{label}: admin sessions lack live authority, exact target, password/CSRF or atomic audit")
    # SEC-TRAFFIC: only the exact GET may expose fixed process aggregates.
    traffic_route = (
        entry["source"] == "crates/web/src/auth/admin_traffic.rs"
        and admin_key == ("GET", "/odmen/security/traffic", "page")
    )
    audited_traffic = traffic_route and policy == "admin_traffic_readonly"
    if traffic_route or policy == "admin_traffic_readonly":
        required = (
            "session_token(&headers)", "session_token_digest(&token)",
            "session_actor(&digest)", "if !actor.administrator",
            "return deny(StatusCode::UNAUTHORIZED)",
            "return deny(StatusCode::FORBIDDEN)",
            "return deny(StatusCode::SERVICE_UNAVAILABLE)",
            "super::honeypot::counts()", "crate::observability::login_summary()",
            "crate::observability::http_summary()", "private_response(",
            '"x-robots-tag"', "noindex, nofollow",
        )
        guarded = (
            audited_traffic and all(marker in body for marker in required)
            and body.count("return deny(StatusCode::UNAUTHORIZED)") == 2
            and body.index("session_token(&headers)") < body.index("session_actor(&digest)")
            < body.index("if !actor.administrator")
            < body.index("return deny(StatusCode::FORBIDDEN)")
            < body.index("super::honeypot::counts()")
            < body.index("private_response(")
        )
        if not guarded:
            errors.append(f"{label}: operator-only read-only traffic aggregates lack live guard")
    audited_surprises = (
        policy == "admin_surprises"
        and entry["source"] == "crates/web/src/auth/surprise_admin.rs"
        and admin_key in SURPRISE_ADMIN_HANDLERS
    )
    if audited_surprises:
        evidence += "\\n" + functions.get("administrator", "")
    if policy == "admin_surprises":
        if not audited_surprises:
            errors.append(f"{label}: surprise admin route is not reviewed")
        if not ("session_actor(" in evidence
                and "if !actor.administrator" in evidence
                and "StatusCode::FORBIDDEN" in evidence
                and "administrator(&state, &headers)" in body):
            errors.append(f"{label}: missing live surprise administrator guard")
        if entry["method"] in WRITES and not (
            "state.cookies.same_origin(&headers)" in body
            and "state.cookies.valid_csrf(&headers" in body
            and "PgSurprises::new" in body
        ):
            errors.append(f"{label}: missing origin/CSRF and actor-bound surprise mutation")
    audited_ratio_admin = (
        policy == "administrator"
        and entry["source"] == "crates/web/src/recommendation_http/mod.rs"
        and admin_key in {
            ("GET", "/odmen/recommendations", "admin::shares_page"),
            ("POST", "/odmen/recommendations", "admin::shares_submit"),
        }
        and "actor(&state, &headers).await" in body
        and "session_actor(" in evidence
        and "!verified.administrator" in evidence
        and "StatusCode::FORBIDDEN" in evidence
    )
    # Exact former /me administrator-only routes now use /odmen. The shared
    # admin::actor helper still requires a live PG-backed administrator; for
    # POST actions the origin-bound CSRF helper must remain reachable.
    audited_rec_admin_pages = (
        policy == "administrator"
        and entry["source"] == "crates/web/src/recommendation_http/mod.rs"
        and admin_key in {
            ("GET", "/odmen/recommendations/manage", "admin::page"),
            ("POST", "/odmen/recommendations/manage", "admin::form_control"),
            ("GET", "/odmen/recommendations/contextual", "admin::contextual::page"),
            ("POST", "/odmen/recommendations/contextual", "admin::contextual::form"),
            ("GET", "/odmen/recommendations/shelf-preview", "admin::shelf::page"),
        }
        and all(t in evidence for t in (
            "session_actor(", "!verified.administrator", "StatusCode::FORBIDDEN",
        ))
        and (entry["method"] == "GET" or (
            "same_origin(" in evidence and "valid_csrf(" in evidence
        ))
    )
    audited_continuation_admin = (
        policy == "administrator"
        and entry["source"] == "crates/web/src/auth.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/odmen/audience/continuations", "continuation_stats::administrator")
        and (continuation_admin_delegate or (
            all(marker in body for marker in (
                "session_token_digest(&token)", "session_actor(",
                "if !verified.administrator", "StatusCode::FORBIDDEN",
                "StatusCode::UNAUTHORIZED", ".stats_report(None, cursor)",
            ))
            and body.index("if !verified.administrator") < body.index(".stats_report(None, cursor)")
        ))
    )
    current_cover_route = (
        entry["source"] == "crates/web/src/auth/book_cover_preview.rs"
        and admin_key == ("GET", "/odmen/moderation/cover-preview/{kind}/{id}/{revision}/{slot}",
                          "admin_current_preview")
    )
    audited_current_cover = False
    if current_cover_route:
        cover_repo = _production((root / "crates/books/src/repositories/cover_slots/private_preview.rs")
                                 .read_text(encoding="utf-8"))
        cover_read = functions.get("read", "")
        cover_image = functions.get("image", "")
        lookup = ".moderation_current_preview(&digest, scope)"
        audited_current_cover = (
            policy == "scoped"
            and all(marker in body for marker in (
                "state.cookies.session_token(&headers)", "session_token_digest(&token)",
                "state.accounts.session_actor(&digest)", "Ok(Some(actor)) if actor.administrator",
                "StatusCode::FORBIDDEN", "StatusCode::UNAUTHORIZED",
                "ModerationCurrentCover::Replacement", "ModerationCurrentCover::Deletion",
                "ModerationCurrentCover::Control",
                "read(&state, &cover)", "!= Some(&cover)", "image(bytes)",
            ))
            and body.count(lookup) == 2
            and body.index("actor.administrator") < body.index(lookup)
            < body.index("read(&state, &cover)") < body.rindex(lookup) < body.index("image(bytes)")
            and all(marker in cover_repo for marker in (
                "role.role='administrator'", "role.is_active", "u.account_state='active'",
                "s.token_hash=$1 AND s.revoked_at IS NULL AND s.expires_at>now()",
                "NOT c.is_withdrawn", "NOT b.is_deleted", "c.revision=$4",
                "j.actor_user_id=b.owner_user_id", "j.status='done'",
                "r.id=$2 AND r.book_id=b.id AND r.state='pending'",
                "r.expected_slot_revision=$3 AND r.expected_slot_revision=c.revision",
                "r.job_id<>c.job_id", "b.lifecycle_status='pending_deletion'",
                "b.lifecycle_revision=$3", "r.request_revision=$3",
                "book_ordinary_deletion_decisions",
                "b.id=$2 AND b.visibility_status_revision=$3",
            ))
            and all(marker in cover_read for marker in (
                "get_bounded", "8 * 1024 * 1024", "Sha256::digest", "candidate.sha256",
                "candidate.size_bytes",
            ))
            and all(marker in cover_image for marker in (
                "private_response", "image/webp", "nosniff", "same-origin",
            ))
        )
        if not audited_current_cover:
            errors.append(f"{label}: approved cover preview lacks live role, exact queue/slot scope, verified bytes or recheck")
    if entry["template"].startswith(("/odmen", "/internal")) and policy != "deny" and not (
            audited_admin or audited_support or audited_refund or prepared_refund or approved_refund or rejected_refund or audited_payout
            or audited_s049 or audited_s049_book_admin or audited_s049_appeal_admin
            or audited_s049_paid_review or audited_s049_paid_appeal_admin
            or audited_s049_free_review or audited_s049_free_appeal_admin or audited_audience or audited_g09 or audited_surprises or audited_exposure or audited_editorial
            or audited_ratio_admin or audited_rec_admin_pages or audited_continuation_admin or admin_entry_proof or audited_s3_connection or audited_admin_sessions or audited_traffic or audited_book_creation or audited_current_cover):
        errors.append(f"{label}: admin/internal route requires separately reviewed role policy")
    if policy == "admin_free_comment_appeals":
        repo = _production((ROOT / "crates/social/src/repositories/free_comment_appeals.rs")
                           .read_text(encoding="utf-8"))
        operation = s049_free_appeal_admin.get(admin_key) if audited_s049_free_appeal_admin else None
        required = (
            "r.role='administrator' AND r.is_active",
            "s.revoked_at IS NULL", "s.expires_at>now()",
            "u.account_state='active'", "FOR SHARE OF s,u,r",
            "administrator(&mut tx, digest).await?",
            "social_free_comment_appeals",
            "e.moderation_action='hide_free_comment'",
        )
        guarded = bool(
            operation
            and "PgFreeCommentAppeals::new" in evidence
            and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
            and "session_user(&s, &headers)" in evidence
            and ".active_session_user(&digest)" in evidence
            and all(marker in repo for marker in required)
        )
        if operation == "decide":
            guarded = guarded and all(marker in evidence for marker in (
                "s.cookies.same_origin(&headers)",
                "s.cookies.valid_csrf(&headers, &form.csrf_token)",
            )) and all(marker in repo for marker in (
                "reviewer == original_reviewer",
                "FOR UPDATE OF c",
                "INSERT INTO social_free_comment_appeal_decisions",
                "UPDATE social_free_comment_appeals SET state=$2",
            ))
        if not guarded:
            errors.append(f"{label}: S049 free-appeal reviewer lacks live admin role, independent reviewer, CSRF or immutable audit")
    if policy == "admin_paid_comment_appeals":
        repo = _production((ROOT / "crates/social/src/repositories/paid_comment_appeals.rs")
                           .read_text(encoding="utf-8"))
        operation = s049_paid_appeal_admin.get(admin_key) if audited_s049_paid_appeal_admin else None
        required = (
            "r.role='administrator' AND r.is_active",
            "s.revoked_at IS NULL", "s.expires_at>now()",
            "u.account_state='active'", "FOR SHARE OF s,u,r",
            "administrator(&mut tx, digest).await?",
            "social_paid_comment_appeals",
            "e.moderation_action='hide_paid_comment'",
        )
        guarded = bool(
            operation
            and "PgPaidCommentAppeals::new" in evidence
            and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
            and "session_user(&s, &headers)" in evidence
            and ".active_session_user(&digest)" in evidence
            and all(marker in repo for marker in required)
        )
        if operation == "decide":
            guarded = guarded and all(marker in evidence for marker in (
                "s.cookies.same_origin(&headers)",
                "s.cookies.valid_csrf(&headers, &form.csrf_token)",
            )) and all(marker in repo for marker in (
                "reviewer == original_reviewer",
                "FOR UPDATE OF c",
                "INSERT INTO social_paid_comment_appeal_decisions",
                "UPDATE social_paid_comment_appeals SET state=$2",
            ))
        if not guarded:
            errors.append(f"{label}: S049 independent paid-appeal reviewer lacks locked role, separation of duties, CSRF or audit")
    if policy == "admin_free_comment_reports":
        repo = _production((ROOT / "crates/social/src/repositories/free_comment_reviews.rs")
                           .read_text(encoding="utf-8"))
        operation = s049_free_review_ops.get(admin_key) if audited_s049_free_review else None
        required = (
            "r.role='administrator' AND r.is_active",
            "s.revoked_at IS NULL", "s.expires_at>now()",
            "u.account_state='active'", "FOR SHARE OF s,u,r",
            "administrator(&mut tx, digest).await?",
        )
        guarded = bool(
            operation
            and "PgFreeCommentReviews::new" in evidence
            and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
            and "session_user(&s, &headers)" in evidence
            and ".active_session_user(&digest)" in evidence
            and all(marker in repo for marker in required)
        )
        if operation == "decide":
            guarded = guarded and all(marker in evidence for marker in (
                "s.cookies.same_origin(&headers)",
                "s.cookies.valid_csrf(&headers, &form.csrf_token)",
            )) and all(marker in repo for marker in (
                "FOR UPDATE", "INSERT INTO social_free_comment_review_events",
                "UPDATE social_free_comment_reports SET state=$2",
            ))
        if not guarded:
            errors.append(f"{label}: S049 free-comment reviews need locked administrator role, CSRF and audit")
    if policy == "admin_paid_comment_reports":
        repo = _production((ROOT / "crates/social/src/repositories/paid_comment_reviews.rs")
                           .read_text(encoding="utf-8"))
        operation = s049_paid_review_ops.get(admin_key) if audited_s049_paid_review else None
        required = (
            "r.role='administrator' AND r.is_active",
            "s.revoked_at IS NULL", "s.expires_at>now()",
            "u.account_state='active'", "FOR SHARE OF s,u,r",
            "administrator(&mut tx, session_digest).await?",
        )
        guarded = bool(
            operation
            and "PgPaidCommentReviews::new" in evidence
            and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
            and "session_user(&s, &headers)" in evidence
            and ".active_session_user(&digest)" in evidence
            and all(marker in repo for marker in required)
        )
        if operation == "decide":
            guarded = guarded and all(marker in evidence for marker in (
                "s.cookies.same_origin(&headers)",
                "s.cookies.valid_csrf(&headers, &form.csrf_token)",
            )) and all(marker in repo for marker in (
                "FOR UPDATE", "INSERT INTO social_paid_comment_review_events",
                "UPDATE social_paid_comment_reports SET state=$2",
            ))
        if not guarded:
            errors.append(f"{label}: S049 paid-comment review lacks locked administrator role, CSRF or immutable audit")
    if policy == "admin_g09":
        source = _production((ROOT / "crates/web/src/g09_operator.rs").read_text(encoding="utf-8"))
        review = _production((ROOT / "crates/storage/src/repositories/reconciliation_operator.rs").read_text(encoding="utf-8"))
        guard = all(token in evidence for token in (
            "authorize(&state, &headers).await",
            "session_actor(&session_token_digest(&token))",
            "actor.administrator",
            "StatusCode::UNAUTHORIZED",
            "StatusCode::FORBIDDEN",
        ))
        read_only = all(token in source for token in (
            "PgG09Operator::new", "PgPrivateInventory::new", "PgRegisteredAudit::new",
            "try_acquire_owned()", "for _ in 0..32",
        )) and all(token in review for token in (
            "LIMIT 40", "key_sha256", "valid_private_bucket(bucket)",
        ))
        write_guard = (
            entry["method"] != "POST"
            or all(token in body for token in (
                "state.cookies.same_origin(&headers)",
                "state.cookies.valid_csrf(&headers, &form.csrf_token)",
                "target(&dir, &kind)",
            ))
        )
        if not (audited_g09 and guard and read_only and write_guard):
            errors.append(f"{label}: G-09 admin role, CSRF or bounded read-only scan guard missing")
    seo_control = entry["source"] == "crates/web/src/auth/admin_seo.rs"
    if seo_control or policy == "admin_seo_rollout":
        actions = {
            ("GET", "/api/v1/odmen/seo-generations", "status"): ".seo_rollout(configured)",
            ("POST", "/api/v1/odmen/seo-generations/{id}/activate", "activate"): "SeoSwitch::Activate",
            ("POST", "/api/v1/odmen/seo-generations/{id}/rollback", "rollback"): "SeoSwitch::Rollback",
        }
        repo = _production((root / "crates/search/src/repositories/seo_rollout.rs")
                           .read_text(encoding="utf-8"))
        if not (seo_control and policy == "admin_seo_rollout" and admin_key in actions
                and actions[admin_key] in body
                and all(token in evidence for token in (
                    "administrator(&state, &headers)", "session_actor(&digest)",
                    "!actor.administrator", "preparation_generation()", "StatusCode::FORBIDDEN",
                )) and (entry["method"] == "GET" or (
                    "write(state, id, headers," in body
                    and "header::IF_MATCH" in evidence
                    and ".switch_seo_generation(&digest, configured, id, expected, operation)" in evidence
                    and all(token in repo for token in (
                        "FOR SHARE OF s,u,r", "r.role='administrator' AND r.is_active",
                        "s.revoked_at IS NULL", "u.account_state='active'", "FOR UPDATE",
                        "revision != expected", "verified_from(", "INSERT INTO seo_chapter_rollout_audit",
                        "tx.commit()",
                    ))))):
            errors.append(f"{label}: S060 requires administrator, reviewed target, CAS and live audit")
    if policy == "admin_outbox_retry":
        # G-07: requeue is authorized by the locked live role in the SAME
        # transaction as event mutation and append-only audit.
        repo = _production((ROOT / "crates/ingest/src/repositories/outbox_retry.rs")
                           .read_text(encoding="utf-8"))
        authorized_route = (
            entry["source"] == "crates/web/src/auth/admin_jobs.rs"
            and admin_key == ("POST", "/api/v1/odmen/jobs/{id}/retry", "retry")
        )
        handler_guard = all(token in evidence for token in (
            "session_actor(&digest)", "!actor.administrator",
            "state.cookies.same_origin(&headers)",
            "state.cookies.valid_csrf(&headers, csrf)",
            ".retry_dead_letter(&digest, &event_id)",
            "StatusCode::UNAUTHORIZED", "StatusCode::FORBIDDEN",
        ))
        persistence_guard = all(token in repo for token in (
            "supported_retry_event", "ChapterPublished", "reader.chapter.released",
            "chapter_release_fanout_v1", "user_notifications",
            "FOR SHARE OF s,u,r", "u.account_state='active'",
            "r.role='administrator' AND r.is_active",
            "s.revoked_at IS NULL", "FOR UPDATE",
            "dead_at IS NOT NULL", "lease_epoch=lease_epoch+1",
            "INSERT INTO g_outbox_admin_retry_audit",
            "tx.commit()", "NotRetryable",
        ))
        if not (authorized_route and handler_guard and persistence_guard):
            errors.append(f"{label}: G-07 retry lacks live administrator, CSRF, fencing or audit")
    if policy == "admin_comment_appeals":
        repo = _production((ROOT / "crates/social/src/repositories/book_comment_appeals.rs")
                           .read_text(encoding="utf-8"))
        operation = s049_appeal_admin.get(admin_key) if audited_s049_appeal_admin else None
        required = (
            "r.role='administrator' AND r.is_active",
            "s.revoked_at IS NULL", "s.expires_at>now()",
            "u.account_state='active'", "FOR SHARE OF s,u,r",
            "administrator(&mut tx, digest).await?",
            "social_book_comment_appeals",
        )
        guarded = bool(
            operation
            and "PgBookCommentAppeals::new" in evidence
            and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
            and "session_user(&s, &headers)" in evidence
            and ".active_session_user(&digest)" in evidence
            and all(marker in repo for marker in required)
        )
        if operation == "decide":
            guarded = guarded and all(marker in evidence for marker in (
                "s.cookies.same_origin(&headers)",
                "s.cookies.valid_csrf(&headers, &form.csrf_token)",
            )) and all(marker in repo for marker in (
                "original_reviewer == reviewer",
                "FOR UPDATE OF c",
                "INSERT INTO social_book_comment_appeal_decisions",
                "UPDATE social_book_comment_appeals SET state=$2",
            ))
        if not guarded:
            errors.append(f"{label}: S049 independent appeal review lacks locked admin role, CSRF or audit")
    if policy == "admin_book_reports":
        repo = _production((ROOT / "crates/social/src/repositories/book_content_reports.rs")
                           .read_text(encoding="utf-8"))
        operation = s049_book_admin.get(admin_key) if audited_s049_book_admin else None
        required_repo = (
            "r.role='administrator' AND r.is_active",
            "s.revoked_at IS NULL",
            "s.expires_at>now()",
            "u.account_state='active'",
            "FOR SHARE OF s,u,r",
            "administrator(&mut tx, session_digest).await?",
        )
        guarded = bool(
            operation
            and "PgBookContentReports::new" in evidence
            and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
            and "session_user(&s, &headers)" in evidence
            and ".active_session_user(&digest)" in evidence
            and all(marker in repo for marker in required_repo)
        )
        if operation == "decide":
            guarded = guarded and all(marker in evidence for marker in (
                "s.cookies.same_origin(&headers)",
                "s.cookies.valid_csrf(&headers, &form.csrf_token)",
            )) and all(marker in repo for marker in (
                "FOR UPDATE", "INSERT INTO social_book_content_review_events",
                "UPDATE social_book_content_reports SET state=$2",
            ))
        if operation == "pending" and "review_inbox::queue" in body:
            unified = _production((root / "crates/web/src/auth/book_shares/review_inbox.rs")
                                  .read_text(encoding="utf-8"))
            inbox = _production((root / "crates/social/src/repositories/admin_review_inbox.rs")
                                .read_text(encoding="utf-8"))
            guarded = guarded and all(marker in body for marker in (
                "if query.has_unified_fields()",
                "review_inbox::queue(&s, &headers, &digest, query).await",
            )) and body.index("session_user(&s, &headers)") < body.index("review_inbox::queue")
            guarded = guarded and all(marker in unified for marker in (
                "PgAdminReviewInbox::new", ".page(digest, filters)", "Err(error) => return deny(status(error))",
                "super::private_page(", "render_review_workspace",
            )) and all(marker in inbox for marker in (
                "book_content_reports::administrator", "filters.validate()?",
                "administrator(&mut tx, digest).await?", "statement_timeout",
                "lock_timeout", "REPEATABLE READ", "tx.commit().await?",
            )) and inbox.index("administrator(&mut tx, digest)") < inbox.index("sqlx::query_as(COUNTS)")
        if not guarded:
            errors.append(f"{label}: S049 administrator-only complaint review lacks live role, audit or CSRF")
    if policy == "admin_share_reports":
        repo = _production((ROOT / "crates/social/src/repositories/book_share_reports.rs")
                           .read_text(encoding="utf-8"))
        operation = s049_report_ops.get(admin_key) if audited_s049 else None
        required_repo = (
            "r.role='administrator' AND r.is_active",
            "s.revoked_at IS NULL",
            "s.expires_at>now()",
            "u.account_state='active'",
            "FOR SHARE OF s,u,r",
            "administrator(&mut tx, session_digest).await?",
        )
        guarded = bool(
            operation
            and "PgBookShareReports::new" in evidence
            and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
            and "session_digest(&s, &headers)" in evidence
            and "session_token_digest(&token)" in evidence
            and all(marker in repo for marker in required_repo)
        )
        if operation == "decide":
            guarded = guarded and all(marker in evidence for marker in (
                "s.cookies.same_origin(&headers)",
                "s.cookies.valid_csrf(&headers, &form.csrf_token)",
            )) and all(marker in repo for marker in (
                "FOR UPDATE", "INSERT INTO social_book_share_report_reviews",
                "UPDATE social_book_share_reports SET state=$2",
            ))
        if not guarded:
            errors.append(f"{label}: S049 administrator report review must retain locked role, session, CSRF and audited decision")
    if policy == "admin_payout":
        repo = _production((ROOT / "crates/commerce/src/repositories/creator_payout_admin.rs")
                           .read_text(encoding="utf-8"))
        operation = payout_admin_ops.get(admin_key) if audited_payout else None
        required_repo = (
            "s.revoked_at IS NULL",
            "s.expires_at>clock_timestamp()",
            "u.account_state='active'",
            "r.role='administrator' AND r.is_active",
            "FOR SHARE OF s,u,r",
            "Self::active_administrator(&mut tx, session_digest).await?",
        )
        guarded = bool(
            operation
            and "PgCreatorPayoutAdmin::new" in evidence
            and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
            and "session_user(&state, &headers)" in evidence
            and "session_token_digest(&token)" in evidence
            and all(marker in repo for marker in required_repo)
        )
        if operation == "filtered":
            guarded = guarded and all(marker in repo for marker in (
                "INSERT INTO finance_creator_payout_admin_audit",
                "ORDER BY id DESC LIMIT 31", "ORDER BY id ASC LIMIT 31", "tx.commit()",
            ))
        if operation == "reject_once":
            guarded = guarded and all(marker in evidence for marker in (
                "!rejection_enabled()",
                "state.cookies.same_origin(&headers)",
                "state.cookies.valid_csrf(&headers, &form.csrf_token)",
            )) and all(marker in repo for marker in (
                "FROM finance_creator_payout_requests WHERE id=$1 FOR UPDATE",
                "SET state='rejected'",
                "INSERT INTO finance_creator_payout_admin_audit",
            ))
        if operation == "approval_readiness":
            quote_repo = _production((
                ROOT / "crates/commerce/src/repositories/creator_payout_admin/approval_readiness.rs"
            ).read_text(encoding="utf-8"))
            guarded = guarded and "!quote_enabled()" in evidence and all(
                marker in quote_repo for marker in (
                    "Self::active_administrator(&mut tx, session_digest).await?",
                    "FOR NO KEY UPDATE",
                    "WHERE id=$1 AND user_id=$2 FOR SHARE",
                    "PgCreatorFinance::totals_in(&mut tx, recipient)",
                    "INSERT INTO finance_creator_payout_approval_read_audit",
                    "tx.commit()",
                )
            ) and "UPDATE reader_wallet_accounts" not in quote_repo
        if operation == "posting_intent":
            # Exact sibling helper is part of this reviewed route's evidence
            # only when the POST handler actually invokes the opt-in gate.
            if re.search(r"!\s*enabled\s*\(\)", body):
                evidence += "\n" + functions.get("enabled", "")
            posting_repo = _production((
                ROOT / "crates/commerce/src/repositories/creator_payout_posting.rs"
            ).read_text(encoding="utf-8"))
            issuer_repo = _production((
                ROOT / "crates/accounts/src/repositories/step_up.rs"
            ).read_text(encoding="utf-8"))
            # S039 HTTP approval must be opt-in, csrf-checked and password-
            # confirmed; it may only invoke the atomic internal D posting.
            guarded = guarded and all(marker in evidence for marker in (
                "!enabled()",
                "TOR_S039_PAYOUT_POST_HTTP_ENABLED",
                "state.cookies.same_origin(&headers)",
                "state.cookies.valid_csrf(&headers, &form.csrf_token)",
                ".posting_intent(&digest, id)",
                "intent.amount_minor",
                "permit_auth_attempt(&attempt_key, 6, 600)",
                "password_hash_for_user(actor)",
                "password_jobs",
                "verify_password_for_step_up",
                "issue_administrator_payout_step_up(",
                "payout_step_up_payload_digest(",
                "PgCreatorPayoutPosting::new",
                ".approve_once(actor, &digest, &proof, id, intent.amount_minor, reason)",
            )) and all(marker in posting_repo for marker in (
                "FOR SHARE OF r,u",
                "WHERE user_id=$1 AND currency='RUB' FOR UPDATE",
                "WHERE id=$1 AND user_id=$2 FOR UPDATE",
                "step_up_used_at",
                "finance_creator_payout_postings",
                "tx.commit()",
            )) and all(marker in issuer_repo for marker in (
                "finance.payout.post.v1",
                "verified_password.matches_hash(&stored_hash)",
                "step_up_proof_hash",
            ))
        if not guarded:
            errors.append(f"{label}: S039 missing live admin role, immutable audit or CSRF")
    if policy == "admin_refund":
        operation = refund_view_handlers.get(admin_key) if audited_refund else None
        guarded = ("session_user(&state, &headers)" in evidence
                   and "session_digest_from(&state, &headers)" in evidence)
        if operation == "filtered":
            repo = _production((root / "crates/commerce/src/repositories/refund_admin_review.rs")
                               .read_text(encoding="utf-8"))
            search_repo = _production((root / "crates/commerce/src/repositories/admin_support_refunds.rs")
                                      .read_text(encoding="utf-8"))
            guarded = guarded and all(marker in body for marker in (
                "PgRefundAdminReview::new", ".filtered(",
                "PgSupportRefunds::new", ".search(&digest, term)",
                "queue::render(&state, &headers, filter, page)",
            )) and bool(re.search(
                r"\.filtered\(\s*&digest,\s*query\.before,\s*filter\.state\(\),\s*filter\.purchase_id,\s*query\.after,?\s*\)",
                body,
            )) and all(marker in repo for marker in (
                "s.revoked_at IS NULL", "s.expires_at>clock_timestamp()",
                "u.account_state='active'", "a.role='administrator' AND a.is_active",
                "FOR SHARE OF s,u,a", ".bind(session_digest.as_slice())",
                "INSERT INTO finance_direct_refund_admin_access_audit",
                "tx.commit()", "ORDER BY q.id DESC LIMIT 31", "ORDER BY q.id ASC LIMIT 31",
            )) and all(marker in search_repo for marker in (
                "FOR SHARE OF s,u,a", "INSERT INTO finance_direct_refund_admin_access_audit",
            ))
            history_repo = _production((root / "crates/commerce/src/repositories/refund_admin_review/history.rs")
                                        .read_text(encoding="utf-8"))
            guarded = guarded and all(marker in body for marker in (
                'Some("history")', "history::Filter::parse(&query)",
                ".history(",
                "return history::render(filter, page)",
            )) and bool(re.search(
                r"\.history\(\s*&digest,\s*filter\.kind,\s*filter\.user_id,\s*filter\.before,\s*filter\.after,?\s*\)",
                body,
            )) and all(marker in history_repo for marker in (
                "s.revoked_at IS NULL", "s.expires_at>clock_timestamp()",
                "u.account_state='active'", "a.role='administrator' AND a.is_active",
                "FOR SHARE OF s,u,a", ".bind(session_digest.as_slice())",
                "INSERT INTO finance_direct_refund_admin_access_audit",
                "INSERT INTO finance_creator_payout_admin_audit",
                "ORDER BY micros DESC,kind DESC,id DESC LIMIT 31",
                "ORDER BY micros ASC,kind ASC,id ASC LIMIT 31", "tx.commit()",
            ))
        elif operation == "user_purchases":
            guarded = guarded and "PgSupportRefunds::new" in evidence
            guarded = guarded and ".user_purchases(&digest, user_id, cursor.before)" in evidence
        else:
            guarded = False
        if not guarded:
            errors.append(f"{label}: S036 administrator view requires live role and audited SQL read")
    if policy == "admin_refund_prepare":
        repo = _production((ROOT / "crates/commerce/src/repositories/admin_support_refunds.rs")
                            .read_text(encoding="utf-8"))
        guarded = (prepared_refund and
                   "PgSupportRefunds::new" in evidence and
                   ".prepare_once(" in evidence and
                   "session_user(&state, &headers)" in evidence and
                   "state.cookies.same_origin(&headers)" in evidence and
                   "state.cookies.valid_csrf(&headers, &form.csrf_token)" in evidence and
                   "Self::administrator(&mut tx, digest).await?" in repo and
                   "INSERT INTO finance_support_refund_intents" in repo and
                   "INSERT INTO admin_action_audit" in repo)
        if not guarded:
            errors.append(f"{label}: S036 prepare must bind support, live administrator, CSRF and immutable audit")
    if rejection_route or policy == "admin_refund_reject":
        required = (
            "!enabled(&state)", "return deny(StatusCode::NOT_FOUND)",
            "session_token(&headers)", "session_actor(&session_digest)",
            "if !verified.administrator", "return deny(StatusCode::FORBIDDEN)",
            "state.cookies.same_origin(&headers)", "state.cookies.valid_csrf(&headers",
            "permit_auth_attempt(&attempt_key, 6, 600)",
            "verify_password_for_step_up(&password, &password_hash)",
            "rejection_step_up_payload_digest(actor, request, revision, reason)",
            ".issue_administrator_refund_rejection_step_up(",
        )
        enabled = functions.get("enabled", "")
        repo_path = root / "crates/commerce/src/repositories/refund_decisions.rs"
        repo = _strip_comments(_production(repo_path.read_text(encoding="utf-8")))
        repo_required = (
            "finance.refund.reject.v1", "r.role='administrator' AND r.is_active",
            "u.account_state='active'", "FOR SHARE OF r,u", "FOR UPDATE",
            "step_up_scope=$4", "step_up_resource_id=$5", "step_up_revision=$6",
            "step_up_payload_digest=$7", "step_up_expires_at>clock_timestamp()",
            "($8 OR step_up_used_at IS NULL)", ".bind(replayed)",
            "SET state='rejected'", "WHERE id=$1 AND state='pending' AND revision=$5",
            "tx.commit()",
        )
        rejection_call = re.search(
            r"\.reject_once\s*\(\s*actor,\s*&session_digest,\s*&proof_token,\s*request,\s*revision,\s*reason,?\s*\)",
            body,
        )
        if not (
            rejected_refund and all(marker in body for marker in required)
            and all(marker in enabled for marker in (
                "state.paid_checkout_enabled", "TOR_ADMIN_SUPPORT_REFUNDS_ENABLED",
                "TOR_REFUND_REJECTION_HTTP_ENABLED",
            ))
            and all(marker in repo for marker in repo_required)
            and body.index("if !verified.administrator") < body.index("permit_auth_attempt(")
            and body.index("verify_password_for_step_up(") < body.index(".issue_administrator_refund_rejection_step_up(")
            and rejection_call
        ):
            errors.append(f"{label}: S036 rejection lacks separate opt-in, live role, CSRF, fresh scoped proof or atomic transition")
    if policy == "admin_refund_approve":
        required = (
            "!enabled(&state)",
            "session_user(&state, &headers)",
            "state.cookies.same_origin(&headers)",
            "state.cookies.valid_csrf(&headers",
            "permit_auth_attempt(&attempt_key, 6, 600)",
            "verify_password_for_step_up(&password, &password_hash)",
            "approval_step_up_payload_digest(actor, request, revision, reason)",
            ".issue_administrator_refund_step_up(",
        )
        approval_call = re.search(
            r"\.approve_once\s*\(\s*actor,\s*&session_digest,\s*&proof_token,\s*request,\s*revision,\s*reason,?\s*\)",
            evidence,
        )
        if not approved_refund or not all(marker in evidence for marker in required) or not approval_call:
            errors.append(f"{label}: S036 approval must retain live administrator session, fresh password, one-use proof, CSRF, opt-in and transactional approval")
    if policy == "admin_mail":
        method = ADMIN_MAIL_HANDLERS.get(admin_key) if audited_admin else None
        if not method:
            errors.append(f"{label}: unreviewed admin mail action")
        elif not (
            re.search(r"\bactor\s*\(\s*&state\s*,\s*&headers\s*\)", body)
            and re.search(rf"\.{method}\s*\(\s*&digest\b", body)
            and "PgAdminMail::new" in evidence
            and "session_token_digest" in evidence
        ):
            errors.append(f"{label}: missing session-bound audited admin mail repository call")
    if policy == "support_admin":
        if not audited_support:
            errors.append(f"{label}: unreviewed support administrator route")
        if not ("session_actor(" in evidence
                and "if !actor.administrator" in evidence
                and "StatusCode::FORBIDDEN" in evidence):
            errors.append(f"{label}: missing live support administrator role guard")
        if entry["handler"] == "index" and entry["source"] == "crates/web/src/auth/support_admin.rs":
            projection = _production((root / "crates/support/src/repositories/attention.rs")
                                     .read_text(encoding="utf-8"))
            guarded_inbox = all(marker in body for marker in (
                "administrator(&state, &headers).await",
                "state.cookies.session_token(&headers)", "session_token_digest(&token)",
                ".admin_attention(&digest)", ".admin_inbox(&digest, None, query.before, filter, 100)",
            )) and all(marker in projection for marker in (
                "s.token_hash=$1", "s.revoked_at IS NULL", "s.expires_at>now()",
                "u.account_state='active'", "r.role='administrator' AND r.is_active",
                "FOR SHARE OF s,u,r", "authorized(&mut tx, digest).await?",
                "statement_timeout", "tx.commit().await",
            ))
            if not guarded_inbox:
                errors.append(f"{label}: missing actor-bound support administrator operation")
        elif not _contains_scoped_call(evidence, {"admin_chats", "admin_messages", "admin_send", "admin_mark_read", "admin_set_closed"}):
            errors.append(f"{label}: missing actor-bound support administrator operation")
    if policy == "support_requester":
        allowed = (entry["source"] == "crates/web/src/auth/support.rs"
                   and admin_key in SUPPORT_REQUESTER_HANDLERS)
        identity = functions.get("__support_identity", "")
        if not (allowed
                and "support_identity::resolve(&state, &headers)" in evidence
                and re.search(r"\b(?:messages|send|json_send)\s*\(\s*&who", evidence)
                and "session_user(state, headers)" in identity
                and "valid_token(t)" in identity
                and '"tor-support:{token}"' in identity):
            errors.append(f"{label}: missing support requester capability boundary")
    if entry["template"].startswith("/moderation/"):
        allowed_moderation = {
            ("GET", "/moderation/books/{id}/cover/card.webp", "registration_preview"): "crates/web/src/auth/book_cover_preview.rs",
            ("GET", "/moderation/books", "home"): "crates/web/src/auth/moderation_books.rs",
            ("GET", "/moderation/books/control", "page"): "crates/web/src/auth/moderation_books.rs",
            ("POST", "/moderation/books/{id}/hold", "submit"): "crates/web/src/auth/moderation_books.rs",
            ("POST", "/moderation/books/{id}/visibility", "submit_visibility"): "crates/web/src/auth/moderation_books.rs",
            ("GET", "/moderation/books/deletions", "deletion_queue"): "crates/web/src/auth/moderation_books.rs",
            ("POST", "/moderation/books/{id}/deletion", "review_deletion"): "crates/web/src/auth/moderation_books.rs",
            ("GET", "/moderation/layers/covers", "queue"): "crates/web/src/auth/package_covers.rs",
            ("GET", "/moderation/teams/media", "queue"): "crates/web/src/auth/team_media_moderation.rs",
            ("GET", "/moderation/teams/media/{id}/preview", "preview"): "crates/web/src/auth/team_media_moderation.rs",
            ("POST", "/moderation/teams/media/{id}/decision", "decide"): "crates/web/src/auth/team_media_moderation.rs",
            ("GET", "/moderation/layers/covers/{id}/preview", "moderator_preview"): "crates/web/src/auth/package_covers.rs",
            ("POST", "/moderation/layers/covers/{id}/decision", "decide"): "crates/web/src/auth/package_covers.rs",
            ("GET", "/moderation/covers", "page"): "crates/web/src/auth/moderation_covers.rs",
            ("GET", "/moderation/covers/{id}/preview", "preview"): "crates/web/src/auth/moderation_covers.rs",
            ("POST", "/moderation/covers/{id}/decision", "decide"): "crates/web/src/auth/moderation_covers.rs",
            ("POST", "/moderation/books/{id}/cover-withdraw", "submit_withdrawal"): "crates/web/src/auth/moderation_covers.rs",
            ("GET", "/moderation/books/{id}/cover-history", "history"): "crates/web/src/auth/moderation_covers.rs",
            ("GET", "/moderation/books/registrations", "queue"): "crates/web/src/auth/moderation_registration.rs",
            ("POST", "/moderation/books/{id}/registration", "decide"): "crates/web/src/auth/moderation_registration.rs",
            ("GET", "/moderation/books/{id}/registration-history", "history"): "crates/web/src/auth/moderation_registration.rs",
            ("GET", "/moderation/books/{id}/history", "book_history"): "crates/web/src/auth/moderation_book_history.rs",
            ("GET", "/moderation/books/reviews", "reviewed_index"): "crates/web/src/auth/moderation_book_history.rs",
            ("GET", "/moderation/books/alerts", "page"): "crates/web/src/auth/moderation_overdue_inbox.rs",
        }
        if (allowed_moderation.get(admin_key) != entry["source"]
                or policy != "scoped"):
            errors.append(f"{label}: unreviewed moderator capability surface")
        if not ("session_actor(&digest)" in evidence
                and "actor.moderator || actor.administrator" in evidence
                and "StatusCode::FORBIDDEN" in evidence
                and "StatusCode::UNAUTHORIZED" in evidence):
            errors.append(f"{label}: moderator route lacks live A role guard")
    if entry["template"].startswith("/ops/") and policy not in {"deny", "operator"}:
        errors.append(f"{label}: operator route requires independently reviewed credential")


    # S009 public collection detail also serves an owner's private collection.
    # Guest access is legitimate, but the E repository must constrain every
    # private read by the identity returned from a live A session.
    collection_detail = (
        entry["source"] == "crates/web/src/auth/collections.rs"
        and (entry["method"], entry["template"], entry["handler"])
            == ("GET", "/collections/{id}", "detail")
        and policy == "scoped"
    )
    collection_detail_guarded = False
    if collection_detail:
        reader = functions.get("viewer", "")
        collection_repo = _production((ROOT / "crates/social/src/repositories/book_collections.rs")
                                      .read_text(encoding="utf-8"))
        collection_detail_guarded = bool(
            re.search(r"\bviewer\s*\(\s*&s\s*,\s*&h\s*\)", body)
            and ".session_token(h)" in reader
            and "active_session_user(&session_token_digest(&raw))" in reader
            and re.search(r"\.detail\s*\(\s*viewer\s*,\s*id\s*\)", body)
            and "WHERE id=$1 AND deleted_at IS NULL" in collection_repo
            and "(visibility='public' OR owner_user_id=$2)" in collection_repo
            and ".bind(viewer)" in collection_repo
            and "ok_or(CollectionError::NotFound)" in collection_repo
        )
        if not collection_detail_guarded:
            errors.append(f"{label}: collection private read lacks live session-bound owner gate")
        else:
            evidence += "\n" + reader
    # TEAM-02B: public storefront with a verified member-only preview.
    # Prove the exact optional-session and SQL authorization chain.
    team_storefront = (
        entry["source"] == "crates/web/src/auth/teams.rs"
        and admin_key == ("GET", "/teams/{slug}", "canonical::show")
    )
    team_storefront_guarded = False
    if team_storefront:
        reader = functions.get("viewer", "")
        repo = _strip_comments(_production(
            (root / "crates/books/src/repositories/translation_teams/slugs.rs")
            .read_text(encoding="utf-8")))
        team_storefront_guarded = bool(
            policy == "scoped"
            and "viewer(&s, &headers).await" in body
            and "let actor = match viewer" in body
            and ".session_token(headers)" in reader
            and "active_session_user(&session_token_digest(&token))" in reader
            and ".resolve_visible_slug(actor, &slug)" in body
            and "Err(error) => return team_error(error)" in body
            and "if slug != address.canonical_slug" in body
            and "if address.published" in body
            and ".public_storefront(" in body
            and "viewer.id=$1 AND viewer.account_state='active'" in repo
            and "t.owner_user_id=viewer.id OR EXISTS" in repo
            and "m.team_id=t.id AND m.user_id=viewer.id" in repo
            and "FROM address WHERE published OR can_manage" in repo
            and ".bind(actor)" in repo
            and ".bind(slug)" in repo
            and "result.ok_or(TeamError::Missing)" in repo
        )
        picker_http = _strip_comments(_production(
            (root / "crates/web/src/auth/teams/picker.rs").read_text(encoding="utf-8")))
        picker_repo = _strip_comments(_production(
            (root / "crates/books/src/repositories/translation_team_books/picker.rs")
            .read_text(encoding="utf-8")))
        compact_picker = re.sub(r"\s+", "", picker_repo)
        team_storefront_guarded = team_storefront_guarded and bool(
            "if query.pick.unwrap_or(false) && !address.can_manage" in body
            and "picker::load(" in body
            and ".owned_picker(actor," in re.sub(r"\s+", "", picker_http)
            and "require_live(&muttx,actor,session_digest).await?" in compact_picker
            and "require_team_member(&muttx,actor,team).await?" in compact_picker
            and "WHERE b.owner_user_id=$1 AND NOT b.is_deleted AND NOT b.admin_hold" in picker_repo
            and "m.is_active AND m.role='owner'" in picker_repo
        )
        membership_http = _strip_comments(_production(
            (root / "crates/web/src/auth/teams/members.rs").read_text(encoding="utf-8")))
        membership_repo = _strip_comments(_production(
            (root / "crates/books/src/repositories/translation_team_books/membership.rs")
            .read_text(encoding="utf-8")))
        team_storefront_guarded = team_storefront_guarded and bool(
            "if address.can_manage && tab == StorefrontTab::Members" in body
            and "membership::panel(&s, actor, digest, &address, after, &csrf).await" in body
            and "if !address.is_owner" in membership_http
            and ".managed_roster(" in membership_http
            and "require_live(&mut tx, actor, digest).await?" in membership_repo
            and "WHERE id=$2 AND owner_user_id=$1 FOR SHARE" in membership_repo
            and "WHERE team_id=$1" in membership_repo
        )
        application_http = _strip_comments(_production(
            (root / "crates/web/src/auth/teams/applications.rs").read_text(encoding="utf-8")))
        application_repo = _strip_comments(_production(
            (root / "crates/books/src/repositories/translation_team_invites/applications.rs")
            .read_text(encoding="utf-8")))
        application_service = _strip_comments(_production(
            (root / "crates/books/src/services/translation_teams.rs")
            .read_text(encoding="utf-8")))
        team_storefront_guarded = team_storefront_guarded and bool(
            "if address.published && !address.can_manage" in body
            and "applications::offer(&s, actor.zip(digest.as_ref()), &address, &csrf).await" in body
            and "if address.is_owner" in body
            and "applications::owner_panel(" in body
            and "if !address.is_owner" in application_http
            and ".recruitment(identity, address.team_id)" in application_http
            and ".incoming(actor, digest, address.team_id, before)" in application_http
            and ".recruitment(identity, team).await" in application_service
            and ".incoming_applications(actor,digest,team,before).await" in re.sub(r"\s+", "", application_service)
            and "Some((actor, digest)) => self.application_transaction(actor, digest).await?" in application_repo
            and "a.applicant_user_id=$2" in application_repo
            and "WHERE t.id=$1 AND (t.public_profile_enabled OR t.owner_user_id=$2)" in application_repo
            and "WHERE a.team_id=$1 AND t.owner_user_id=$2 AND a.status='pending'" in application_repo
        )
        if not team_storefront_guarded:
            errors.append(f"{label}: Team address lacks reviewed public/member gate")
        else:
            evidence += "\n" + reader
    if policy in PROTECTED:
        if not (re.search(r"\b(?:session_user|session_actor|active_session_user)\s*\(", evidence)
                or (audited_s049 and "session_digest(&s, &headers)" in evidence
                    and "session_token_digest(&token)" in evidence)):
            errors.append(f"{label}: missing verified PG session guard")
        # Only reviewed reader/library routes may carry their own fixed return.
        # Never allow an arbitrary dynamic redirect to satisfy a session guard.
        fixed_reader_return = (
            entry["template"] == "/read/{id}"
            and entry["handler"] == "private_reader::page"
            and "Path(id): Path<u64>" in evidence
            and "Ok(None) =>" in evidence
            and 'format!("/login?next=/read/{id}")' in evidence
            and "return private_response(Redirect::to(&destination), &[])" in evidence
        )
        # The new-book form may only return to its exact local path.
        fixed_book_create_return = (
            entry["template"] == "/me/books/new"
            and entry["handler"] == "book_registration_http::new_page"
            and "Ok(None) =>" in evidence
            and 'Redirect::to("/login?next=/me/books/new")' in evidence
        )
        library_return_route = (
            entry["source"] == "crates/web/src/auth.rs"
            and (entry["method"], entry["template"], entry["handler"])
                == ("GET", "/me/library", "library_page::my_library")
        )
        fixed_library_return = (
            library_return_route
            and "let Some(token) = state.cookies.session_token(&headers) else {" in evidence
            and evidence.count('Redirect::to("/login?next=/me/library")') == 2
            and 'Ok(None) => return private_response(Redirect::to("/login?next=/me/library"), &[])'
                in evidence
        )
        # The private reader needs its fixed chapter-local login redirect.
        # An unrelated unauthorized branch must not mask removal of that guard.
        if entry["template"] == "/read/{id}" and entry["handler"] == "private_reader::page":
            if not fixed_reader_return:
                errors.append(f"{label}: session failure does not explicitly deny/redirect")
        elif library_return_route:
            if not fixed_library_return:
                errors.append(f"{label}: session failure does not explicitly deny/redirect")
        elif not (
            "StatusCode::UNAUTHORIZED" in evidence
            or 'Redirect::to("/login")' in evidence
            or fixed_book_create_return
            or collection_detail_guarded
            or team_storefront_guarded
            or admin_entry_proof  # exact reviewed 404 for guest/nonadmin
        ):
            errors.append(f"{label}: session failure does not explicitly deny/redirect")
    if policy in {"scoped", "owner"}:
        proof = SCOPE_CALLS if policy == "scoped" else OWNER_CALLS
        # Shared write helpers contain both calls; each route must prove its own.
        if collection_detail:
            proof = {"detail"}
        elif policy == "scoped" and entry["template"] == "/me/books/{id}/follow":
            proof = {"follow"}
        elif policy == "scoped" and entry["template"] == "/me/books/{id}/unfollow":
            proof = {"unfollow"}
        mail_calls = {
            "mail::index": {"mailbox"}, "mail::start": {"start"},
            "mail::conversation": {"messages"}, "mail::poll": {"messages"}, "mail::send": {"send"},
            "mail::block": {"set_block"},
            "mail_api::get": {"messages", "mailbox"}, "mail_api::post": {"send_to_peer"},
            "friendship::request": {"request"}, "friendship::remove": {"remove"},
            "friendship::block": {"set_block"},
            "group_mail::index": {"list"},
            "group_mail::create": {"create"},
            "group_mail::detail": {"get", "messages"},
            "group_mail::poll": {"messages", "messages_after"},
            "group_mail::send": {"send"},
            "group_mail::leave": {"leave"},
            "group_mail::transfer": {"propose_transfer"},
            "group_mail::disband": {"disband"},
            "mail_book_previews::page": {"private_mail_title_for_member"},
            "book_rooms::page": {"overview"},
            "book_rooms::join": {"join"},
            "book_rooms::send": {"send"},
            "book_rooms::leave": {"leave"},
        }
        proof = mail_calls.get(entry["handler"], proof)
        if entry["source"] == "crates/web/src/auth/author_price_defaults.rs":
            proof = {"update_owned_chapter_price_default"} if (
                policy == "owner" and entry["method"] == "POST"
                and entry["template"] == "/me/books/{id}/settings/chapter-price"
                and entry["handler"] == "save_book"
            ) else set()
        if entry["source"] == "crates/web/src/auth/book_origin_metadata/guest_reading.rs":
            proof = {"prepare_guest_reading"} if (
                policy == "owner" and entry["method"] == "POST"
                and entry["template"] == "/me/books/{id}/settings/guest-reading"
                and entry["handler"] == "save"
            ) else set()
        # E-12 is book-team triage, not owner-only chapter publishing.
        if policy == "scoped" and entry["handler"] == "text_issues::author_page":
            proof = {"author_page"}
        elif policy == "scoped" and entry["handler"] == "text_issues::change_status":
            proof = {"update_status"}
        if entry["source"] == "crates/web/src/auth/group_mail/transfers.rs":
            proof = {
                "inbox": {"pending_transfer_incoming", "pending_transfer_outgoing"},
                "accept": {"accept_transfer"}, "decline": {"decline_transfer"},
                "revoke": {"revoke_transfer"},
            }.get(entry["handler"], proof)
        if entry["source"] == "crates/web/src/auth/group_mail/invitations.rs":
            proof = {
                "inbox": {"pending_for"}, "invite_page": {"pending_sent"},
                "invite": {"invite"}, "accept": {"accept_invite"},
                "decline": {"decline_invite"}, "revoke": {"revoke_invite"},
            }.get(entry["handler"], proof)
        if entry["source"] == "crates/web/src/auth/notifications.rs":
            proof = {
                "page": {"list_section"}, "mark_one": {"mark_read"},
                "mark_all": {"mark_all_read"}, "save_preferences": {"set_preferences"},
            }.get(entry["handler"], proof)
        # The Layer form/JSON route delegates a *session-derived* actor into
        # one shared financial command. Do not call that delegation scoped
        # without proving the wallet, command and authoritative PG buy binding.
        layer_delegates = {
            ("POST", "/layers/{layer_id}/purchase", "buy_form"):
                r"layer_checkout_api::charge\s*\(\s*&state\s*,\s*actor\s*,",
            ("POST", "/api/v1/layers/{layer_id}/purchase", "layer_checkout_api::buy"):
                r"\bcharge\s*\(\s*&state\s*,\s*actor\s*,",
        }
        layer_pattern = layer_delegates.get(admin_key)
        if admin_key == ("POST", "/layers/{layer_id}/feedback", "feedback_form"):
            # Feedback is not a payment or a verified-buyer grant. Require
            # all three mutations to bind the same authenticated session
            # and prove the reviewed guarded repository, not a policy label.
            feedback_repo = _strip_comments(_production(
                (root / "crates/commerce/src/repositories/layer_feedback.rs")
                .read_text(encoding="utf-8")))
            compact_body = re.sub(r"\s+", "", body)
            compact_repo = re.sub(r"\s+", "", feedback_repo)
            scoped = (
                entry["source"] == "crates/web/src/auth/layer_storefront.rs"
                and policy == "scoped"
                and all(marker in compact_body for marker in (
                    "session_user(&state,&headers).await",
                    "state.cookies.session_token(&headers)",
                    "session_token_digest(&token)",
                    "PgLayerFeedback::new(state.accounts.pool().clone())",
                    ".save_rating(actor,&digest,layer.get(),score).await",
                    ".add_comment(actor,&digest,layer.get(),body,key).await",
                    ".delete_comment(actor,&digest,layer.get(),comment).await",
                ))
                and compact_repo.count("self.guard(actor,digest,layer).await?") == 3
                and all(marker in feedback_repo for marker in (
                    "u.id=$1 AND s.token_hash=$2::bytea AND u.account_state='active'",
                    "s.revoked_at IS NULL AND s.expires_at>now()",
                    "FOR UPDATE OF u FOR SHARE OF s",
                    ".bind(actor)",
                    ".bind(digest.as_slice())",
                    "l.status='active'",
                    "b.visibility='public' AND b.visibility_status='active'",
                    "NOT b.admin_hold AND NOT b.is_deleted",
                    "user_level_grants",
                    "g.is_active",
                    "AND v.id=$3 FOR SHARE OF l",
                    "AND (author_user_id=$3 OR $3=$4)",
                ))
            )
        elif current_cover_route:
            scoped = audited_current_cover
        elif (entry["source"] == "crates/web/src/auth/book_cover_preview.rs"
              and entry["template"] == "/moderation/books/{id}/cover/card.webp"):
            repo = _production((root / "crates/books/src/repositories/cover_slots/private_preview.rs")
                               .read_text(encoding="utf-8"))
            scoped = (
                policy == "scoped"
                and entry["method"] == "GET" and entry["handler"] == "registration_preview"
                and "state.cookies.session_token(&headers)" in body
                and "state.accounts.session_actor(&digest)" in body
                and "actor.moderator || actor.administrator" in body
                and body.count(".registration_preview(&digest, id)") == 2
                and body.index(".registration_preview(&digest, id)") < body.index("read(&state, &candidate)")
                < body.rindex(".registration_preview(&digest, id)")
                and all(marker in repo for marker in (
                    "b.registration_requires_review",
                    "b.visibility_status='pending_moderation'",
                    "b.registration_approval_decision_id IS NULL",
                    "s.token_hash=$3 AND s.revoked_at IS NULL AND s.expires_at>now()",
                    "role.role IN ('moderator','administrator')",
                ))
            )
        elif collection_detail:
            scoped = collection_detail_guarded
        elif _layer_asset_binding(entry):
            reader = functions.get("read", "")
            resolver = functions.get("resolve", "")
            scoped = (
                policy == "scoped"
                and "let viewer = actor(&state, &headers).await?;" in body
                and "read(&state, &source, viewer, expected, &asset).await?" in body
                and "if actor(&state, &headers).await? != viewer" in body
                and "let edition = resolve(state, viewer, expected).await?;" in reader
                and reader.count("encrypted_free_edition_asset(expected, body, asset)") == 2
                and "read_verified_free_edition_asset(expected, body, &encrypted)" in reader
                and "resolve(state, viewer, expected).await? != edition" in reader
                and "archived_free_version(viewer, expected.chapter_id)" in resolver
                and "if version != expected.version_id" in resolver
                and "archived_encrypted_free_with_assets(expected)" in resolver
            )
        elif layer_pattern is not None:
            charged = functions.get("__layer_charge", "")
            scoped = (
                entry["source"] == "crates/web/src/auth/layer_storefront.rs"
                and bool(re.search(layer_pattern, evidence))
                and bool(re.search(r"\bsession_user\s*\(\s*&state\s*,\s*&headers\s*\)", evidence))
                and "if !state.layer_checkout_enabled" in charged
                and "PositiveId::new(actor)" in charged
                and "WalletId::new(actor.get())" in charged
                and "LayerCheckoutCommand {" in charged
                and bool(re.search(r"(?m)^\s*actor,\s*$", charged))
                and "PgLayers::new" in charged
                and ".buy(&command)" in charged
            )
        elif is_s049_book and admin_key in s049_book_user:
            operation = s049_book_user[admin_key]
            repo = _production((ROOT / "crates/social/src/repositories/book_content_reports.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                policy == "scoped"
                and "session_user(&s, &headers)" in evidence
                and ".active_session_user(&digest)" in evidence
                and re.search(rf"\.{operation}\s*\(\s*&digest\s*,", evidence)
                and "b.visibility='public'" in repo
                and "user_level_grants" in repo
                and "b.visibility_status='active'" in repo
                and "NOT b.admin_hold" in repo
            )
        elif is_s049_free_comment_report:
            operation = s049_free_comment_ops.get(admin_key)
            repo = _production((ROOT / "crates/social/src/repositories/free_comment_reports.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                policy == "scoped" and operation
                and "session_user(&s, &headers)" in evidence
                and ".active_session_user(&digest)" in evidence
                and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
                and "chapter_publications p" in repo
                and "ch.access_level='free'" in repo
                and "p.version_id=$2" in repo
                and "c.version_id=$3" in repo
                and "c.visibility='visible'" in repo
                and "s.revoked_at IS NULL" in repo
                and "FOR UPDATE OF u FOR SHARE OF s" in repo
            )
        elif is_s049_free_appeal_user:
            operation = s049_free_appeal_user.get(admin_key)
            repo = _production((ROOT / "crates/social/src/repositories/free_comment_appeals.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                policy == "scoped" and operation
                and "session_user(&s, &headers)" in evidence
                and ".active_session_user(&digest)" in evidence
                and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
                and "c.author_user_id=$1" in repo
                and "e.moderation_action='hide_free_comment'" in repo
                and "actor(&mut tx, digest" in repo
            )
        elif is_s049_paid_appeal_user:
            operation = s049_paid_appeal_user.get(admin_key)
            repo = _production((ROOT / "crates/social/src/repositories/paid_comment_appeals.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                policy == "scoped" and operation
                and "session_user(&s, &headers)" in evidence
                and ".active_session_user(&digest)" in evidence
                and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
                and "c.author_user_id=$1" in repo
                and "e.moderation_action='hide_paid_comment'" in repo
                and "actor(&mut tx, digest" in repo
            )
        elif is_s049_appeal_user:
            operation = s049_appeal_user.get(admin_key)
            repo = _production((ROOT / "crates/social/src/repositories/book_comment_appeals.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                policy == "scoped" and operation
                and "session_user(&s, &headers)" in evidence
                and ".active_session_user(&digest)" in evidence
                and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
                and "c.author_user_id=$1" in repo
                and "e.moderation_action='hide_book_comment'" in repo
                and "actor(&mut tx, digest" in repo
            )
        elif entry["source"] == "crates/web/src/auth/moderation_covers.rs":
            cover_ops = {"page": "pending_with_wait_age", "preview": "preview",
                         "decide": "decide", "history": "private_history",
                         "submit_withdrawal": "withdraw_current"}
            operation = cover_ops.get(entry["handler"])
            scoped = bool(
                operation
                and re.search(rf"\.{operation}\s*\(\s*&digest", evidence)
                and "session(&state, &headers)" in evidence
                and "session_actor(&digest)" in evidence
                and "actor.moderator || actor.administrator" in evidence
            )
        elif entry["source"] == "crates/web/src/auth/moderation_registration.rs":
            registration_ops = {
                "queue": "moderation_registration_queue_with_wait_age",
                "decide": "moderate_book_registration",
                "history": "private_book_registration_approver",
            }
            operation = registration_ops.get(entry["handler"])
            scoped = bool(
                operation
                and re.search(rf"\b{operation}\s*\(\s*&digest", evidence)
                and "session_token_digest(&token)" in evidence
                and "session_actor(&digest)" in evidence
                and "actor.moderator || actor.administrator" in evidence
            )
        elif entry["source"] == "crates/web/src/auth/moderation_book_history.rs":
            history_ops = {
                "book_history": "private_book_moderation_history",
                "reviewed_index": "private_reviewed_moderation_decisions",
            }
            operation = history_ops.get(entry["handler"])
            scoped = bool(
                operation
                and re.search(rf"\b{operation}\s*\(\s*&digest", evidence)
                and "session_actor(&digest)" in evidence
                and "actor.moderator || actor.administrator" in evidence
                and "session_token_digest(&token)" in evidence
            )
        elif entry["source"] == "crates/web/src/auth/moderation_overdue_inbox.rs":
            scoped = bool(
                re.search(r"\bmoderation_overdue_inbox\s*\(\s*&digest", evidence)
                and "session_token_digest(&token)" in evidence
                and "session_actor(&digest)" in evidence
                and "actor.moderator || actor.administrator" in evidence
                and "StatusCode::FORBIDDEN" in evidence
                and "StatusCode::UNAUTHORIZED" in evidence
            )
        elif entry["source"] == "crates/web/src/auth/moderation_books.rs":
            # Book approval is the only reviewed moderation capability.
            # The live session/role are locked again in the PG mutation.
            operation = {
                "home": "moderation_registration_pending_count",
                "page": "moderation_books",
                "submit": "moderate_book_hold_with_reason",
                "submit_visibility": "moderate_book_visibility_with_reason",
                "deletion_queue": "moderation_pending_deletions_with_wait_age",
                "review_deletion": "moderate_ordinary_deletion",

            }.get(entry["handler"], "__unreviewed_moderation_operation__")
            scoped = (
                bool(re.search(rf"\b{operation}\s*\(\s*&digest\s*(?:,|\))", evidence))
                and "session_token_digest(&token)" in evidence
                and "session_actor(&digest)" in evidence
            )
            if entry["handler"] in {"submit", "submit_visibility"}:
                decision_repo = _production((root / "crates/accounts/src/repositories/moderation_books/control_decisions.rs")
                                            .read_text(encoding="utf-8"))
                expected_reason = (
                    "checked_reason(reason, administrator && new_hold)?"
                    if entry["handler"] == "submit"
                    else 'checked_reason(reason, administrator && requested_status != "active")?'
                )
                scoped = scoped and all(marker in body for marker in (
                    "state.cookies.same_origin(&headers)", "state.cookies.valid_csrf(&headers, &form.csrf_token)",
                    "form.reason.as_deref()", "query.return_path(id)",
                )) and all(marker in decision_repo for marker in (
                    "current_site_reviewer(&mut tx, session).await?", expected_reason,
                    "FOR UPDATE", ".bind(reason)", "tx.commit()",
                    "INSERT INTO moderation_book_hold_events",
                    "INSERT INTO moderation_book_visibility_events",
                ))
        elif (entry["source"] == "crates/web/src/auth/teams.rs"
              and entry["handler"] == "settings::save"
              and entry["template"] == "/me/teams/{id}/settings"):
            workspace = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_teams/workspace.rs")
                .read_text(encoding="utf-8")))
            slugs = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_teams/slugs.rs")
                .read_text(encoding="utf-8")))
            compact_body = re.sub(r"\s+", "", body)
            scoped = (
                policy == "owner" and entry["method"] == "POST"
                and "s.accounts.active_session_user(&digest).await" in compact_body
                and "session_token_digest(&token)" in body
                and ".update_metadata(actor,&digest,team_id,&form.expected," in compact_body
                and ".set_slug(actor,&digest,team_id,&form.expected,&slug).await" in compact_body
                and "WHERE id=$1 AND owner_user_id=$2 FOR UPDATE" in workspace
                and "WHERE id=$1 AND owner_user_id=$2 FOR UPDATE" in slugs
                and "s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s" in workspace
                and "s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s" in slugs
                and "metadata_revision(&current.0, &current.1) != expected" in workspace
                and "UPDATE translation_teams SET name=$3,description=$4" in workspace
                and "if current != expected" in slugs
            )
        elif (entry["source"] == "crates/web/src/auth/teams.rs"
              and entry["handler"] == "applications::save"
              and entry["template"] == "/me/teams/{id}/applications"):
            # TEAM-07B: reviewed native actions dispatch to independent
            # owner/applicant transactions, never a generic role write.
            repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_invites/applications.rs")
                .read_text(encoding="utf-8")))
            service = _strip_comments(_production(
                (root / "crates/books/src/services/translation_teams.rs")
                .read_text(encoding="utf-8")))
            compact_body = re.sub(r"\s+", "", body)
            compact_repo = re.sub(r"\s+", "", repo)
            compact_service = re.sub(r"\s+", "", service)
            scoped = (
                policy == "scoped" and entry["method"] == "POST"
                and all(marker in compact_body for marker in (
                    "state.cookies.same_origin(&headers)",
                    "state.cookies.valid_csrf(&headers,&form.csrf_token)",
                    "state.cookies.session_token(&headers)",
                    "session_token_digest(&token)",
                    "state.accounts.active_session_user(&digest).await",
                    "Ok(None)=>returnsession_failure(StatusCode::UNAUTHORIZED)",
                    "TeamApplicationService::new(state.invites.clone())",
                    '("apply",None)=>service.apply(actor,&digest,team_id)',
                    'service.set_enabled(actor,&digest,team_id,action=="enable")',
                    'service.decide(actor,&digest,team_id,id,action=="approve")',
                    '("withdraw",Some(id))=>service.withdraw(actor,&digest,team_id,id)',
                ))
                and all(marker in compact_service for marker in (
                    ".apply(actor,digest,team).await",
                    ".set_applications_enabled(actor,digest,team,enabled).await",
                    ".decide_application(actor,digest,team,id,accept).await",
                    ".withdraw_application(actor,digest,team,id).await",
                ))
                and all(marker in compact_repo for marker in (
                    "self.application_transaction(actor,digest).await?",
                    "lock_team(&muttx,team).await?",
                    "ifowner!=actor{returnErr(TeamError::Missing);}",
                    "if!enabled||!published{returnErr(TeamError::Missing);}",
                    "ifowner==actor||is_member(&muttx,team,actor).await?",
                    'ifstatus!="pending"{returnErr(TeamError::Conflict);}',
                    "tx.commit().await.map_err(db_error)",
                ))
                and all(marker in repo for marker in (
                    "s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s",
                    "WHERE t.id=$1 FOR UPDATE OF t",
                    "WHERE id=$1 AND team_id=$2 AND applicant_user_id=$3 FOR UPDATE",
                    "WHERE id=$1 AND team_id=$2 FOR UPDATE",
                    "INSERT INTO translation_team_members(team_id,user_id,application_id)",
                ))
            )
        elif (entry["source"] == "crates/web/src/auth/teams.rs"
              and entry["handler"] == "members::leave"
              and entry["template"] == "/me/teams/{id}/leave"):
            # TEAM-06: actor alone may withdraw their own non-owner membership.
            membership_repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_books/membership.rs")
                .read_text(encoding="utf-8")))
            assignment_repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_books/assignment.rs")
                .read_text(encoding="utf-8")))
            service = _strip_comments(_production(
                (root / "crates/books/src/services/translation_teams.rs")
                .read_text(encoding="utf-8")))
            compact_body = re.sub(r"\s+", "", body)
            compact_repo = re.sub(r"\s+", "", membership_repo)
            compact_service = re.sub(r"\s+", "", service)
            scoped = (
                policy == "scoped" and entry["method"] == "POST"
                and all(marker in compact_body for marker in (
                    "state.cookies.same_origin(&headers)",
                    "state.cookies.valid_csrf(&headers,&form.csrf_token)",
                    "if!form.confirm",
                    "state.cookies.session_token(&headers)",
                    "session_token_digest(&token)",
                    "state.accounts.active_session_user(&digest).await",
                    "Ok(None)=>returnsession_failure(StatusCode::UNAUTHORIZED)",
                    "TeamMembershipService::new(state.books.clone())",
                    ".leave_team(actor,&digest,team_id).await",
                ))
                and ".leave_team(actor,digest,team).await" in compact_service
                and all(marker in compact_repo for marker in (
                    "require_live(&muttx,actor,digest).await?",
                    "lock_teams(&muttx,&[team]).await?",
                    "ifowner==actor{returnErr(TeamError::Missing);}",
                    "unlink_member(&muttx,team,actor).await?",
                    "removed.ok_or(TeamError::Missing)?",
                    "tx.commit().await.map_err(db_error)",
                ))
                and all(marker in membership_repo for marker in (
                    "DELETE FROM translation_team_members",
                    "WHERE team_id=$1 AND user_id=$2 RETURNING user_id",
                    "UPDATE translation_team_books tb SET is_active=FALSE",
                    "AND b.owner_user_id=$2 AND tb.is_active",
                ))
                and "s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s" in assignment_repo
                and "ORDER BY id FOR UPDATE" in assignment_repo
            )
        elif (entry["source"] == "crates/web/src/auth/teams.rs"
              and entry["handler"] == "picker::save"
              and entry["template"] == "/me/teams/{id}/books/selection"):
            # TEAM-05C: prove the session-bound, no-transfer batch writer.
            picker_repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_books/picker.rs")
                .read_text(encoding="utf-8")))
            assignment_repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_books/assignment.rs")
                .read_text(encoding="utf-8")))
            picker_service = _strip_comments(_production(
                (root / "crates/books/src/services/translation_teams.rs")
                .read_text(encoding="utf-8")))
            compact_body = re.sub(r"\s+", "", body)
            compact_repo = re.sub(r"\s+", "", picker_repo)
            compact_assignment = re.sub(r"\s+", "", assignment_repo)
            compact_service = re.sub(r"\s+", "", picker_service)
            scoped = (
                policy == "scoped" and entry["method"] == "POST"
                and all(marker in compact_body for marker in (
                    "state.cookies.same_origin(&headers)",
                    "state.cookies.valid_csrf(&headers,&csrf)",
                    "state.cookies.session_token(&headers)",
                    "session_token_digest(&token)",
                    "state.accounts.active_session_user(&digest).await",
                    "Ok(None)=>returnsession_failure(StatusCode::UNAUTHORIZED)",
                    "TeamAssignmentService::new(state.books.clone())",
                    ".save_owned_picker(actor,&digest,team_id,&edits).await",
                ))
                and ".save_owned_picker(actor,session_digest,team,edits).await" in compact_service
                and all(marker in compact_repo for marker in (
                    "validated_edits(edits)?",
                    "require_live(&muttx,actor,session_digest).await?",
                    "lock_teams(&muttx,&[team]).await?",
                    "require_team_member(&muttx,actor,team).await?",
                    "lock_owned_book(&muttx,actor,edit.book_id).await?",
                    "apply_owned_change(",
                    "expected_team_id:edit.was_selected.then_some(team)",
                    "target_team_id:edit.selected.then_some(team)",
                    "confirm_transfer:false",
                    "tx.commit().await.map_err(db_error)",
                ))
                and all(marker in assignment_repo for marker in (
                    "u.id=$1 AND u.account_state='active' AND s.token_hash=$2::bytea",
                    "s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s",
                    "ORDER BY id FOR UPDATE",
                    "b.owner_user_id=$2",
                    "m.user_id=$2 AND m.is_active AND m.role='owner'",
                    "m.team_id=t.id AND m.user_id=$1",
                    "WHERE book_id=$1 AND is_active",
                ))
                and "ifactual!=change.expected_team_id{returnErr(TeamError::Conflict);}" in compact_assignment
            )
        elif (entry["source"] == "crates/web/src/auth/teams.rs"
              and entry["handler"] == "assignment::save"
              and entry["template"] == "/me/books/{id}/settings/team"):
            assignment_repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_books/assignment.rs")
                .read_text(encoding="utf-8")))
            assignment_service = _strip_comments(_production(
                (root / "crates/books/src/services/translation_teams.rs")
                .read_text(encoding="utf-8")))
            compact_body = re.sub(r"\s+", "", body)
            compact_repo = re.sub(r"\s+", "", assignment_repo)
            compact_service = re.sub(r"\s+", "", assignment_service)
            scoped = (
                policy == "scoped" and entry["method"] == "POST"
                and all(marker in compact_body for marker in (
                    "state.cookies.session_token(&headers)",
                    "session_token_digest(&token)",
                    "state.accounts.active_session_user(&digest).await",
                    "Ok(None)=>returnsession_failure(StatusCode::UNAUTHORIZED)",
                    "TeamAssignmentService::new(state.books.clone())",
                    ".assign_owned(user_id,&digest,book_id,change).await",
                ))
                and all(marker in compact_service for marker in (
                    "check_actor(actor)?", "change.validate()?",
                    ".assign_owned(actor,session_digest,book_id,change).await",
                ))
                and all(marker in assignment_repo for marker in (
                    "u.id=$1 AND u.account_state='active' AND s.token_hash=$2::bytea",
                    "s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s",
                    "ORDER BY id FOR UPDATE",
                    "b.owner_user_id=$2",
                    "AND NOT b.is_deleted AND NOT b.admin_hold FOR UPDATE OF b",
                    "m.user_id=$2 AND m.is_active AND m.role='owner'",
                    "m.team_id=t.id AND m.user_id=$1",
                    "WHERE book_id=$1 AND is_active",
                    "UPDATE translation_team_books SET is_active=FALSE",
                    "ON CONFLICT(team_id,book_id) DO UPDATE",
                ))
                and all(marker in compact_repo for marker in (
                    "iflive.is_none(){returnErr(TeamError::Missing);}",
                    "require_live(&muttx,actor,session_digest).await?",
                    "lock_teams(&muttx,&team_ids).await?",
                    "lock_owned_book(&muttx,actor,book_id).await?",
                    "apply_owned_change(&muttx,actor,book_id,change).await?",
                    "ifactual!=change.expected_team_id{returnErr(TeamError::Conflict);}",
                    "require_team_member(tx,actor,target).await?",
                    "activate_link(tx,actor,target,book_id).await?",
                    "tx.commit().await.map_err(db_error)",
                ))
            )
        elif (entry["source"] == "crates/web/src/auth/teams.rs"
              and entry["handler"] == "publication::save"
              and entry["template"] == "/me/teams/{id}/publication"):
            publication_repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_publication.rs")
                .read_text(encoding="utf-8")))
            compact_body = re.sub(r"\s+", "", body)
            compact_repo = re.sub(r"\s+", "", publication_repo)
            scoped = (
                policy == "scoped" and entry["method"] == "POST"
                and all(marker in compact_body for marker in (
                    "s.cookies.session_token(&headers)",
                    "session_token_digest(&token)",
                    "s.accounts.active_session_user(&digest).await",
                    ".set_team_public(actor,&digest,team_id,public).await",
                    ".set_book_credit(actor,&digest,team_id,book,public).await",
                    ".set_book_hidden(actor,&digest,team_id,book,hidden).await",
                    ".set_member_visibility(actor,&digest,team_id,Some(member),public).await",
                    ".set_member_visibility(actor,&digest,team_id,None,public).await",
                ))
                and compact_repo.count("self.live_transaction(actor,digest).await?") == 2
                and all(marker in _strip_comments(_production(
                    (root / "crates/books/src/repositories/translation_team_publication/visibility.rs")
                    .read_text(encoding="utf-8"))) for marker in (
                    "self.live_transaction(actor, digest).await?",
                    "WHERE id=$2 AND owner_user_id=$1 FOR UPDATE",
                    "UPDATE translation_team_members SET is_public=$3",
                    "SELECT id FROM translation_teams WHERE id=$1 FOR UPDATE",
                    "m.team_id=t.id AND m.user_id=$1",
                    "WHERE b.id=$2 AND b.owner_user_id=$1",
                    "m.user_id=$1 AND m.role='owner' AND m.is_active",
                    "FOR UPDATE OF b",
                    "UPDATE translation_team_books SET team_hidden=$3",
                    "WHERE team_id=$1 AND book_id=$2 AND is_active",
                ))
                and all(marker in publication_repo for marker in (
                    "u.id=$1 AND u.account_state='active' AND s.token_hash=$2::bytea",
                    "s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s",
                    "WHERE id=$2 AND owner_user_id=$1",
                    "m.team_id=t.id AND m.user_id=$1",
                    "WHERE b.id=$2 AND b.owner_user_id=$1",
                    "m.user_id=$1 AND m.role='owner' AND m.is_active",
                    "FOR UPDATE OF b",
                    "WHERE team_id=$2 AND book_id=$3 AND is_active",
                    ".bind(actor)",
                    ".bind(digest.as_slice())",
                ))
            )
        elif team_storefront:
            scoped = team_storefront_guarded
        elif entry["source"] == "crates/web/src/auth/teams.rs":
            # A-04: the verified session actor is bound to one Team service.
            # Check the reviewed service source as well as each HTTP caller:
            # calling an unbound generic method cannot satisfy owner proof.
            required = {"index": "list", "create": "create", "detail": "get"}
            operation = required.get(entry["handler"])
            identity = functions.get("actor", "")
            service = _production((ROOT / "crates/books/src/services/translation_teams.rs")
                                  .read_text(encoding="utf-8"))
            scoped = bool(
                operation
                and re.search(r"\bactor\s*\(\s*&s\s*,\s*&headers\s*\)", body)
                and re.search(r"\.for_owner\s*\(\s*actor\s*\)", body)
                and re.search(rf"\bowner\s*\.\s*{operation}\s*\(", body)
                and ".active_session_user(&session_token_digest(&token))" in identity
                and "StatusCode::UNAUTHORIZED" in identity
                and "check_actor(actor)?" in service
                and "repository: &self.repository" in service
                and "actor," in service
                and ".list_owned(self.actor)" in service
                and re.search(r"\.create\s*\(\s*self\.actor\s*,\s*&name\s*,\s*&description\s*\)", service)
                and ".owned(self.actor, id)" in service
            )
            if entry["handler"] == "index":
                workspace = _strip_comments(_production(
                    (root / "crates/books/src/repositories/translation_teams/workspace.rs")
                    .read_text(encoding="utf-8")))
                scoped = bool(
                    re.search(r"\bactor\s*\(\s*&s\s*,\s*&headers\s*\)", body)
                    and ".active_session_user(&session_token_digest(&token))" in identity
                    and "StatusCode::UNAUTHORIZED" in identity
                    and ".workspace(actor,&digest,query.teams_before).await" in re.sub(r"\s+", "", body)
                    and "session_token_digest(&token)" in body
                    and "live.token_hash=$2::bytea" in workspace
                    and "live.revoked_at IS NULL AND live.expires_at>now()" in workspace
                    and "LEFT JOIN translation_team_members m ON m.team_id=t.id AND m.user_id=$1" in workspace
                    and "WHERE (t.owner_user_id=$1 OR m.user_id=$1)" in workspace
                    and "owner.account_state='active'" in workspace
                    and "actor.account_state='active'" in workspace
                    and "ORDER BY t.id DESC LIMIT $4" in workspace
                )
                history_http = _strip_comments(_production(
                    (root / "crates/web/src/auth/teams/applications.rs").read_text(encoding="utf-8")))
                history_repo = _strip_comments(_production(
                    (root / "crates/books/src/repositories/translation_team_invites/applications.rs")
                    .read_text(encoding="utf-8")))
                inbox_http = _strip_comments(_production(
                    (root / "crates/web/src/auth/teams/inbox.rs").read_text(encoding="utf-8")))
                inbox_repo = _strip_comments(_production(
                    (root / "crates/books/src/repositories/translation_team_invites/inbox.rs")
                    .read_text(encoding="utf-8")))
                scoped = scoped and bool(
                    "inbox::panel(&s,actor,&headers,query.invite_before,&csrf).await" in re.sub(r"\s+", "", body)
                    and ".incoming_invites(actor,&digest,before).await" in re.sub(r"\s+", "", inbox_http)
                    and "self.application_transaction(actor, session_digest).await?" in inbox_repo
                    and "WHERE i.invitee_user_id=$1" in inbox_repo
                    and "i.status='pending' AND i.expires_at>now()" in inbox_repo
                    and "applications::history(&s, actor, &headers, query.before, &csrf).await" in body
                    and "state.cookies.session_token(headers)" in re.sub(r"\s+", "", history_http)
                    and ".outgoing(actor,&digest,before).await" in re.sub(r"\s+", "", history_http)
                    and ".outgoing_applications(actor,digest,before).await" in re.sub(r"\s+", "", service)
                    and "self.application_transaction(actor, digest).await?" in history_repo
                    and "WHERE a.applicant_user_id=$1" in history_repo
                )
        elif (entry["source"] == "crates/web/src/auth.rs"
              and (entry["method"], entry["template"], entry["handler"]) in {
                  ("GET", "/me/books/{id}/rate", "book_stars::page"),
                  ("POST", "/me/books/{id}/rate", "book_stars::submit"),
              }):
            # F-05: an actor-bound service delegates to the same live PG checks.
            # Validate the concrete service implementation, not its name alone.
            required = {"book_stars::page": "page", "book_stars::submit": "save"}
            operation = required.get(entry["handler"])
            service = _production((ROOT / "crates/recommendations/src/services/book_ratings.rs")
                                  .read_text(encoding="utf-8"))
            scoped = bool(
                operation
                and re.search(r"\bsession_user\s*\(\s*&state\s*,\s*&headers\s*\)", body)
                and re.search(r"\.for_actor\s*\(\s*actor\s*\)", body)
                and re.search(rf"\bratings\.{operation}\s*\(\s*book_id", body)
                and "actor," in service
                and "visible_summary_for_actor(book_id, Some(self.actor))" in service
                and ".own_ratings(self.actor, book_id)" in service
                and ".eligible(self.actor, book_id)" in service
                and ".set_rating(self.actor, book_id, rating.kind, rating.score)" in service
            )
        elif s049_paid_comment_report:
            repo = _production((ROOT / "crates/social/src/repositories/paid_comment_reports.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                "paid_comments::authorized(&state, &headers, chapter, purchase, version)" in evidence
                and ".submit(" in body and "&digest" in body and "actor," in body
                and "tor_purchase_version_readable" in repo
                and "s.revoked_at IS NULL" in repo
                and "FOR UPDATE OF u FOR SHARE OF p,ch,s" in repo
                and "c.visibility='visible'" in repo
                and "c.version_id=$3" in repo
            )
        elif paid_comment_binding:
            # Exact canonical E repository operation with caller-bound actor,
            # not just a generic method called "list" or "create".
            operation = "list" if entry["method"] == "GET" else "create"
            scoped = bool(re.search(rf"\.{operation}\s*\(\s*actor\s*,", body)
                and re.search(r"\bauthorized\s*\(\s*&state,", body))
        elif (entry["source"] == "crates/web/src/auth/layer_routes/layer_cover_choice.rs"
              and entry["template"] == "/me/layers/{layer_id}/cover-choice"
              and entry["handler"] == "choose" and policy == "owner"):
            # Reviewed owner-only cosmetic mutation: static source evidence
            # plus live PG regressions, never an automatic authorization.
            cover_repo = _production(
                (ROOT / "crates/commerce/src/repositories/layer_cover_choice.rs")
                .read_text(encoding="utf-8"))
            scoped = bool(
                "session_user(&state, &headers)" in body
                and re.search(
                    r"\.choose_package_cover\s*\(\s*actor\s*,\s*layer\s*,\s*book\s*,\s*form\.expected_revision",
                    body)
                and "WHERE id=$1 AND owner_user_id=$2" in cover_repo
                and "metadata_revision" in cover_repo
                and "FOR UPDATE" in cover_repo
                and "commerce_layer_version_books vb" in cover_repo
                and "b.visibility='public'" in cover_repo
                and "j.status='ready'" in cover_repo
                and "metadata_revision=metadata_revision+1" in cover_repo
            )
        elif (entry["source"] == "crates/web/src/author_cover_http.rs"
              and admin_key in {
                  ("POST", "/me/teams/{id}/media/{kind}", "team_media::upload"),
                  ("GET", "/me/teams/{id}/media/preview/{candidate_id}", "team_media::owner_preview"),
              }):
            # TEAM-04C2: session-bound Team artwork, not a Book-owner permission.
            repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_media.rs")
                .read_text(encoding="utf-8")))
            compact = re.sub(r"\s+", "", body)
            identity = functions.get("actor", "")
            reader = functions.get("read_verified", "")
            upload_route = entry["method"] == "POST"
            operations = (
                all(marker in compact for marker in (
                    ".check_upload(actor,&digest,id).await",
                    ".reserve(actor,&digest,id,kind,&upload).await",
                    ".finish_upload(actor,&digest,id,candidate.id,ready)",
                    ".put_verified(&candidate.storage_key,&image.bytes)",
                    ".exists_verified(&candidate.storage_key,&sha256,size_bytes)",
                    "read_verified(state.storage.as_ref(),&candidate)",
                ))
                if upload_route else (
                    compact.count(".owner_current(actor,&digest,id).await") == 2
                    and "row.id==candidate_id" in compact
                    and 'matches!(row.status.as_str(),"pending"|"approved")' in compact
                    and "read_verified(state.storage.as_ref(),&candidate)" in compact
                    and "rows.contains(&candidate)" in compact
                )
            )
            scoped = bool(
                policy == "owner" and operations
                and "actor(&state, &headers).await" in body
                and ".session_token(headers)" in identity
                and "active_session_user(&digest)" in identity
                and "s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s" in repo
                and "WHERE id=$1 AND owner_user_id=$2 FOR UPDATE" in repo
                and "self.lock_owner(actor, session, team)" in repo
                and "storage.get_bounded(&candidate.storage_key, size)" in reader
                and "checksum.as_slice() != candidate.sha256.as_slice()" in reader
            )
        elif (entry["source"] == "crates/web/src/auth/team_media_moderation.rs"
              and entry["template"].startswith("/moderation/teams/media")):
            # TEAM-04C3B: only the exact independently reviewed Team art routes.
            read_repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_media/moderation.rs")
                .read_text(encoding="utf-8")))
            write_repo = _strip_comments(_production(
                (root / "crates/books/src/repositories/translation_team_media.rs")
                .read_text(encoding="utf-8")))
            verified_reader = _strip_comments(_production(
                (root / "crates/web/src/author_cover_http/team_media.rs")
                .read_text(encoding="utf-8")))
            compact = re.sub(r"\s+", "", body)
            operation = {
                ("GET", "/moderation/teams/media", "queue"): (
                    ".review_queue(&digest,after,41)" in compact),
                ("GET", "/moderation/teams/media/{id}/preview", "preview"): (
                    compact.count(".review_candidate(&digest,id).await") == 2
                    and "read_verified(storage.as_ref(),&pending)" in compact
                    and "current==pending" in compact),
                ("POST", "/moderation/teams/media/{id}/decision", "decide"): (
                    ".review_candidate(&digest,id).await" in compact
                    and "ifapprove{" in compact
                    and "read_verified(storage.as_ref(),&pending)" in compact
                    and ".review(&digest,id,approve,reason).await" in compact),
            }.get(admin_key, False)
            scoped = bool(
                policy == "scoped" and operation
                and "actor(&state, &headers).await" in body
                and "session_actor(&digest)" in evidence
                and "actor.moderator || actor.administrator" in evidence
                and "StatusCode::UNAUTHORIZED" in evidence
                and "StatusCode::FORBIDDEN" in evidence
                and "role.role IN ('moderator','administrator') AND role.is_active" in read_repo
                and "s.revoked_at IS NULL AND s.expires_at>now()" in read_repo
                and read_repo.count("reviewer(&mut tx, session).await?") == 2
                and read_repo.count("t.owner_user_id<>$1 AND c.uploaded_by_user_id<>$1") == 2
                and "c.status='pending'" in read_repo
                and "moderation::reviewer(&mut tx, session).await?" in write_repo
                and "reviewer == owner || reviewer == uploader || uploader != owner" in write_repo
                and 'if status != "pending"' in write_repo
                and "checksum.as_slice() != candidate.sha256.as_slice()" in verified_reader
            )
        elif (entry["source"] == "crates/web/src/auth/package_covers.rs"
              and entry["template"].startswith("/moderation/layers/covers")):
            # Reviewed H/UI-18: an independently verified A moderator/admin
            # session gates every queue, image and decision request, and the
            # repository performs a second role check inside the decision TX.
            operation = {
                ("GET", "/moderation/layers/covers", "queue"): ".pending_queue(40)",
                ("GET", "/moderation/layers/covers/{id}/preview", "moderator_preview"): ".pending_by_id(candidate)",
                ("POST", "/moderation/layers/covers/{id}/decision", "decide"): ".review(reviewer, candidate, approve, reason)",
            }.get(admin_key)
            scoped = bool(
                operation and operation in evidence
                and "session_actor(&digest)" in evidence
                and "actor.moderator || actor.administrator" in evidence
                and "StatusCode::FORBIDDEN" in evidence
                and "StatusCode::UNAUTHORIZED" in evidence
            )
        elif (entry["source"] == "crates/web/src/auth.rs"
              and (entry["method"], entry["template"], entry["handler"]) ==
              ("POST", "/me/library/{id}/preferences", "library_actions::browser_preferences")):
            # Personal shelf preferences are not grants or public likes.
            # Bind the actual session, actor, bookmark, and eligibility predicate.
            repo = _production((root / "crates/reading/src/repositories/library/shelf.rs")
                               .read_text(encoding="utf-8"))
            # Both preference variants delegate to the same guarded UPDATE.
            # Resolve only these reviewed impl methods, not arbitrary delegates.
            repo = _strip_comments(repo)
            method_source = re.sub(
                r"(?m)^    (?=(?:pub )?async fn (?:set_shelf_preference|set_shelf_favorite|set_shelf_fields)\s*\()",
                "", repo,
            )
            methods = _functions(method_source)
            preference_write = methods.get("set_shelf_preference", "")
            favorite_write = methods.get("set_shelf_favorite", "")
            mutation = methods.get("set_shelf_fields", "")
            scoped = (
                policy == "scoped"
                and _contains_scoped_call(body, {"set_shelf_preference"})
                and _contains_scoped_call(body, {"set_shelf_favorite"})
                and all(marker in body for marker in (
                    "session_user(&state, &headers).await",
                    "state.cookies.session_token(&headers)",
                    "session_token_digest(&token)",
                    ".set_shelf_preference(actor, &digest, book_id, preference)",
                    ".set_shelf_favorite(actor, &digest, book_id, favorite)",
                ))
                and re.search(
                    r"self\.set_shelf_fields\(\s*user_id,\s*session_digest,\s*book_id,\s*preference,\s*true\s*,?\s*\)\s*\.await",
                    preference_write,
                ) is not None
                and re.search(
                    r"self\.set_shelf_fields\(\s*user_id,\s*session_digest,\s*book_id,\s*ShelfPreference\s*\{\s*state:\s*None,\s*favorite,\s*\},\s*false\s*,?\s*\)\s*\.await",
                    favorite_write,
                ) is not None
                and all(marker in mutation for marker in (
                    "UPDATE reader_library_items li",
                    "SET reading_state=CASE WHEN $6 THEN $4 ELSE li.reading_state END,favorite=$5",
                    ".bind(preference.state.map(ShelfState::as_str))",
                    ".bind(preference.favorite)", ".bind(update_state)",
                    "WHERE li.user_id=$1 AND li.book_id=$2 AND b.id=li.book_id",
                    "u.id=li.user_id AND u.account_state='active'",
                    "shelf_eligibility!()",
                    "sess.user_id=u.id", "sess.token_hash=$3::bytea",
                    "sess.revoked_at IS NULL", "sess.expires_at>now()",
                    ".bind(user_id)", ".bind(book_id)", ".bind(session_digest.as_slice())",
                ))
                and all(marker in repo for marker in (
                    "b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted",
                    "b.access_level='basic'", "b.access_level='adult' AND u.adult_enabled",
                    "b.access_level='pro_adult'", "g.user_id=u.id",
                    "g.level='pro_adult' AND g.is_active",
                ))
            )
        elif (entry["source"] == "crates/web/src/auth.rs"
              and (entry["method"], entry["template"], entry["handler"]) in {
                  ("POST", "/read/{id}/place", "save_place"),
                  ("POST", "/read/{id}/complete", "complete_chapter::complete"),
                  ("PUT", "/api/v1/me/progress/free", "sync_actions::put_free"),
              }):
            # AUTH-READ: the three current FREE position mutations must bind
            # the same live session as the authenticated actor. Neither the
            # older actor-only ports nor an absent digest satisfy this guard.
            operation = {
                "save_place": r"save_position_for_session\s*\(\s*actor\s*,\s*chapter_id\s*,\s*version_id\s*,\s*place\s*,\s*Some\(&digest\)\s*,?\s*\)",
                "complete_chapter::complete": r"save_free_for_session\s*\(\s*actor\s*,\s*chapter_id\s*,\s*version_id\s*,\s*place\s*,\s*form\.expected_revision\s*,\s*Some\(&digest\)\s*,?\s*\)",
                "sync_actions::put_free": r"save_free_for_session\s*\(\s*actor\s*,\s*chapter_id\s*,\s*version_id\s*,\s*place\s*,\s*command\.expected_revision\s*,\s*Some\(&digest\)\s*,?\s*\)",
            }[entry["handler"]]
            repo_path = ("crates/reading/src/repositories/progress.rs"
                         if entry["handler"] == "save_place"
                         else "crates/reading/src/repositories/sync/current_free.rs")
            repo = _production((root / repo_path).read_text(encoding="utf-8"))
            session = _production((root / "crates/reading/src/repositories/free_session.rs")
                                  .read_text(encoding="utf-8"))
            scoped = bool(
                re.search(r"\.\s*" + operation, body)
                and "session_user(&state, &headers)" in body
                and "session_token_digest(&token)" in body
                and "lock_actor_session(&mut tx," in repo
                and "auth_read_guest_extent(" in repo
                and "auth_read_free_decision(" in repo
                and "'full_restricted'" in repo
                and "WHERE user_id=$1 AND token_hash=$2 AND revoked_at IS NULL" in session
                and "expires_at>clock_timestamp() FOR SHARE" in session
            )
        elif (entry["source"] == "crates/web/src/auth.rs"
              and (entry["method"], entry["template"], entry["handler"]) ==
              ("POST", "/read/{id}/want-continuation", "continuation_demand::submit")):
            repo = _production((root / "crates/reading/src/repositories/demand.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                re.search(r"\.record_verified_continuation_for_session\s*\(\s*actor\s*,\s*book\s*,\s*chapter_id\s*,\s*Some\(&digest\)\s*\)", body)
                and "session_user(&state, &headers)" in body
                and "current_free_decision(id, Some(&digest))" in body
                and "CurrentFreeText::FullRestricted" in body
                and "lock_actor_session(&mut tx, actor, session_digest)" in repo
                and "auth_read_free_decision(" in repo
                and "reader_chapter_completions AS finished" in repo
                and "FOR SHARE OF b,ch,p" in repo
            )
        elif (entry["source"] == "crates/web/src/auth.rs"
              and (entry["method"], entry["template"], entry["handler"], policy)
              == ("GET", "/me/books", "layer_routes::author_books", "owner")):
            # Search and pagination must never change the authenticated owner boundary.
            repo = _production((root / "crates/books/src/repositories/postgres/owned_book_pages.rs")
                               .read_text(encoding="utf-8"))
            scoped = (
                _contains_scoped_call(body, {"list_owned_books_page"})
                and "session_user(&state, &headers).await" in body
                and all(marker in repo for marker in (
                    "WHERE b.owner_user_id=$1 AND NOT b.is_deleted AND NOT b.admin_hold",
                    ".bind(user_id)", ".bind(search)", ".bind(filter)", ".bind(before)",
                    "ORDER BY id DESC LIMIT $5",
                ))
            )
        elif (entry["source"] == "crates/web/src/auth.rs"
              and (entry["method"], entry["template"], entry["handler"], policy)
              == ("POST", "/me/books", "create_book", "owner")):
            # Follow only the create command helper, including the optional template branch.
            source = (root / "crates/web/src/auth/book_registration_http.rs").read_text(encoding="utf-8")
            submit = _functions(_production(source)).get("submit", "")
            repo = _production((root / "crates/books/src/repositories/postgres/book_creation.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                re.search(r"book_registration_http::submit\(\s*&state,\s*&headers,\s*actor,\s*&form,\s*&request", body)
                and all(_contains_scoped_call(submit, {operation}) for operation in (
                    "create_owned_book_with_session",
                    "create_owned_book_with_schedule_template",
                    "create_owned_book_with_volume_discount",
                    "create_owned_book_with_opening_settings",
                ))
                and "session_token_digest(&token)" in submit
                and not _contains_scoped_call(submit, {"create_owned_book"})
                and "book_creation_allowed(actor).await" in body
                and "book_guest_reading::lock_session(&mut tx, session).await? != user_id" in repo
                and "SELECT can_create_books FROM users" in repo
                and "WHERE id=$1 AND account_state='active' FOR SHARE" in repo
                and "role='administrator' AND is_active FOR SHARE" in repo
                and "if administrator != Some(user_id)" in repo
                and repo.index("SELECT can_create_books FROM users") < repo.index("INSERT INTO book_create_commands")
                and "author_delayed_template::select_revision(&mut tx, user_id, revision)" in repo
                and "paid_opening_settings::insert_creation_settings(&mut tx, user_id, book_id, opening)" in repo
                and "opening != PaidOpeningWrite::Off" in repo
            )
        elif entry["source"] == "crates/web/src/auth/author_opening_settings.rs":
            repo = _production((root / "crates/books/src/repositories/postgres/paid_opening_settings.rs")
                               .read_text(encoding="utf-8"))
            scoped = bool(
                (entry["method"], entry["template"], entry["handler"], policy)
                == ("POST", "/me/books/{id}/settings/paid-opening", "save_book", "owner")
                and re.search(r"\.save_paid_opening_book_settings\s*\(\s*&digest\s*,\s*id\s*,"
                              r"\s*\(ownership,\s*form\.expected_revision\)\s*,\s*selection", body)
                and "session_token_digest(&token)" in body
                and "let actor = lock_session(&mut tx, digest).await?" in repo
                and "lock_owned_book(&mut tx, book, actor).await?" in repo
                and "owner_user_id=$2" in repo
                and "ownership != expected_ownership" in repo
                and "WHERE book_paid_opening_settings.revision=$4 RETURNING revision" in repo
            )
        elif (entry["source"] == "crates/web/src/auth/book_origin_metadata/delayed_publication.rs"
              and entry["template"] == "/me/books/{id}/settings/delayed-publication"):
            repo = _production((root / "crates/books/src/repositories/postgres/book_delayed_schedule.rs")
                               .read_text(encoding="utf-8"))
            if (entry["method"], entry["handler"], policy) == ("GET", "page", "scoped"):
                current = functions.get("render_current", "")
                scoped = bool(
                    re.search(r"render_current\(\s*&state,\s*actor,\s*id,\s*&headers", body)
                    and _contains_scoped_call(current, {"get_book_delayed_schedule"})
                    and "require_manager(&mut tx, actor, book, false).await?" in repo
                )
            elif (entry["method"], entry["handler"], policy) == ("POST", "save", "scoped"):
                scoped = all(_contains_scoped_call(body, {operation}) for operation in (
                    "replace_book_delayed_schedule_checked",
                    "copy_author_delayed_publication_template",
                )) and all(marker in repo for marker in (
                    "lock_session(&mut tx, digest).await? != actor",
                    "require_manager(&mut tx, actor, book, true).await?",
                    "owner != Some(actor)",
                    "expected != current.schedule_revision",
                    "author_delayed_template::select_revision(&mut tx, actor, expected_template_revision)",
                )) and "session_token_digest(&token)" in body
            else:
                scoped = False
        elif (entry["source"] == "crates/web/src/auth.rs"
              and entry["template"] == "/me/books/{id}/registration-status"
              and entry["method"] == "POST"):
            repo = _production((root / "crates/books/src/repositories/postgres/registration_resubmit.rs")
                               .read_text(encoding="utf-8"))
            scoped = (
                entry["handler"] == "author_book_page::resubmit_registration"
                and policy == "owner"
                and _contains_scoped_call(body, {"resubmit_book_registration"})
                and "session_token_digest(&token)" in body
                and all(marker in repo for marker in (
                    "lock_session(&mut tx, digest).await? != actor",
                    "lock_book_owner(&mut tx, actor, book).await?",
                    "d.outcome='rejected'",
                    "b.owner_user_id=$2",
                    "b.visibility_status_revision=$3",
                    "b.registration_approval_decision_id IS NULL",
                    "INSERT INTO book_registration_resubmissions",
                ))
            )
        elif (entry["source"] == "crates/web/src/auth/book_origin_metadata/chapter_order.rs"
              and entry["template"] == "/me/books/{id}/settings/chapter-order"):
            if (entry["method"], entry["handler"], policy) == ("GET", "page", "owner"):
                scoped = _contains_scoped_call(body, {"owned_book"})
            elif (entry["method"], entry["handler"], policy) == ("POST", "submit", "owner"):
                repo = _production((root / "crates/books/src/repositories/postgres/book_display_order.rs")
                                   .read_text(encoding="utf-8"))
                group = _production((root / "crates/books/src/repositories/postgres/book_display_group.rs")
                                    .read_text(encoding="utf-8"))
                numbered = _production((root / "crates/books/src/repositories/postgres/book_display_group/numbered.rs")
                                       .read_text(encoding="utf-8"))
                scoped = all(_contains_scoped_call(body, {operation}) for operation in (
                    "preview_owned_chapter_display_move_by_number", "apply_owned_chapter_display_move",
                    "preview_owned_chapter_display_group_by_number", "apply_owned_chapter_display_group",
                )) and all(marker in group for marker in (
                    "lock_session(&mut tx, digest).await? != actor",
                    "owner_revision(&mut tx, actor, book, true).await?",
                    "expected.revision != revision", "changes != expected.changes",
                )) and all(marker in numbered for marker in (
                    "owner_revision(&mut tx, actor, book, false).await?",
                    "WHERE book_id=$1 AND chapter_no", "plan(&mut tx, book, revision, &command).await?",
                )) and all(marker in repo for marker in (
                    "lock_session(&mut tx, digest).await? != actor",
                    "owner_revision(&mut tx, actor, book, true).await?",
                    "owner_user_id=$2", "m.role='owner'", "expected.revision != revision",
                    "current != expected",
                )) and "session_token_digest(&token)" in body
            else:
                scoped = False
        elif (entry["source"] == "crates/web/src/recommendation_http/mod.rs"
              and entry["template"] == "/me/recommendations/topics"):
            repo = _production((root / "crates/recommendations/src/repositories/feedback/topic_preferences.rs")
                               .read_text(encoding="utf-8"))
            scoped = (
                entry["method"] == "POST"
                and entry["handler"] == "topics::submit"
                and policy == "scoped"
                and _contains_scoped_call(body, {"save_topic_preferences"})
                and all(marker in body for marker in (
                    "api::csrf(&state, &headers, &form.csrf_token)",
                    "api::actor(&state, &headers).await",
                    "Err(status) => return deny(status)",
                ))
                and all(marker in repo for marker in (
                    "WHERE id=$1 AND account_state='active' FOR UPDATE",
                    "WHERE user_id=$1 AND token_hash=$2",
                    "revoked_at IS NULL AND expires_at>now() FOR SHARE",
                    "current.unwrap_or(0) != settings.revision",
                    "ON CONFLICT(user_id) DO UPDATE",
                ))
            )
        elif retired_policy:
            # No actor-bound mutation is permitted after retirement. The exact
            # route must instead prove guarded terminal 410 and no analytics IO.
            scoped = retired_ok
        else:
            scoped = _contains_scoped_call(evidence, proof)
        if not scoped:
            errors.append(f"{label}: missing actor-bound {policy} repository call")
    if (entry["source"] == "crates/web/src/auth/author_price_defaults.rs"
        and entry["template"] == "/me/settings/delayed-publication"):
        repo = _production((root / "crates/books/src/repositories/postgres/author_delayed_template.rs")
                           .read_text(encoding="utf-8"))
        if not (
            (entry["method"], entry["handler"], policy) == ("POST", "delayed_template::save", "session")
            and re.search(
                r"\.update_author_delayed_publication_template\s*\(\s*actor\s*,"
                r"\s*&session_token_digest\(&token\)\s*,\s*form\.expected_revision",
                body,
            )
            and "lock_session(&mut tx, digest).await? != actor" in repo
            and "WHERE user_id=$1 AND revision=$2 RETURNING revision" in repo
        ):
            errors.append(f"{label}: missing session-bound delayed template CAS")
    elif (entry["source"] == "crates/web/src/auth/author_opening_settings.rs"
          and entry["template"] == "/me/settings/paid-opening"):
        repo = _production((root / "crates/books/src/repositories/postgres/paid_opening_settings.rs")
                           .read_text(encoding="utf-8"))
        if not (
            (entry["method"], entry["handler"], policy) == ("POST", "save_account", "session")
            and re.search(r"\.save_paid_opening_account_default\s*\(\s*&digest\s*,\s*form\.expected_revision\s*,\s*cadence", body)
            and "session_token_digest(&token)" in body
            and "let actor = lock_session(&mut tx, digest).await?" in repo
            and ".bind(actor)" in repo
            and "WHERE author_paid_opening_defaults.revision=$2 RETURNING revision" in repo
        ):
            errors.append(f"{label}: missing session-bound opening default CAS")
    elif entry["source"] == "crates/web/src/auth/author_price_defaults.rs":
        price_binding = {
            ("POST", "/me/settings/chapter-price", "save_account", "session"):
                "update_author_chapter_price_default",
            ("POST", "/me/books/{id}/settings/chapter-price", "save_book", "owner"):
                "update_owned_chapter_price_default",
        }.get((entry["method"], entry["template"], entry["handler"], policy))
        price_repo = _production((root / "crates/books/src/repositories/postgres/chapter_price_defaults.rs")
                                 .read_text(encoding="utf-8"))
        if not (price_binding
                and re.search(r"\." + price_binding + r"\s*\(\s*actor\s*,\s*&digest\s*,", body)
                and "session_token_digest(&token)" in body
                and price_repo.count("lock_session(&mut tx, digest).await? != actor") == 2
                and "lock_book_owner(&mut tx, actor, book).await?" in price_repo
                and "owner_user_id=$2" in price_repo
                and "role='owner' AND is_active FOR SHARE" in price_repo
                and "WHERE user_id=$1 AND revision=$2" in price_repo
                and "chapter_price_revision=$3" in price_repo):
            errors.append(f"{label}: missing session-bound price preference CAS or owner guard")
    if (entry["source"] == "crates/web/src/auth/teams.rs"
            and admin_key in {
                ("GET", "/me/teams/{id}/analytics", "analytics::page"),
                ("GET", "/me/teams/{id}/analytics.csv", "analytics::export"),
            }):
        repo = _strip_comments(_production(
            (root / "crates/books/src/repositories/translation_team_analytics.rs")
            .read_text(encoding="utf-8")))
        load = functions.get("load", "")
        if not (
            "load(&state, &headers, team_id, &query).await" in body
            and "session_token_digest(&token)" in load
            and ".active_session_user(&digest)" in load
            and ".report(actor,&digest,team_id," in re.sub(r"\s+", "", load)
            and "live.token_hash=$5::bytea" in repo
            and "live.revoked_at IS NULL AND live.expires_at>now()" in repo
            and "WHERE t.id=$1 AND (t.owner_user_id=$2 OR EXISTS (" in repo
            and "WHERE me.team_id=t.id AND me.user_id=$2" in repo
            and "FROM authorized t" in repo
            and "tb.team_id=t.id AND tb.is_active" in repo
            and "bm.user_id=b.owner_user_id AND bm.role='owner' AND bm.is_active" in repo
            and "b.owner_user_id=tb.added_by_user_id) AS financial_included" in repo
            and "JOIN scope s ON s.id=c.book_id AND s.financial_included" in repo
            and "FROM authorized a CROSS JOIN boundaries w" in repo
        ):
            errors.append(f"{label}: Team analytics lacks exact live membership, current Book owner or financial boundary")
    if (entry["source"] == "crates/web/src/auth/teams.rs"
            and admin_key == ("GET", "/teams", "directory::show")):
        repo = _strip_comments(_production(
            (root / "crates/books/src/repositories/translation_team_publication/directory.rs")
            .read_text(encoding="utf-8")))
        if not (
            policy == "public"
            and ".public_directory(" in body
            and ".session_token(&headers)" in body
            and "session_token_digest(&token)" in body
            and "WHERE t.public_profile_enabled" in repo
            and "owner.account_state='active'" in repo
            and "FROM translation_team_public_books b" in repo
            and "JOIN stats ON stats.team_id=c.id" in repo
            and "FROM translation_team_public_members m" in repo
            and "s.token_hash=$1::bytea" in repo
            and "s.revoked_at IS NULL AND s.expires_at>now()" in repo
            and "g.level='pro_adult' AND g.is_active" in repo
            and "LIMIT $4 OFFSET $5" in repo
        ):
            errors.append(f"{label}: public Team directory lacks bounded public projection")
    if (entry["source"] == "crates/web/src/author_cover_http.rs"
            and admin_key == ("GET", "/covers/teams/{id}/{kind}", "team_media::public_image")):
        repo = _strip_comments(_production(
            (root / "crates/books/src/repositories/translation_team_media.rs")
            .read_text(encoding="utf-8")))
        reader = functions.get("read_verified", "")
        if not (
            policy == "public"
            and body.count("repo.public_current(id).await") == 2
            and "read_verified(state.storage.as_ref(), &candidate)" in body
            and "rows.contains(&candidate)" in body
            and "t.id=c.team_id AND t.public_profile_enabled" in repo
            and "owner.account_state='active'" in repo
            and "c.status='approved'" in repo
            and "storage.get_bounded(&candidate.storage_key, size)" in reader
            and "checksum.as_slice() != candidate.sha256.as_slice()" in reader
        ):
            errors.append(f"{label}: public Team image lacks current publication and object proof")
    if entry["method"] in WRITES:
        if policy in {"deny", "public", "observation"}:
            pass
        elif not (
            re.search(r"\bsame_origin\s*\(", evidence)
            and re.search(r"\bvalid_csrf\s*\(", evidence)
            and "StatusCode::FORBIDDEN" in evidence
        ):
            errors.append(f"{label}: missing Origin+CSRF rejection")
    rec_admin = {
        ("GET", "/api/v1/odmen/recommendations/quality", "admin::quality"),
        ("GET", "/api/v1/odmen/recommendations/contextual", "admin::contextual::status"),
        ("POST", "/api/v1/odmen/recommendations/contextual", "admin::contextual::control"),
        ("GET", "/odmen/recommendations/contextual", "admin::contextual::page"),
        ("POST", "/odmen/recommendations/contextual", "admin::contextual::form"),
        ("POST", "/api/v1/odmen/recommendations/control", "admin::control"),
        ("GET", "/odmen/recommendations/manage", "admin::page"),
        ("GET", "/odmen/recommendations", "admin::shares_page"),
        ("POST", "/odmen/recommendations", "admin::shares_submit"),
        ("GET", "/odmen/recommendations/shelf-preview", "admin::shelf::page"),
        ("POST", "/odmen/recommendations/manage", "admin::form_control"),
    }
    if (entry["template"] == "/me/refunds"
            and entry["source"] == "crates/web/src/auth/refund_browser.rs"):
        if entry["method"] == "POST":
            checks = ("!enabled(&state)", "session_user(&state, &headers)",
                      "same_origin(&headers)", "valid_csrf(&headers",
                      "IdempotencyKey::parse(&form.command_key)",
                      ".request_once(actor, purchase, &key, &form.reason)")
            if not all(check in evidence for check in checks):
                errors.append(f"{label}: S036 buyer refund cannot bypass session/CSRF/policy")
        elif entry["method"] == "GET" and not (
                "!enabled(&state)" in evidence
                and "recent_for_buyer(actor)" in evidence
                and "session_user(&state, &headers)" in evidence):
            errors.append(f"{label}: S036 refund history must remain buyer-scoped")
    route_key = (entry["method"], entry["template"], entry["handler"])
    continuation_stats_owner = (
        route_key == ("GET", "/me/stats/continuations", "continuation_stats::owner")
        and entry["source"] == "crates/web/src/auth.rs"
    )
    continuation_stats_admin = (
        route_key == ("GET", "/odmen/audience/continuations", "continuation_stats::administrator")
        and entry["source"] == "crates/web/src/auth.rs"
    )
    # RET-R03: these two reports must prove their own live guard and explicit
    # SQL scope. A helper naming convention or merely an inventory policy is
    # never enough to authorize the sitewide read.
    if continuation_stats_owner and not continuation_owner_delegate and not all(marker in body for marker in (
        "match super::session_user(&state, &headers).await",
        "Ok(Some(actor)) => actor",
        "Ok(None) => return private_response(Redirect::to(\"/login\"), &[])",
        ".stats_report(Some(actor), cursor)",
    )):
        errors.append(f"{label}: owner demand statistics must use live actor-scoped report")
    if continuation_stats_admin and not continuation_admin_delegate and not (
        all(marker in body for marker in (
            "session_token_digest(&token)",
            "session_actor(",
            "if !verified.administrator",
            "StatusCode::FORBIDDEN",
            "StatusCode::UNAUTHORIZED",
            ".stats_report(None, cursor)",
        ))
        and body.index("if !verified.administrator") < body.index(".stats_report(None, cursor)")
    ):
        errors.append(f"{label}: sitewide demand report must prove live administrator authority")
    audience_admin = (
        route_key in {
            ("GET", "/odmen/audience", "page"),
            ("GET", "/odmen/audience/books", "books::page"),
            ("GET", "/odmen/audience/commerce", "commerce::page"),
            ("GET", "/odmen/audience/groups", "groups::page"),
            ("GET", "/odmen/audience/returns", "returns::page"),
            ("GET", "/odmen/audience/visits", "visits::page"),
            ("GET", "/odmen/audience/funnel", "funnel::page"),
            ("GET", "/odmen/audience/reading", "canonical::page"),
            ("GET", "/odmen/audience/signals", "signals::page"),
            ("GET", "/odmen/audience/pages", "public_pages::page"),
            ("GET", "/odmen/audience/seo", "seo::page"),
            ("POST", "/odmen/audience/seo/refresh", "seo::refresh"),
        }
        and entry["source"] == "crates/web/src/auth/audience_http.rs"
    )
    if audience_admin and policy != "administrator":
        errors.append(f"{label}: FLOW audience must remain administrator-only")
    e12_team = {
        ("GET", "/me/books/{id}/issues", "text_issues::author_page"),
        ("POST", "/me/books/{id}/issues/{issue_id}/status", "text_issues::change_status"),
    }
    if route_key == (
        "POST", "/api/v1/reader/chapters/{chapter_id}/text-issues",
        "text_issues::submit",
    ) and policy != "scoped":
        errors.append(f"{label}: E-12 paid correction must remain actor-scoped")
    if route_key in e12_team and policy != "scoped":
        errors.append(f"{label}: E-12 team triage must remain actor-scoped")
    if route_key in rec_admin and policy != "administrator":
        errors.append(f"{label}: recommendation administration policy downgraded")
    if entry["source"] == "crates/web/src/recommendation_http/mod.rs" and route_key in {
        ("GET", "/odmen/recommendations", "admin::shares_page"),
        ("POST", "/odmen/recommendations", "admin::shares_submit"),
    }:
        expected = (
            "actor(&state, &headers).await",
            "tokio::time::timeout(",
            "Duration::from_millis(950)",
            "pages::secure_page(",
        )
        if not all(marker in body for marker in expected):
            errors.append(f"{label}: shares dashboard lost bounded admin authentication")
        if entry["method"] == "GET":
            if not all(marker in body for marker in (
                ".shelf_share_policy()", "actor(&state, &headers).await",
                "csrf_for_page(&headers)",
            )):
                errors.append(f"{label}: share policy read must be authenticated and CSRF-bound")
        else:
            required = (
                "csrf(&state, &headers, &form.csrf_token)",
                "form.shares()",
                "session_token_digest(&token)",
                ".set_shelf_share_policy_with_limit(",
                "form.editorial_limit()",
                "selected.editorial_limit()",
                "form.expected_revision",
                "share_status",
            )
            if not all(marker in body for marker in required):
                errors.append(f"{label}: share policy mutation lost CSRF, CAS or session-bound write")

    # The canonical public reader also supports a privileged mode, but only
    # after its own live role check and the same exact D/current-pointer helper.
    if flow_route == ("GET", "/reader/{id}", "crates/web/src/lib.rs",
                      "public_reader_http::routed_reader_page"):
        canonical = re.sub(r"\s+", "", functions.get("reader_page", ""))
        private = re.sub(r"\s+", "", functions.get("administrator_private_view", ""))
        try:
            admin_source = (root / "crates/web/src/paid_grants_http/admin_reader.rs").read_text(
                encoding="utf-8")
            shared = _functions(admin_source).get("authorized_view", "")
        except OSError:
            shared = ""
        if not (
            "reader_page(" in body
            and "matchadministrator_private_view(&state,&headers,id,admin_origin.as_ref()).await" in canonical
            and "Ok(Some(view))=>returnview" in canonical
            and all(marker in private for marker in (
                "if!state.private_admin_reader_enabled{returnOk(None);}",
                "cookies.session_token(headers)",
                "session_token_digest(&session)",
                ".session_actor(&digest)",
                "actor.filter(|actor|actor.administrator)",
                "PgAdministratorReaderEntitlements::new(accounts.pool().clone(),digest)",
                "admin_reader::authorized_view(&authority,Actor{user_id:actor_id},chapter_id,cookies,headers,origin,)",
            ))
            and _admin_reader_view_proof(shared)
        ):
            errors.append(f"{label}: canonical admin mode lacks live A/D reader delegation")

    if policy == "admin_reader":
        # Only the exact read-only shell and one session-bound CSRF POST for
        # current unsealed bodies. Never permit a generic paid grant, wallet
        # command, export or arbitrary privileged route through this policy.
        allowed_shell = (
            entry["method"] == "GET"
            and entry["template"] == "/read/odmen/{chapter_id}"
            and entry["source"] == "crates/web/src/paid_grants_http.rs"
            and entry["handler"] == "admin_reader::admin_reader"
        )
        allowed_unsealed = (
            entry["method"] == "POST"
            and entry["template"] == "/api/v1/reader/chapters/{chapter_id}/odmen-unsealed"
            and entry["source"] == "crates/web/src/paid_grants_http.rs"
            and entry["handler"] == "admin_unsealed::read"
        )
        allowed_history = history_binding and entry["source"] == "crates/web/src/paid_grants_http.rs"
        allowed_sealed = sealed_binding and entry["source"] == "crates/web/src/paid_grants_http.rs"
        if not (allowed_shell or allowed_unsealed or allowed_history or allowed_sealed):
            errors.append(f"{label}: unreviewed site administrator reader route")
        if allowed_sealed and not (
            ("sealed_history(" in evidence or "issue_paid_chapter_grant(" in evidence
             or "issue_paid_admin_asset_grant(" in evidence)
            and "authenticate_sealed_admin(" in evidence
            and "state.cookies.valid_csrf(headers" in evidence
            and "state.cookies.same_origin(headers)" in evidence
            and "StatusCode::FORBIDDEN" in evidence
            and "StatusCode::UNAUTHORIZED" in evidence
        ):
            errors.append(f"{label}: sealed history lacks live A/CSRF/D proof")
        if allowed_sealed and entry["handler"] != "admin_sealed_history::list" and not (
            "state.admin_audit.record(" in evidence
            or ".admin_audit" in evidence and ".record(" in evidence
        ):
            errors.append(f"{label}: sealed history must audit signed delivery")
        if allowed_history and not (
            "unsealed_historical_version(" in evidence
            or "unsealed_history(" in evidence
        ):
            errors.append(f"{label}: history must use a live chapter-version entitlement")
        if allowed_history and not (
            "state.cookies.same_origin(headers)" in evidence
            and "state.cookies.valid_csrf(headers" in evidence
            and "StatusCode::UNAUTHORIZED" in evidence
            and "StatusCode::FORBIDDEN" in evidence
        ):
            errors.append(f"{label}: history lacks required A/CSRF denial")
        common = (
            "session_token_digest(&session)",
            "session_actor(&digest)",
            "if actor.administrator",
            "PgAdministratorReaderEntitlements::new",
            "StatusCode::FORBIDDEN",
            "StatusCode::UNAUTHORIZED",
        )
        if not all(marker in evidence for marker in common):
            if not (allowed_sealed and all(marker in evidence for marker in (
                "session_token_digest(&session)",
                "session_actor(&digest)",
                "if actor.administrator",
                "StatusCode::FORBIDDEN",
                "StatusCode::UNAUTHORIZED",
            )) and (
                "PgAdministratorReaderEntitlements::new" in evidence
                or "PgAdministratorHistoricalEditionEntitlements::new" in evidence
            )):
                errors.append(f"{label}: missing live administrator read-entitlement proof")
        if allowed_shell and not (
            "matchauthorized_view(&authority,Actor{user_id:actor_id},chapter_id,&state.cookies,&headers,s3_origin,).await"
            in re.sub(r"\s+", "", body)
            and _admin_reader_view_proof(functions.get("authorized_view", ""))
        ):
            errors.append(f"{label}: admin shell lacks sealed D entitlement or current-view delegation")
        if allowed_unsealed and not (
            evidence.count(".unsealed_version(") >= 2
            and "state.admin_unsealed.read(pinned)" in evidence
            and "state.cookies.same_origin(&headers)" in evidence
            and "state.cookies.valid_csrf(&headers" in evidence
            and "StatusCode::CONFLICT" in evidence
        ):
            errors.append(f"{label}: unsealed admin text lacks double D check and CSRF")
    if policy == "administrator":
        rec_binding = (route_key in rec_admin
                       and entry["source"] == "crates/web/src/recommendation_http/mod.rs")
        if not (rec_binding or audience_admin or audited_exposure
                or continuation_stats_admin or admin_entry_proof):
            errors.append(f"{label}: administrator exception is not allowed here")
        role_guard = "!actor.administrator" if audience_admin or audited_exposure else "!verified.administrator"
        if not admin_entry_proof and not (
            "session_actor(" in evidence
            and role_guard in evidence
            and "StatusCode::FORBIDDEN" in evidence
        ):
            errors.append(f"{label}: missing independent administrator role guard")
        audience_read = (
            ".report(days, provider, q.after.as_deref())" if audience_seo and entry["method"] == "GET"
            else ".request_refresh(provider)" if audience_seo and entry["method"] == "POST"
            else ".report(book, days, None)" if audience_commerce
            else ".report(days, q.before)" if audience_signals
            else ".report(origin.origin())" if audience_pages
            else ".report(days)" if audience_visits or audience_funnel
            else ".returns_report(days)" if audience_returns
            else f".{audience_child}_report(&query)" if audience_child else ".report(days)"
        )
        if audience_admin and not (
            "administrator(&state, &headers)" in body
            and audience_read in body
            and "session_token_digest(&token)" in evidence
            and "StatusCode::UNAUTHORIZED" in evidence
        ):
            errors.append(f"{label}: FLOW audience must authorize before its bounded read")
        if audience_child and not (
            "match timeout_at(deadline, administrator(&state, &headers)).await" in body
            and "Ok(Err(status)) => return secure(status)" in body
            and "Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE)" in body
            and audience_read in body
            and body.index("administrator(&state, &headers)") < body.index(audience_read)
        ):
            errors.append(f"{label}: FLOW {audience_child} must reject failed authorization before reading")
        if audience_commerce and not (
            body.count("match timeout_at(deadline, administrator(&state, &headers)).await") == 3
            and body.count("Ok(Err(status)) => return secure(status)") == 3
            and body.count("Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE)") == 3
            and audience_read in body and ".site_report(days)" in body
            and ".layer_report(days, query.layer_id)" in body
            and body.index("administrator(&state, &headers)") < body.index(audience_read)
            < body.index("administrator(&state, &headers)", body.index(audience_read))
            < body.index(".site_report(days)") < body.index(".layer_report(days, query.layer_id)")
            < body.rindex("administrator(&state, &headers)")
            and body.count("crate::flow_navigation::admit()") == 2
            and "Duration::from_millis(950)" in body
            and "secure(audience_layout(" in body
        ):
            errors.append(f"{label}: FLOW commerce must keep bounded read and fresh administrator checks")
        if (audience_signals or audience_pages) and not (
            "Duration::from_millis(950)" in body
            and "timeout_at(deadline, store.report(" in body
            and "secure((status, render::page(" in body
        ):
            errors.append(f"{label}: FLOW signals/pages must keep one bounded secure administrator read")
        if audience_returns and not _audience_returns_are_bounded(body):
            errors.append(
                f"{label}: FLOW returns must keep all three report reads behind live authorization and its deadline"
            )
        if audience_funnel and not _audience_funnel_is_bounded(body):
            errors.append(
                f"{label}: FLOW funnel must keep its secure report behind live authorization and one deadline"
            )
    # Registration confirmation is an exact, limited bearer-proof exception.
    # It must never fall back to bearer-only consumption in automatic mode.
    if entry["template"] == "/me/email-confirmation/resend":
        required = (
            'state.cookies.same_origin(&headers)',
            'state.cookies.valid_csrf(&headers, &form.csrf_token)',
            'match session_user(&state, &headers).await',
            'login_limiter::limit(',
            '"email-confirm-resend"',
            'registration_email_state(actor)',
            'RegistrationEmailState::Verified',
            'if !resend_available(&state)',
            'queue.reserve()',
            'mailbox_candidate(actor)',
            'login_limiter::verified_client_ip(',
            'super::registration_mail::capture(candidate.transport_address(), ip)',
            '.request_registration_resend(actor, &session_token_digest(&session), &candidate, source)',
        )
        if (entry["method"] != "POST" or policy != "session"
                or entry["handler"] != "email_confirmation::resend"
                or entry["source"] != "crates/web/src/auth/settings_routes.rs"
                or not all(marker in body for marker in required)):
            errors.append(f"{label}: email resend missing authenticated bounded source gate")
    if entry["template"] == "/confirm-email" and entry["method"] == "POST":
        required = (
            'if !state.cookies.same_origin(&headers)',
            'state.cookies.valid_csrf(&headers, &form.csrf_token)',
            'match session_user(&state, &headers).await',
            'if form.mode == ConfirmationMode::Automatic && actor.is_none()',
            'if form.mode != ConfirmationMode::Manual',
            'login_limiter::limit_anonymous_email_confirmation(',
            '.consume_email_ownership_proof(actor, &session_token_digest(&session), &digest)',
            '.consume_email_ownership_by_token(&digest)',
        )
        if (policy != "recovery" or entry["handler"] != "email_confirmation::confirm"
                or entry["source"] != "crates/web/src/auth/settings_routes.rs"
                or not all(marker in body for marker in required)):
            errors.append(f"{label}: email confirmation missing automatic-owner or manual-proof boundary")
        anonymous_limit = _functions(limiter).get("limit_anonymous_email_confirmation", "")
        if not all(marker in anonymous_limit for marker in (
                "verified_client_ip(", '"auth:email-confirm-manual:global"',
                ".permit_auth_attempt(&key, 60, 600)", ".permit_auth_attempt(&key, 300, 600)")):
            errors.append(f"{label}: email confirmation missing bounded anonymous rate limit")
    if policy == "recovery":
        allowed = {("POST", "/forgot-password", "password_reset::request"),
                   ("POST", "/reset-password", "password_reset::confirm"),
                   ("POST", "/confirm-email", "email_confirmation::confirm")}
        if (entry["method"], entry["template"], entry["handler"]) not in allowed:
            errors.append(f"{label}: recovery exception is not allowed here")
        if ("login_limiter::limit(" not in evidence
                or ".permit_auth_attempt(&address_key, 60, 600)" not in _functions(limiter).get("limit", "")
                or "limit_identity(state, action, email).await" not in _functions(limiter).get("limit", "")
                or ".permit_auth_attempt(&identity_key, 8, 600)" not in _functions(limiter).get("limit_identity", "")):
            errors.append(f"{label}: missing distributed recovery rate limit")
    if policy == "entry":
        if entry["method"] != "POST" or entry["template"] not in {"/login", "/register"}:
            errors.append(f"{label}: entry exception only applies to login/register POST")
        # Identity AND peer-address throttles must remain independent.
        if ("login_limiter::limit(" not in evidence
                or ".permit_auth_attempt(&address_key, 60, 600)" not in _functions(limiter).get("limit", "")
                or "limit_identity(state, action, email).await" not in _functions(limiter).get("limit", "")
                or ".permit_auth_attempt(&identity_key, 8, 600)" not in _functions(limiter).get("limit_identity", "")):
            errors.append(f"{label}: missing distributed authentication rate limit")
    if policy == "csrf_only" and (entry["method"], entry["template"]) != ("POST", "/logout"):
        errors.append(f"{label}: CSRF-only exception only allowed for logout")
    if policy == "token":
        # The exception is reserved for this one protected service route.
        # Inspect actual handler and helper wiring, not a descriptive comment.
        endpoint = functions.get("endpoint", "")
        authorized = functions.get("authorized", "")
        if (entry["method"], entry["template"], entry["handler"]) != (
            "GET", "/metrics", "observability::metrics_endpoint"
        ):
            errors.append(f"{label}: token exception is not allowed here")
        if not (
            "TOR_METRICS_TOKEN" in body
            and re.search(r"\bendpoint\s*\(", body)
            and re.search(r"\bauthorized\s*\(", endpoint)
            and "StatusCode::NOT_FOUND" in endpoint
            and re.search(r"\bequal_secret\s*\(", authorized)
        ):
            errors.append(f"{label}: missing fail-closed token guard")

    if policy == "operator":
        # The only reviewed exception is the isolated read-only diagnostic page.
        # Verified independently from reader/author sessions and bearer metrics.
        operator = functions.get("authorized", "")
        gate = functions.get("respond", "")
        rejected = functions.get("denied", "")
        key = (entry["method"], entry["template"], entry["handler"])
        if key == ("GET", "/ops/traces", "operator_traces::page"):
            if not (
                "TOR_OBS_OPERATOR_PASSWORD" in body
                and "respond(" in body
                and "if !authorized(&headers, secret)" in gate
                and "return denied()" in gate
                and "StatusCode::UNAUTHORIZED" in rejected
                and "get_all(header::AUTHORIZATION)" in operator
                and "Basic " in operator
                and "equal_secret(" in operator
            ):
                errors.append(f"{label}: trace operator password boundary missing")
        elif key == ("GET", "/ops/overview", "operator_overview::page"):
            if not (
                "TOR_OBS_OPERATOR_PASSWORD" in body
                and "respond(headers, secret.as_deref(), state.postgres).await" in body
                and "if !operator_traces::authorized(&headers, secret)" in gate
                and "return operator_traces::denied()" in gate
                and "operator_traces::secure(render(&summary))" in gate
            ):
                errors.append(f"{label}: overview must re-use exact operator gate before database access")
        else:
            errors.append(f"{label}: operator privilege reserved for two reviewed read-only pages")

    if policy == "deny" and "StatusCode::NOT_FOUND" not in evidence:
        errors.append(f"{label}: disabled endpoint no longer denies")
    return errors


def check(root: Path = ROOT) -> list[str]:
    try:
        data = json.loads((root / INVENTORY).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        return [f"RIL security inventory unavailable: {exc}"]
    if data.get("schema") != "tor_ril08_route_policies_v1":
        return ["wrong RIL-08 inventory version"]
    inventory = data.get("routes")
    if not isinstance(inventory, list):
        return ["RIL-08 inventory routes must be a list"]
    errors: list[str] = []
    actual: list[dict[str, str]] = []
    files = list((root / "crates").glob("*/src/**/*.rs"))
    for path in sorted(files):
        source = path.relative_to(root).as_posix()
        text = path.read_text(encoding="utf-8")
        discovered, failures = _route_calls(text, source)
        actual.extend(discovered)
        errors.extend(failures)
    def key(record: dict[str, str]) -> tuple[str, str, str, str]:
        return tuple(record.get(field, "") for field in ("method", "template", "source", "handler"))
    old = [key(r) for r in inventory]
    found = [key(r) for r in actual]
    for record in set(found) - set(old):
        errors.append(f"route without reviewed security policy: {record}")
    for record in set(old) - set(found):
        errors.append(f"stale security policy/handler mismatch: {record}")
    if len(old) != len(set(old)) or len(found) != len(set(found)):
        errors.append("duplicate route-policy binding or registration")
    if not actual:
        errors.append("no registered routes discovered")
    try:
        limiter = _strip_comments(
            (root / "crates/web/src/auth/login_limiter.rs").read_text(encoding="utf-8")
        )
    except OSError:
        limiter = ""
    source_cache: dict[Path, dict[str, str]] = {}
    for entry in inventory:
        if not isinstance(entry, dict):
            errors.append("route policy must be an object")
            continue
        path = _handler_file(root, entry)
        if path not in source_cache:
            try:
                source_cache[path] = _functions(path.read_text(encoding="utf-8"))
            except OSError:
                source_cache[path] = {}
        if (entry.get("method"), entry.get("template")) in {
            ("POST", "/layers/{layer_id}/purchase"),
            ("POST", "/api/v1/layers/{layer_id}/purchase"),
        }:
            helper_path = root / "crates/web/src/auth/layer_checkout_api.rs"
            try:
                source_cache[path]["__layer_charge"] = _functions(
                    helper_path.read_text(encoding="utf-8")
                ).get("charge", "")
            except OSError:
                source_cache[path]["__layer_charge"] = ""
        if _system_mail_key(entry) in SYSTEM_MAIL_ADMIN or _system_mail_key(entry) == POSTBOX_RELAY:
            for evidence_name, relative_path in (
                ("__mail_cost_repository", "crates/mail/src/repositories/cost/admin.rs"),
                ("__mail_month_reconciliation", "crates/mail/src/repositories/cost/admin/reconciliation.rs"),
                ("__mail_profile_repository", "crates/mail/src/repositories/postbox_profile.rs"),
                ("__mail_profile_http", "crates/web/src/auth/admin_mail_cost/profile.rs"),
                ("__mail_profile_runtime", "crates/web/src/flow_runtime/mail.rs"),
                ("__mail_activation_repository", "crates/mail/src/repositories/launch/activation.rs"),
                ("__mail_delivery_repository", "crates/mail/src/repositories/launch/delivery.rs"),
                ("__mail_delivery_crypto", "crates/mail/src/domain/quota/identity/mod.rs"),
                ("__mail_test_repository", "crates/mail/src/repositories/launch/operator_test.rs"),
                ("__mail_test_sender", "crates/mail/src/services/operator_test.rs"),
                ("__mail_launch_repository", "crates/mail/src/repositories/launch.rs"),
                ("__mail_relay_crypto", "crates/mail/src/domain/postbox/relay.rs"),
            ):
                try:
                    source_cache[path][evidence_name] = _strip_comments(
                        _production((root / relative_path).read_text(encoding="utf-8"))
                    )
                except OSError:
                    source_cache[path][evidence_name] = ""
        if (_system_mail_key(entry) in SYSTEM_MAIL_ADMIN
                and entry["handler"] in {"activation::review", "activation::confirm"}):
            try:
                child = _production(path.read_text(encoding="utf-8"))
                parent = _functions((root / entry["source"]).read_text(encoding="utf-8"))
                imported = "use super::{operator, pages, profile, valid_csrf, AuthState};" in child
                for name in ("operator", "valid_csrf"):
                    source_cache[path][name] = parent.get(name, "") if imported else ""
            except OSError:
                source_cache[path]["operator"] = ""
                source_cache[path]["valid_csrf"] = ""
        if _layer_asset_binding(entry):
            try:
                child = _strip_comments(_production(path.read_text(encoding="utf-8")))
                parent = _functions((path.parent.with_suffix(".rs")).read_text(encoding="utf-8"))
                imported = "use super::{actor, csrf_valid, deny, FreeGrantState};" in child
                for helper in ("actor", "csrf_valid"):
                    source_cache[path][helper] = (
                        parent.get(helper, "") if imported and helper not in _functions(child) else ""
                    )
            except OSError:
                for helper in ("actor", "csrf_valid"):
                    source_cache[path][helper] = ""
        if _paid_grant_auth_binding(entry):
            try:
                parent = _strip_comments(_production((root / entry["source"]).read_text(encoding="utf-8")))
                auth_file = root / "crates/web/src/paid_grants_http/request_auth.rs"
                shared = _functions(auth_file.read_text(encoding="utf-8"))
                source_cache[path]["__paid_grant_request_auth"] = (
                    shared.get("authenticate_grant", "")
                    if re.search(r"(?m)^mod request_auth;$", parent) else ""
                )
            except OSError:
                source_cache[path]["__paid_grant_request_auth"] = ""
        if entry.get("policy") == "observation":
            # Read reviewed owner evidence from this invocation's root, including
            # mutation fixtures. Never substitute the module-global checkout.
            helpers = (
                ("crates/recommendations/src/repositories/exposure/write.rs",
                 ("register_in_epoch", "record_in_epoch", "register_inner", "record_inner", "epoch_fence")),
                ("crates/web/src/flow_exposure/worker.rs", ("store_batch",)),
            )
            for helper_file, names in helpers:
                try:
                    helper_source = (root / helper_file).read_text(encoding="utf-8")
                    # _functions intentionally recognizes free handlers at column
                    # zero. Normalize only these reviewed impl-method declarations.
                    helper_source = re.sub(
                        r"(?m)^    (?=(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+)",
                        "", helper_source,
                    )
                    helper_functions = _functions(helper_source)
                except OSError:
                    helper_functions = {}
                for name in names:
                    source_cache[path]["__flow_" + name] = helper_functions.get(name, "")
        if entry.get("policy") == "admin_s3_connection":
            repository = root / "crates/storage/src/repositories/admin_s3_profiles.rs"
            repo_source = (
                _strip_comments(_production(repository.read_text(encoding="utf-8")))
                if repository.exists() else ""
            )
            source_cache[path]["__admin_s3_repo"] = repo_source
            # Normalize only impl-method declaration indentation, not bodies.
            methods = _functions(re.sub(
                r"(?m)^    (?=(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+)",
                "", repo_source,
            ))
            source_cache[path]["__admin_s3_save"] = methods.get("save_verified", "")
            helper = repository.parent / "admin_s3_profiles/step_up.rs"
            source_cache[path]["__admin_s3_consume"] = (
                _functions(helper.read_text(encoding="utf-8")).get("consume", "")
                if helper.exists() else ""
            )
        if entry.get("policy") == "admin_session_management":
            repository = root / "crates/accounts/src/repositories/admin_sessions.rs"
            source_cache[path]["__admin_session_repo"] = (
                _strip_comments(_production(repository.read_text(encoding="utf-8")))
                if repository.exists() else ""
            )
        if entry.get("policy") == "admin_book_creation":
            repository = root / "crates/accounts/src/repositories/book_creation_permission.rs"
            source_cache[path]["__book_creation_permission_repo"] = (
                _strip_comments(_production(repository.read_text(encoding="utf-8")))
                if repository.exists() else ""
            )
        if entry.get("policy") == "support_requester":
            identity_file = root / "crates/web/src/auth/support_identity.rs"
            source_cache[path]["__support_identity"] = (
                _strip_comments(identity_file.read_text(encoding="utf-8"))
                if identity_file.exists() else ""
            )
        if _s049_shared_session_policy(entry) is not None:
            # The child must actually import the parent implementation, and
            # may not shadow it with a local function. Read the checked root.
            try:
                child = _strip_comments(_production(path.read_text(encoding="utf-8")))
                parent = _functions((root / entry["source"]).read_text(encoding="utf-8"))
                imported = re.search(
                    # Presentation helpers are not authorization evidence.
                    # Both reviewed import forms bind the exact same parent
                    # session_user; removing the unused page helper is safe.
                    r"(?m)^use super::\{deny, (?:page, )?session_user, status, ShareState\};$",
                    child,
                )
                source_cache[path]["session_user"] = (
                    parent.get("session_user", "")
                    if imported and "session_user" not in _functions(child) else ""
                )
            except OSError:
                source_cache[path]["session_user"] = ""
        if (entry.get("source") == "crates/web/src/editorial_http/mod.rs"
                and entry.get("handler") in {
                    "admin::page", "admin::submit", "home_admin::page", "home_admin::submit",
                }):
            child = _strip_comments(_production(path.read_text(encoding="utf-8")))
            imported = re.search(r"use\s+super::\{[^}]*\badministrator\b", child)
            parent = _functions((root / entry["source"]).read_text(encoding="utf-8"))
            source_cache[path]["administrator"] = parent.get("administrator", "") if imported else ""
        if (entry.get("source") == "crates/web/src/auth/audience_http.rs"
                and (entry.get("method"), entry.get("template"), entry.get("handler"))
                    in {
                        ("GET", "/odmen/audience/books", "books::page"),
                        ("GET", "/odmen/audience/commerce", "commerce::page"),
                        ("GET", "/odmen/audience/groups", "groups::page"),
                        ("GET", "/odmen/audience/returns", "returns::page"),
                        ("GET", "/odmen/audience/visits", "visits::page"),
                        ("GET", "/odmen/audience/funnel", "funnel::page"),
            ("GET", "/odmen/audience/reading", "canonical::page"),
            ("GET", "/odmen/audience/signals", "signals::page"),
            ("GET", "/odmen/audience/pages", "public_pages::page"),
            ("GET", "/odmen/audience/seo", "seo::page"),
            ("POST", "/odmen/audience/seo/refresh", "seo::refresh"),
                    }):
            try:
                child = _strip_comments(_production(path.read_text(encoding="utf-8")))
                imported = re.search(r"\buse\s+super::\{[^}]*\badministrator\b[^}]*\}", child)
                parent = _functions((root / entry["source"]).read_text(encoding="utf-8"))
                source_cache[path]["__audience_administrator"] = (
                    parent.get("administrator", "")
                    if imported and "administrator" not in source_cache[path] else ""
                )
            except OSError:
                source_cache[path]["__audience_administrator"] = ""
        if (entry.get("source") == "crates/web/src/recommendation_http/mod.rs"
                and entry.get("handler") in {"admin::contextual::page", "admin::contextual::status",
                                              "admin::contextual::control", "admin::contextual::form"}):
            try:
                child = _production(path.read_text(encoding="utf-8"))
                parent = _functions((root / "crates/web/src/recommendation_http/admin.rs").read_text(encoding="utf-8"))
                imported = re.search(r"use\s+super::\{\s*actor,\s*csrf\s*\}", child)
                for helper in ("actor", "csrf"):
                    source_cache[path][helper] = parent.get(helper, "") if imported else ""
            except OSError:
                source_cache[path]["actor"] = ""
                source_cache[path]["csrf"] = ""
        if (entry.get("source") == "crates/web/src/recommendation_http/mod.rs"
                and entry.get("handler") == "admin::shelf::page"):
            try:
                child = _production(path.read_text(encoding="utf-8"))
                parent = _functions((root / "crates/web/src/recommendation_http/admin.rs").read_text(encoding="utf-8"))
                imported = re.search(r"use\s+super::\{\s*actor\s*,", child)
                source_cache[path]["actor"] = parent.get("actor", "") if imported else ""
            except OSError:
                source_cache[path]["actor"] = ""
        if (entry.get("source") == "crates/web/src/recommendation_http/mod.rs"
                and entry.get("handler") == "topics::submit"
                and entry.get("template") == "/me/recommendations/topics"):
            try:
                child = _production(path.read_text(encoding="utf-8"))
                api = _functions((root / "crates/web/src/recommendation_http/api.rs")
                                 .read_text(encoding="utf-8"))
                imported = re.search(r"use\s+super::\{\s*api,\s*Runtime\s*\}", child)
                for helper in ("actor", "csrf"):
                    source_cache[path][helper] = api.get(helper, "") if imported else ""
            except OSError:
                source_cache[path]["actor"] = ""
                source_cache[path]["csrf"] = ""
        if _retired_policy(entry):
            try:
                api = _functions((root / "crates/web/src/recommendation_http/api.rs")
                                 .read_text(encoding="utf-8"))
                source_cache[path]["__retired_response"] = api.get("retired", "")
                source_cache[path]["__retired_actor"] = api.get("actor", "")
                source_cache[path]["__retired_csrf"] = api.get("csrf", "")
            except OSError:
                source_cache[path]["__retired_response"] = ""
        errors.extend(_verify(entry, source_cache[path], limiter, root))
    return errors


if __name__ == "__main__":
    findings = check()
    for finding in findings:
        print("FAIL:", finding, file=sys.stderr)
    if findings:
        raise SystemExit(1)
    print("RIL-08: all registered route+method+handler bindings have reviewed"
          " session/scope/owner/CSRF/rate guard evidence")
