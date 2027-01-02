#!/usr/bin/env python3
"""RIL-09: read-only route fingerprint and Nginx HTTPS exposure audit.

Offline CI checks only repository contracts. The optional --nginx-dump and
--origin checks MUST run on the actual VPS to establish external exposure.
No secrets, complete configuration, cookies or HTML responses are printed.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import ssl
import sys
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
INVENTORY = Path("docs/contracts/ril-route-guards-v1.json")
EXPECTED_HOST = "pandaolate.ru"
EXPECTED_UPSTREAM = "http://127.0.0.1:3000"
AUDITED_ADMIN_MAIL = {
    ("GET", "/odmen/mail", "admin_mail::index", "admin_mail"),
    ("GET", "/odmen/mail/users/{user_id}", "admin_mail::user", "admin_mail"),
    ("GET", "/odmen/mail/{id}", "admin_mail::conversation", "admin_mail"),
    ("GET", "/odmen/mail/groups", "admin_mail::groups", "admin_mail"),
    ("GET", "/odmen/mail/groups/{id}", "admin_mail::group", "admin_mail"),
    ("GET", "/odmen/mail/book-rooms", "admin_mail::book_rooms", "admin_mail"),
    ("GET", "/odmen/mail/book-rooms/{id}", "admin_mail::book_room", "admin_mail"),
}
AUDITED_S049_ADMIN = {
    ("GET", "/odmen/recommendation-reports", "admin_reports::queue", "admin_share_reports"),
    ("POST", "/odmen/recommendation-reports/{share_id}/decision",
     "admin_reports::decide", "admin_share_reports"),
}
AUDITED_S049_BOOK_ADMIN = {
    ("GET", "/odmen/book-reports", "content_reports::queue", "admin_book_reports"),
    ("POST", "/odmen/book-reports/{report_id}/decision",
     "content_reports::decide", "admin_book_reports"),
}
AUDITED_S049_PAID_COMMENT_APPEALS = {
    ("GET", "/odmen/paid-comment-appeals", "paid_comment_appeals::queue", "admin_paid_comment_appeals"),
    ("POST", "/odmen/paid-comment-appeals/{appeal_id}/decision",
     "paid_comment_appeals::decide", "admin_paid_comment_appeals"),
}
AUDITED_S049_FREE_COMMENT_APPEALS = {
    ("GET", "/odmen/free-comment-appeals", "free_comment_appeals::queue", "admin_free_comment_appeals"),
    ("POST", "/odmen/free-comment-appeals/{appeal_id}/decision",
     "free_comment_appeals::decide", "admin_free_comment_appeals"),
}
AUDITED_S049_FREE_COMMENT_ADMIN = {
    ("GET", "/odmen/free-comment-reports", "free_comment_reviews::queue", "admin_free_comment_reports"),
    ("POST", "/odmen/free-comment-reports/{report_id}/decision",
     "free_comment_reviews::decide", "admin_free_comment_reports"),
}
AUDITED_S049_PAID_COMMENT_ADMIN = {
    ("GET", "/odmen/paid-comment-reports", "paid_comment_reviews::queue", "admin_paid_comment_reports"),
    ("POST", "/odmen/paid-comment-reports/{report_id}/decision",
     "paid_comment_reviews::decide", "admin_paid_comment_reports"),
}
AUDITED_S049_COMMENT_APPEALS = {
    ("GET", "/odmen/book-comment-appeals", "comment_appeals::queue", "admin_comment_appeals"),
    ("POST", "/odmen/book-comment-appeals/{appeal_id}/decision",
     "comment_appeals::decide", "admin_comment_appeals"),
}
AUDITED_REFUND_ADMIN = {
    ("GET", "/odmen/finance/refunds", "page", "admin_refund"),
    ("GET", "/odmen/finance/refunds/user/{id}", "buyer", "admin_refund"),
    ("POST", "/odmen/finance/refunds/prepare", "prepare::submit", "admin_refund_prepare"),
    ("POST", "/odmen/finance/refunds/approve", "approval::submit", "admin_refund_approve"),
    ("POST", "/odmen/finance/refunds/reject", "rejection::submit", "admin_refund_reject"),
}
AUDITED_G09_ADMIN = {
    ("GET", "/odmen/storage/g09", "page", "admin_g09"),
    ("POST", "/odmen/storage/g09/{direction}/{scope}/{action}", "command", "admin_g09"),
}
AUDITED_SURPRISE_ADMIN = {
    ("GET", "/odmen/surprises", "page", "admin_surprises"),
    ("POST", "/odmen/surprises/policy", "policy", "admin_surprises"),
    ("POST", "/odmen/surprises/create", "create", "admin_surprises"),
    ("POST", "/odmen/surprises/{id}/state", "set_state", "admin_surprises"),
}
AUDITED_PAYOUT_ADMIN = {
    ("GET", "/odmen/finance/payouts", "queue", "admin_payout"),
    ("POST", "/odmen/finance/payouts/{id}/reject", "reject", "admin_payout"),
    ("GET", "/odmen/finance/payouts/{id}/quote", "quote", "admin_payout"),
    ("POST", "/odmen/finance/payouts/{id}/post", "posting::submit", "admin_payout"),
}
AUDITED_SUPPORT_ADMIN = {
    ("GET", "/odmen/support", "index", "support_admin"),
    ("GET", "/odmen/support/{id}", "page", "support_admin"),
    ("GET", "/odmen/support/{id}/messages", "messages", "support_admin"),
    ("POST", "/odmen/support/{id}/messages", "submit", "support_admin"),
    ("POST", "/odmen/support/{id}/read", "mark_read", "support_admin"),
    ("POST", "/odmen/support/{id}/close", "close", "support_admin"),
    ("POST", "/odmen/support/{id}/reopen", "reopen", "support_admin"),
}
PRIVATE_PROBES = (
    ("/me", {301, 302, 303, 307, 308, 401, 403, 404}),
    ("/api/v1/chapters/1/read", {403, 404}),
    ("/odmen", {403, 404}),
    ("/internal/metrics", {403, 404}),
    ("/.env", {403, 404}),
)


def fingerprint(root: Path = ROOT) -> dict:
    data = json.loads((root / INVENTORY).read_text(encoding="utf-8"))
    if data.get("schema") != "tor_ril08_route_policies_v1":
        raise ValueError("wrong route-policy registry version")
    rows = data["routes"]
    keys = sorted(
        (row["method"], row["template"], row["source"], row["handler"], row["policy"])
        for row in rows
    )
    if len(keys) != len(set(keys)):
        raise ValueError("ambiguous security route bindings")
    canonical = json.dumps(keys, ensure_ascii=True, separators=(",", ":"))
    return {
        "version": "ril_exposure_fingerprint_v1",
        "route_bindings": len(keys),
        "route_pairs": len(set((row[0], row[1]) for row in keys)),
        "sha256": hashlib.sha256(canonical.encode("utf-8")).hexdigest(),
    }


def check_repository(root: Path = ROOT) -> list[str]:
    problems = []
    try:
        data = json.loads((root / INVENTORY).read_text(encoding="utf-8"))
        routes = data["routes"]
        fingerprint(root)
        unit = (root / "ops/tor-web.service.example").read_text(encoding="utf-8")
        main = (root / "crates/web/src/main.rs").read_text(encoding="utf-8")
    except (OSError, ValueError, KeyError, TypeError) as exc:
        return [f"missing RIL exposure input: {exc}"]
    if "Environment=TOR_LISTEN_ADDR=127.0.0.1:3000" not in unit:
        problems.append("example TOR service must use loopback, never a public listener")
    if '"127.0.0.1:3000"' not in main:
        problems.append("default TOR listener is not loopback")
    if "Environment=TOR_AUTH_ENABLED=1" not in unit:
        problems.append("example production unit must explicitly enable auth")
    if "TOR_RIL_SINGLE_INSTANCE=1" in unit:
        problems.append("sample systemd must not enable personal path analysis by default")
    # The Panda intake is served only by a separate opt-in Unix listener.
    # Check all production web source files, not only the public router root.
    private_panda_source = "crates/web/src/panda_inbox_http.rs"
    private_panda_runtime = "crates/web/src/flow_runtime/panda.rs"
    panda_bindings = {
        ("POST", "/internal/panda/v1/inbox/claim", "claim", "panda_inbox"),
        ("POST", "/internal/panda/v1/inbox/commit", "commit", "panda_inbox"),
        ("POST", "/internal/panda/v1/delivery/claim", "delivery_claim", "panda_inbox"),
        ("POST", "/internal/panda/v1/delivery/begin", "delivery_begin", "panda_inbox"),
        ("POST", "/internal/panda/v1/delivery/record", "delivery_record", "panda_inbox"),
    }
    panda_present = any(row.get("policy") == "panda_inbox"
                        or row.get("source") == private_panda_source for row in routes)
    panda_private = False
    if panda_present:
        try:
            runtime = (root / private_panda_runtime).read_text(encoding="utf-8").split("#[cfg(test)]", 1)[0]
            occurrences = {}
            for file in (root / "crates/web/src").rglob("*.rs"):
                code = file.read_text(encoding="utf-8").split("#[cfg(test)]", 1)[0]
                count = len(re.findall(r"\bprivate_router\s*\(", code))
                if count:
                    occurrences[file.relative_to(root).as_posix()] = count
            panda_private = (
                occurrences == {private_panda_source: 1, private_panda_runtime: 1}
                and "UnixListener::bind(&path)" in runtime
                and "crate::panda_inbox_http::private_router(service)" in runtime
                and "axum::serve(listener, app)" in runtime
                and "TcpListener" not in runtime
                and "Environment=TOR_PANDA_INBOX_ENABLED=1" not in unit
            )
        except OSError:
            pass
        if not panda_private:
            problems.append("Panda inbox must remain isolated on its default-off Unix listener")
    for row in routes:
        template = row["template"]
        policy = row["policy"]
        if (template.startswith(("/odmen", "/internal")) or template == "/odmen") and policy != "deny":
            key = (row["method"], template, row["handler"], policy)
            allow_odmen = (
                row["source"] == "crates/web/src/auth.rs"
                and key == ("GET", "/odmen", "admin_entry::page", "administrator")
            )
            allow_mail = (row["source"] == "crates/web/src/auth/admin_mail_routes.rs"
                          and key in AUDITED_ADMIN_MAIL)
            allow_support = (row["source"] == "crates/web/src/auth/support_admin.rs"
                             and key in AUDITED_SUPPORT_ADMIN)
            allow_refund = (row["source"] == "crates/web/src/auth/admin_refund_review.rs"
                            and key in AUDITED_REFUND_ADMIN)
            allow_g09 = (row["source"] == "crates/web/src/g09_operator.rs"
                         and key in AUDITED_G09_ADMIN)
            allow_editorial = (row["source"] == "crates/web/src/editorial_http/mod.rs"
                               and key in {("GET", "/odmen/promotion/editorial", "admin::page", "admin_editorial"),
                                           ("POST", "/odmen/promotion/editorial", "admin::submit", "admin_editorial"),
                                           ("GET", "/odmen/promotion/home", "home_admin::page", "admin_editorial"),
                                           ("POST", "/odmen/promotion/home", "home_admin::submit", "admin_editorial")})
            # Only these two handler names have the independently reviewed
            # live administrator and session-bound CSRF/CAS proof in RIL-08.
            allow_ratio_admin = (
                row["source"] == "crates/web/src/recommendation_http/mod.rs"
                and key in {
                    ("GET", "/odmen/recommendations", "admin::shares_page", "administrator"),
                    ("POST", "/odmen/recommendations", "admin::shares_submit", "administrator"),
                }
            )
            allow_rec_admin_page = (
                row["source"] == "crates/web/src/recommendation_http/mod.rs"
                and key in {
                    ("GET", "/odmen/recommendations/manage", "admin::page", "administrator"),
                    ("POST", "/odmen/recommendations/manage", "admin::form_control", "administrator"),
                    ("GET", "/odmen/recommendations/contextual", "admin::contextual::page", "administrator"),
                    ("POST", "/odmen/recommendations/contextual", "admin::contextual::form", "administrator"),
                    ("GET", "/odmen/recommendations/shelf-preview", "admin::shelf::page", "administrator"),
                }
            )
            allow_observations = (row["source"] == "crates/web/src/flow_exposure/mod.rs"
                                  and key == ("GET", "/odmen/audience/exposure", "report::page", "administrator"))
            allow_surprise = (row["source"] == "crates/web/src/auth/surprise_admin.rs"
                              and key in AUDITED_SURPRISE_ADMIN)
            allow_payout = (row["source"] == "crates/web/src/auth/admin_creator_payouts.rs"
                            and key in AUDITED_PAYOUT_ADMIN)
            allow_s049 = (row["source"] == "crates/web/src/auth/book_shares.rs"
                          and key in AUDITED_S049_ADMIN)
            allow_book = (row["source"] == "crates/web/src/auth/book_shares.rs"
                          and key in AUDITED_S049_BOOK_ADMIN)
            allow_appeal = (row["source"] == "crates/web/src/auth/book_shares.rs"
                            and key in AUDITED_S049_COMMENT_APPEALS)
            allow_paid = (row["source"] == "crates/web/src/auth/book_shares.rs"
                          and key in AUDITED_S049_PAID_COMMENT_ADMIN)
            allow_free = (row["source"] == "crates/web/src/auth/book_shares.rs"
                          and key in AUDITED_S049_FREE_COMMENT_ADMIN)
            allow_paid_appeal = (row["source"] == "crates/web/src/auth/book_shares.rs"
                                 and key in AUDITED_S049_PAID_COMMENT_APPEALS)
            allow_audience = (
                row["source"] == "crates/web/src/auth/audience_http.rs"
                and key in {
                    ("GET", "/odmen/audience", "page", "administrator"),
                    ("GET", "/odmen/audience/books", "books::page", "administrator"),
                    ("GET", "/odmen/audience/commerce", "commerce::page", "administrator"),
                    ("GET", "/odmen/audience/groups", "groups::page", "administrator"),
                    ("GET", "/odmen/audience/returns", "returns::page", "administrator"),
                    ("GET", "/odmen/audience/visits", "visits::page", "administrator"),
                    ("GET", "/odmen/audience/funnel", "funnel::page", "administrator"),
                    ("GET", "/odmen/audience/reading", "canonical::page", "administrator"),
                    ("GET", "/odmen/audience/signals", "signals::page", "administrator"),
                    ("GET", "/odmen/audience/pages", "public_pages::page", "administrator"),
                    ("GET", "/odmen/audience/seo", "seo::page", "administrator"),
                    ("POST", "/odmen/audience/seo/refresh", "seo::refresh", "administrator"),
                }
            )
            # RET-R03 is the exact administrator-only sitewide read.
            # Live role proof is independently enforced by check_ril_governance.py.
            # Only the two reviewed, fixed-provider S3 connection routes.
            allow_s3_connection = (
                row["source"] == "crates/web/src/auth/admin_s3.rs"
                and key in {
                    ("GET", "/odmen/storage/s3", "page", "admin_s3_connection"),
                    ("POST", "/odmen/storage/s3", "save", "admin_s3_connection"),
                }
            )
            allow_admin_sessions = (
                row["source"] == "crates/web/src/auth/admin_entry/sessions.rs"
                and key in {
                    ("GET", "/odmen/security/sessions", "page", "admin_session_management"),
                    ("POST", "/odmen/security/sessions", "revoke", "admin_session_management"),
                }
            )
            allow_book_creation = (
                row["source"] == "crates/web/src/auth/admin_entry/users.rs"
                and key in {
                    ("GET", "/odmen/users", "page", "admin_book_creation"),
                    ("POST", "/odmen/users", "save", "admin_book_creation"),
                }
            )
            # Exact system-mail controls with separately checked role/CSRF
            # and service-to-service HMAC; no general internal prefix exception.
            allow_system_mail = (
                row["source"] == "crates/web/src/auth/admin_mail_cost/mod.rs"
                and key in {
                    ("GET", "/odmen/system-mail", "page", "admin_system_mail"),
                    ("POST", "/odmen/system-mail", "save", "admin_system_mail"),
                    ("POST", "/odmen/system-mail/stop", "stop", "admin_system_mail"),
                    ("POST", "/odmen/system-mail/reconcile", "reconcile", "admin_system_mail"),
                    ("POST", "/odmen/system-mail/profile", "save_profile", "admin_system_mail"),
                    ("POST", "/odmen/system-mail/probe", "probe_profile", "admin_system_mail"),
                    ("POST", "/odmen/system-mail/activation/review", "activation::review", "admin_system_mail"),
                    ("POST", "/odmen/system-mail/activation/confirm", "activation::confirm", "admin_system_mail"),
                }
            )
            allow_postbox_relay = (
                row["source"] == "crates/web/src/auth/postbox_feedback.rs"
                and key == ("POST", "/internal/mail/postbox-feedback", "receive", "postbox_relay")
            )
            # Only the exact private Panda routes may exist off the public listener.
            # Bearer, scope and transaction proof is independently checked in RIL-08.
            allow_private_panda = (
                panda_private and row["source"] == private_panda_source and key in panda_bindings
            )
            # SEC-TRAFFIC: reviewed exact, read-only operator aggregates.
            allow_admin_traffic = (
                row["source"] == "crates/web/src/auth/admin_traffic.rs"
                and key == ("GET", "/odmen/security/traffic", "page", "admin_traffic_readonly")
            )
            # Exact default-off test web page, never a service/private route.
            allow_panda_admin_test = (
                row["source"] == "crates/web/src/auth/admin_panda_test.rs"
                and key in {
                    ("GET", "/odmen/telegram/admin-test", "page", "admin_panda_test"),
                    ("POST", "/odmen/telegram/admin-test", "submit", "admin_panda_test"),
                }
            )
            allow_continuation_admin = (
                row["source"] == "crates/web/src/auth.rs"
                and key == ("GET", "/odmen/audience/continuations",
                            "continuation_stats::administrator", "administrator")
            )
            allow_free_appeal = (row["source"] == "crates/web/src/auth/book_shares.rs"
                                 and key in AUDITED_S049_FREE_COMMENT_APPEALS)
            if not (allow_odmen or allow_mail or allow_support or allow_refund or allow_payout or allow_s049 or allow_book
                    or allow_appeal or allow_paid or allow_paid_appeal or allow_free
                    or allow_audience or allow_free_appeal or allow_g09 or allow_surprise or allow_observations or allow_editorial
                    or allow_ratio_admin or allow_rec_admin_page or allow_continuation_admin or allow_s3_connection or allow_admin_sessions
                    or allow_system_mail or allow_postbox_relay or allow_admin_traffic or allow_book_creation
                    or allow_private_panda or allow_panda_admin_test):
                problems.append(f"internal/admin route is not denied: {row['method']} {template}")
        if template == "/api/v1/chapters/{id}/read" and policy != "deny":
            problems.append("unconnected reader API must remain disabled")
    return problems


def _nginx_servers(config: str) -> list[str]:
    # The nginx -T output may contain other vhosts. Parse only server blocks,
    # respecting nested location braces; never report full configuration.
    config = "\n".join(
        line.split("#", 1)[0] for line in config.splitlines()
    )
    servers = []
    for found in re.finditer(r"(?m)^\s*server\s*\{", config):
        start = found.end()
        depth = 1
        quoted = False
        escaped = False
        i = start
        while i < len(config) and depth:
            ch = config[i]
            i += 1
            if quoted:
                if escaped:
                    escaped = False
                elif ch == "\\":
                    escaped = True
                elif ch in ("'", '"'):
                    quoted = False
            elif ch in ("'", '"'):
                quoted = True
            elif ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
        if depth == 0:
            servers.append(config[start:i - 1])
    return servers


def check_nginx(config: str, host: str = EXPECTED_HOST) -> list[str]:
    findings: list[str] = []
    servers = []
    for source in _nginx_servers(config):
        matches = re.findall(r"\bserver_name\s+([^;]+);", source)
        names = set(" ".join(matches).split())
        if host in names:
            servers.append(source)
    if not servers:
        return ["no Nginx server_name matching audited host"]
    https = [
        s for s in servers if re.search(
            r"\blisten\s+(?:\[[^]]+\]:)?443\b[^;]*\bssl\b", s
        )
    ]
    if not https:
        findings.append("audited host has no explicit HTTPS ssl listener")
    for index, source in enumerate(https):
        label = f"HTTPS server #{index + 1}"
        passes = re.findall(r"\bproxy_pass\s+([^;]+);", source)
        if not passes:
            findings.append(f"{label}: no trusted TOR upstream configured")
        if EXPECTED_UPSTREAM not in passes:
            findings.append(f"{label}: expected loopback TOR upstream missing")
        if any(endpoint != EXPECTED_UPSTREAM for endpoint in passes):
            findings.append(f"{label}: unreviewed proxy_pass destination")
        if re.search(r"\bautoindex\s+on\s*;", source):
            findings.append(f"{label}: directory listing enabled")
        if re.search(r"\bstub_status\s+on\s*;", source):
            findings.append(f"{label}: raw Nginx status exposed on public host")
        if re.search(r"\b(?:root|alias)\s+/(?:etc|proc|run|root)(?:/|;)", source):
            findings.append(f"{label}: sensitive system filesystem publication")
    for source in servers:
        if re.search(r"\blisten\s+(?:\[[^]]+\]:)?80\b", source):
            if re.search(r"\bproxy_pass\s+", source):
                findings.append("HTTP port 80 proxies authenticated requests without HTTPS")
    return findings


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, fp, code, message, headers, newurl):
        return None


def probe(origin: str) -> tuple[dict[str, int], list[str]]:
    if origin != f"https://{EXPECTED_HOST}":
        return {}, ["public origin must equal the approved TOR HTTPS host"]
    opener = urllib.request.build_opener(_NoRedirect(), urllib.request.HTTPSHandler(
        context=ssl.create_default_context()
    ))
    checks = [("/", {200}), *PRIVATE_PROBES]
    statuses: dict[str, int] = {}
    errors = []
    for path, allowed in checks:
        request = urllib.request.Request(
            origin + path, headers={"User-Agent": "TOR-RIL09-readonly-audit/1"}
        )
        try:
            with opener.open(request, timeout=8) as response:
                status = response.status
        except urllib.error.HTTPError as exc:
            status = exc.code
        except (urllib.error.URLError, TimeoutError, OSError):
            errors.append(f"{path}: cannot verify public HTTPS response")
            continue
        statuses[path] = status
        if status not in allowed:
            errors.append(f"{path}: unsafe/unexpected anonymous response {status}")
    return statuses, errors


def run(root: Path, config: str | None = None, origin: str | None = None) -> tuple[dict, list[str]]:
    report = fingerprint(root)
    errors = check_repository(root)
    if config is not None:
        errors.extend(check_nginx(config))
        report["nginx_config_reviewed"] = True
    else:
        report["nginx_config_reviewed"] = False
    if origin:
        statuses, findings = probe(origin)
        report["anonymous_statuses"] = statuses
        errors.extend(findings)
    report["public_origin_reviewed"] = bool(origin)
    report["findings_count"] = len(errors)
    return report, errors


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--nginx-dump", type=Path, help="restricted copy of nginx -T from VPS")
    cli.add_argument("--origin", help="read-only anonymous HTTPS probes")
    args = cli.parse_args()
    try:
        content = args.nginx_dump.read_text(encoding="utf-8") if args.nginx_dump else None
        report, issues = run(ROOT, content, args.origin)
    except (OSError, ValueError) as exc:
        print("FAIL:", str(exc), file=sys.stderr)
        raise SystemExit(1)
    # Never print the raw Nginx dump, session headers or response bodies.
    print(json.dumps(report, ensure_ascii=True, sort_keys=True))
    for issue in issues:
        print("FAIL:", issue, file=sys.stderr)
    if issues:
        raise SystemExit(1)
