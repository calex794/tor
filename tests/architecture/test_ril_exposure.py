"""RIL-09 safety fixtures: fingerprint, backend binding and Nginx exposure."""
from __future__ import annotations

import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from check_ril_exposure import (  # noqa: E402
    check_nginx, check_repository, fingerprint, probe, run,
)

GOOD_NGINX = """
server {
    listen 80;
    server_name pandaolate.ru;
    return 301 https://pandaolate.ru$request_uri;
}
server {
    listen 443 ssl;
    server_name pandaolate.ru;
    ssl_certificate /etc/ssl/certs/example.pem;
    location / { proxy_pass http://127.0.0.1:3000; }
}
server {
    listen 443 ssl;
    server_name other.example;
    location / { proxy_pass http://127.0.0.1:4444; }
}
"""


class RilExposureTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        for rel in (
            "docs/contracts/ril-route-guards-v1.json",
            "ops/tor-web.service.example",
            "crates/web/src/main.rs",
            "crates/web/src/lib.rs",
            "crates/web/src/panda_inbox_http.rs",
            "crates/web/src/flow_runtime/panda.rs",
        ):
            source = ROOT / rel
            target = self.root / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, target)

    def mutate(self, path: str, original: str, replacement: str):
        target = self.root / path
        data = target.read_text(encoding="utf-8")
        self.assertIn(original, data)
        target.write_text(data.replace(original, replacement, 1), encoding="utf-8")

    def test_current_contract_is_loopback_and_off_by_default(self):
        self.assertEqual(check_repository(self.root), [])
        report = fingerprint(self.root)
        self.assertEqual(report["route_bindings"], 528)  # Three extra bindings share existing route pairs.
        self.assertEqual(report["route_pairs"], 525)
        self.assertEqual(len(report["sha256"]), 64)
        audit, issues = run(self.root)
        self.assertEqual(issues, [])
        self.assertFalse(audit["nginx_config_reviewed"])
        self.assertFalse(audit["public_origin_reviewed"])

    def test_panda_admin_web_exception_is_exact(self):
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        original = json.loads(path.read_text(encoding="utf-8"))
        for field, value in (("policy", "public"), ("template", "/odmen/telegram/export"),
                             ("handler", "export"), ("source", "crates/web/src/auth.rs")):
            with self.subTest(field=field):
                data = json.loads(json.dumps(original))
                for row in data["routes"]:
                    if row["policy"] == "admin_panda_test":
                        row[field] = value
                path.write_text(json.dumps(data), encoding="utf-8")
                self.assertTrue(any("internal/admin route is not denied" in issue
                                    for issue in check_repository(self.root)))

    def test_panda_private_listener_cannot_be_replaced_with_tcp(self):
        self.mutate("crates/web/src/flow_runtime/panda.rs",
                    "UnixListener::bind(&path)", "TcpListener::bind(&path)")
        self.assertTrue(any("Panda inbox must remain isolated" in issue
                            for issue in check_repository(self.root)))

    def test_panda_private_router_cannot_be_mounted_on_public_site(self):
        file = self.root / "crates/web/src/lib.rs"
        file.write_text("fn unsafe_mount() { private_router(service); }\n"
                        + file.read_text(encoding="utf-8"), encoding="utf-8")
        self.assertTrue(any("Panda inbox must remain isolated" in issue
                            for issue in check_repository(self.root)))

    def test_home_policy_exposure_exceptions_are_exact(self):
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        original = json.loads(path.read_text(encoding="utf-8"))
        routes = [row for row in original["routes"]
                  if row["template"] == "/odmen/promotion/home"]
        self.assertEqual(len(routes), 2)
        self.assertEqual(check_repository(self.root), [])
        for row in routes:
            for field, value in (
                ("template", row["template"] + "/extra"),
                ("policy", "public"),
                ("policy", "session"),
                ("method", "DELETE"),
                ("handler", "other_handler"),
                ("source", "crates/web/src/auth.rs"),
            ):
                with self.subTest(method=row["method"], field=field, value=value):
                    data = json.loads(json.dumps(original))
                    changed = next(item for item in data["routes"] if item == row)
                    changed[field] = value
                    path.write_text(json.dumps(data), encoding="utf-8")
                    self.assertTrue(any("internal/admin route is not denied" in issue
                                        for issue in check_repository(self.root)))

    def test_system_mail_exposure_exceptions_are_exact(self):
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        original = json.loads(path.read_text(encoding="utf-8"))
        routes = [row for row in original["routes"]
                  if row["policy"] in {"admin_system_mail", "postbox_relay"}]
        self.assertEqual(len(routes), 9)
        for row in routes:
            for field, value in (
                ("template", row["template"] + "/extra"),
                ("policy", "public"),
                ("handler", "other_handler"),
            ):
                with self.subTest(route=row["template"], method=row["method"], field=field):
                    data = json.loads(json.dumps(original))
                    changed = next(item for item in data["routes"] if item == row)
                    changed[field] = value
                    path.write_text(json.dumps(data), encoding="utf-8")
                    self.assertTrue(any("internal/admin route is not denied" in issue
                                        for issue in check_repository(self.root)))

    def test_traffic_admin_exception_is_exact_and_not_downgradable(self):
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        baseline = json.loads(path.read_text(encoding="utf-8"))
        for field, replacement in (
            ("template", "/odmen/security/traffic/export"),
            ("policy", "session"),
            ("method", "POST"),
            ("handler", "export"),
        ):
            with self.subTest(field=field):
                payload = json.loads(json.dumps(baseline))
                row = next(row for row in payload["routes"]
                           if row["template"] == "/odmen/security/traffic")
                row[field] = replacement
                path.write_text(json.dumps(payload), encoding="utf-8")
                self.assertTrue(any("internal/admin route is not denied" in issue
                                    for issue in check_repository(self.root)))

    def test_continuation_admin_exception_is_exact_and_not_downgradable(self):
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        baseline = json.loads(path.read_text(encoding="utf-8"))
        for field, replacement in (
            ("template", "/odmen/audience/continuations/export"),
            ("policy", "session"),
        ):
            with self.subTest(field=field):
                payload = json.loads(json.dumps(baseline))
                row = next(row for row in payload["routes"]
                           if row["template"] == "/odmen/audience/continuations")
                row[field] = replacement
                path.write_text(json.dumps(payload), encoding="utf-8")
                self.assertTrue(any("internal/admin route is not denied" in issue
                                    for issue in check_repository(self.root)))

    def test_fingerprint_is_canonical_across_policy_record_order(self):
        before = fingerprint(self.root)["sha256"]
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        data = json.loads(path.read_text(encoding="utf-8"))
        data["routes"].reverse()
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assertEqual(before, fingerprint(self.root)["sha256"])

    def test_audience_exception_cannot_extend_or_downgrade(self):
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        original = path.read_text(encoding="utf-8")
        for route in ("/odmen/audience", "/odmen/audience/books", "/odmen/audience/groups",
                      "/odmen/audience/returns", "/odmen/audience/visits", "/odmen/audience/funnel",
                      "/odmen/audience/commerce"):
            for field, value in (("template", route + "/export"), ("policy", "session")):
                with self.subTest(route=route, field=field):
                    data = json.loads(original)
                    row = next(row for row in data["routes"] if row["template"] == route)
                    row[field] = value
                    path.write_text(json.dumps(data), encoding="utf-8")
                    self.assertTrue(any("internal/admin route is not denied" in x
                                        for x in check_repository(self.root)))

    def test_change_in_handler_or_security_changes_fingerprint(self):
        before = fingerprint(self.root)["sha256"]
        self.mutate(
            "docs/contracts/ril-route-guards-v1.json",
            '"policy": "owner"', '"policy": "session"',
        )
        self.assertNotEqual(before, fingerprint(self.root)["sha256"])

    def test_public_listener_breaks_deployment_safety(self):
        self.mutate(
            "ops/tor-web.service.example",
            "Environment=TOR_LISTEN_ADDR=127.0.0.1:3000",
            "Environment=TOR_LISTEN_ADDR=0.0.0.0:3000",
        )
        self.assertTrue(any("loopback" in x for x in check_repository(self.root)))

    def test_implicit_personal_analysis_is_rejected(self):
        self.mutate(
            "ops/tor-web.service.example",
            "Environment=TOR_AUTH_ENABLED=1",
            "Environment=TOR_AUTH_ENABLED=1\nEnvironment=TOR_RIL_SINGLE_INSTANCE=1",
        )
        self.assertTrue(any("personal path analysis" in x for x in check_repository(self.root)))

    def test_admin_endpoint_is_not_public(self):
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        data = json.loads(path.read_text(encoding="utf-8"))
        data["routes"].append({
            "method": "GET", "template": "/odmen/users", "handler": "users",
            "source": "crates/web/src/lib.rs", "policy": "public",
        })
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assertTrue(any("internal/admin" in x for x in check_repository(self.root)))

    def test_exact_admin_mail_exception_cannot_be_extended(self):
        self.assertEqual(check_repository(self.root), [])
        target = self.root / "docs/contracts/ril-route-guards-v1.json"
        rows = json.loads(target.read_text())
        rows["routes"].append({
            "method": "GET", "template": "/odmen/mail/export",
            "source": "crates/web/src/auth.rs",
            "handler": "admin_mail::index", "policy": "admin_mail",
        })
        target.write_text(json.dumps(rows))
        self.assertTrue(any("internal/admin" in issue for issue in check_repository(self.root)))

    def test_refund_rejection_exception_is_exact(self):
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        original = json.loads(path.read_text(encoding="utf-8"))
        for field, value in (("policy", "session"), ("method", "GET"),
                             ("template", "/odmen/finance/refunds/reject/extra")):
            with self.subTest(field=field):
                payload = json.loads(json.dumps(original))
                row = next(row for row in payload["routes"]
                           if row["template"] == "/odmen/finance/refunds/reject")
                row[field] = value
                path.write_text(json.dumps(payload), encoding="utf-8")
                self.assertTrue(any("internal/admin route is not denied" in issue
                                    for issue in check_repository(self.root)))

    def test_exact_refund_admin_exception_cannot_be_extended(self):
        self.assertEqual(check_repository(self.root), [])
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        data = json.loads(path.read_text(encoding="utf-8"))
        data["routes"].append({
            "method": "GET", "template": "/odmen/finance/refunds/export",
            "source": "crates/web/src/auth/admin_refund_review.rs",
            "handler": "page", "policy": "admin_refund",
        })
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assertTrue(any("internal/admin" in issue for issue in check_repository(self.root)))

    def test_s049_admin_report_exception_cannot_extend_or_downgrade(self):
        self.assertEqual(check_repository(self.root), [])
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        data = json.loads(path.read_text(encoding="utf-8"))
        data["routes"].append({
            "method": "GET", "template": "/odmen/recommendation-reports/export",
            "source": "crates/web/src/auth/book_shares.rs",
            "handler": "admin_reports::queue", "policy": "admin_share_reports",
        })
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assertTrue(any("internal/admin" in issue for issue in check_repository(self.root)))

    def test_s049_free_comment_appeals_cannot_enable_export(self):
        self.assertEqual(check_repository(self.root), [])
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        doc = json.loads(path.read_text(encoding="utf-8"))
        doc["routes"].append({
            "method": "GET", "template": "/odmen/free-comment-appeals/export",
            "source": "crates/web/src/auth/book_shares.rs",
            "handler": "free_comment_appeals::queue",
            "policy": "admin_free_comment_appeals",
        })
        path.write_text(json.dumps(doc), encoding="utf-8")
        self.assertTrue(any("internal/admin" in issue for issue in check_repository(self.root)))

    def test_s049_free_comment_review_does_not_enable_admin_export(self):
        self.assertEqual(check_repository(self.root), [])
        target = self.root / "docs/contracts/ril-route-guards-v1.json"
        doc = json.loads(target.read_text(encoding="utf-8"))
        doc["routes"].append({
            "method": "GET",
            "template": "/odmen/free-comment-reports/export",
            "source": "crates/web/src/auth/book_shares.rs",
            "handler": "free_comment_reviews::queue",
            "policy": "admin_free_comment_reports",
        })
        target.write_text(json.dumps(doc), encoding="utf-8")
        self.assertTrue(any("internal/admin" in issue for issue in check_repository(self.root)))


    def test_s049_paid_appeal_review_does_not_expose_export_route(self):
        self.assertEqual(check_repository(self.root), [])
        path = self.root / "docs/contracts/ril-route-guards-v1.json"
        data = json.loads(path.read_text(encoding="utf-8"))
        data["routes"].append({
            "method": "GET", "template": "/odmen/paid-comment-appeals/export",
            "source": "crates/web/src/auth/book_shares.rs",
            "handler": "paid_comment_appeals::queue",
            "policy": "admin_paid_comment_appeals",
        })
        path.write_text(json.dumps(data), encoding="utf-8")
        self.assertTrue(any("internal/admin" in issue for issue in check_repository(self.root)))


    def test_s049_paid_comment_admin_routes_cannot_broaden_to_export(self):
        self.assertEqual(check_repository(self.root), [])
        target = self.root / "docs/contracts/ril-route-guards-v1.json"
        data = json.loads(target.read_text(encoding="utf-8"))
        data["routes"].append({
            "method": "GET",
            "template": "/odmen/paid-comment-reports/export",
            "source": "crates/web/src/auth/book_shares.rs",
            "handler": "paid_comment_reviews::queue",
            "policy": "admin_paid_comment_reports",
        })
        target.write_text(json.dumps(data), encoding="utf-8")
        self.assertTrue(any("internal/admin" in issue for issue in check_repository(self.root)))

    def test_s049_book_admin_exception_is_exact_not_a_prefix_grant(self):
        self.assertEqual(check_repository(self.root), [])
        target = self.root / "docs/contracts/ril-route-guards-v1.json"
        data = json.loads(target.read_text(encoding="utf-8"))
        data["routes"].append({
            "method": "GET",
            "template": "/odmen/book-reports/export",
            "source": "crates/web/src/auth/book_shares.rs",
            "handler": "content_reports::queue",
            "policy": "admin_book_reports",
        })
        target.write_text(json.dumps(data), encoding="utf-8")
        self.assertTrue(any("internal/admin" in issue for issue in check_repository(self.root)))

    def test_expected_https_nginx_server_is_safe(self):
        self.assertEqual(check_nginx(GOOD_NGINX), [])
        audit, issues = run(self.root, GOOD_NGINX)
        self.assertEqual(issues, [])
        self.assertTrue(audit["nginx_config_reviewed"])
        self.assertFalse(audit["public_origin_reviewed"])
        self.assertNotIn("proxy_pass", json.dumps(audit))

    def test_no_matching_hostname_fails_closed(self):
        self.assertTrue(any("server_name" in x for x in check_nginx(
            GOOD_NGINX.replace("pandaolate.ru", "other.invalid")
        )))

    def test_proxying_plain_http_does_not_pass(self):
        config = GOOD_NGINX.replace(
            "return 301 https://pandaolate.ru$request_uri;",
            "location / { proxy_pass http://127.0.0.1:3000; }",
        )
        self.assertTrue(any("port 80" in x for x in check_nginx(config)))

    def test_upstream_must_remain_loopback(self):
        config = GOOD_NGINX.replace(
            "proxy_pass http://127.0.0.1:3000;",
            "proxy_pass http://203.0.113.1:3000;",
        )
        self.assertTrue(any("loopback" in x for x in check_nginx(config)))

    def test_public_status_directory_listing_and_filesystem_leaks_fail(self):
        for mutation, expected in [
            ("stub_status on;", "status exposed"),
            ("autoindex on;", "directory listing"),
            ("alias /etc/;", "system filesystem"),
        ]:
            with self.subTest(mutation=mutation):
                config = GOOD_NGINX.replace(
                    "location / { proxy_pass http://127.0.0.1:3000; }",
                    "location / { proxy_pass http://127.0.0.1:3000;"
                    + mutation + " }",
                )
                self.assertTrue(any(expected in x for x in check_nginx(config)))

    def test_wrong_origin_is_rejected_without_network_access(self):
        statuses, issues = probe("https://other.example")
        self.assertEqual(statuses, {})
        self.assertTrue(any("approved TOR HTTPS" in x for x in issues))


if __name__ == "__main__":
    unittest.main()
