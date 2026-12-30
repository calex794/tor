"""EDGE-02: mutation checks for ordered dispatch, trusted ingress and local readiness."""
import json
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from edge_governance import HTTP, PROXY, FALLBACK, LOCAL, candidate, snapshot, taxonomy, topology
sys.path.insert(0, str(ROOT / "tests/deploy"))
from edge_runtime import isolated_listeners, verify_delivery

ROUTE = 'RouteRegistration::new("/books/{id}", "GET", "/books/", Prefix, Page, Reading, Read)'
WRITE = 'RouteRegistration::new("/login", "POST", "/login/", Exact, Page, Auth, Write)'
READ_MATCH = '(Some("/books/{id}"), "GET") => Some(0),'
WRITE_MATCH = '(Some("/login"), "POST") => Some(1),'
PROXY_ROOT = 'location / {'
READINESS = 'location = /readyz {'
CONTROL = 'allow 127.0.0.1;\n        deny all;'


class Dispatch(unittest.TestCase):
    def test_candidate_tracks_real_bindings_and_families(self):
        report = snapshot(candidate())
        self.assertEqual(report["findings"], [])
        self.assertEqual((report["pairs"], report["bindings"], report["admitted"]), (510, 513, 506))
        self.assertEqual(sum(report["costs"].values()), 510)
        self.assertEqual(report["families"], 66)  # Includes the public /teams/ family.
        self.assertNotIn("/books/", json.dumps(report))
        self.assertNotIn("ssl_certificate", json.dumps(report))

    def test_registry_order_changes_fingerprint_input(self):
        a = taxonomy(ROUTE + WRITE, READ_MATCH + WRITE_MATCH)
        b = taxonomy(WRITE + ROUTE, READ_MATCH.replace("(0)", "(1)") + WRITE_MATCH.replace("(1)", "(0)"))
        self.assertEqual(a, list(reversed(b)))
        self.assertNotEqual(a, b)

    def test_a_swapped_index_cannot_hide_behind_pair_set_equality(self):
        with self.assertRaises(ValueError):
            taxonomy(WRITE + ROUTE, READ_MATCH + WRITE_MATCH)

    def test_taxonomy_negative_cases(self):
        for registry, dispatch in [
            ("", ""), (ROUTE, ""), (ROUTE, WRITE_MATCH),
            (ROUTE + ROUTE, READ_MATCH + READ_MATCH.replace("(0)", "(1)")),
            (ROUTE, READ_MATCH.replace("(0)", "(8)")),
            (ROUTE, READ_MATCH.replace("GET", "POST")),
            (ROUTE.replace("/books/\"", "/books/{id}/\""), READ_MATCH),
            (ROUTE.replace('"/books/"', '"/?id=private"'), READ_MATCH),
            (ROUTE.replace('"/books/"', '""'), READ_MATCH),
            (WRITE.replace(", Write)", ", Free)"), WRITE_MATCH.replace("(1)", "(0)")),
            (ROUTE.replace(", Prefix", ""), READ_MATCH),
        ]:
            with self.subTest(case=registry), self.assertRaises(ValueError):
                taxonomy(registry, dispatch)

    def test_missing_explicit_file_cannot_fall_back_to_candidate(self):
        run = subprocess.run([sys.executable, str(ROOT / "tools/edge_governance.py"),
                              "--vhost", "/nonexistent/fixture/private"], capture_output=True)
        self.assertNotEqual(run.returncode, 0)
        self.assertEqual(json.loads(run.stdout)["result"], "BLOCK")
        self.assertNotIn(b"private", run.stdout + run.stderr)


class TrustedSite(unittest.TestCase):
    def test_denial_requires_no_selected_peer_no_status_and_no_time(self):
        ok = {"allowed": "1", "status": "200", "upstream_status": "200", "upstream_ms": 5}
        denied = {"allowed": "0", "status": "404", "upstream_status": "", "upstream_ms": None}
        for marker in ("", "-"):
            verify_delivery([ok, dict(denied, upstream_status=marker)], ["rust", "local"], 1, 1)
        for peer, changes in (("rust", {}), ("unexpected", {}), ("local", {"upstream_ms": 0}),
                              ("local", {"upstream_status": "404"}), ("local", {"allowed": "1"}),
                              ("local", {"status": "200"})):
            with self.assertRaises(AssertionError):
                verify_delivery([ok, {**denied, **changes}], ["rust", peer], 1, 1)

    def test_isolated_listeners_remap_bare_and_qualified_ports(self):
        site = isolated_listeners(candidate(), 23080, 23443)
        self.assertIn("listen 127.0.0.1:23080;", site)
        self.assertIn("listen 127.0.0.1:23080 default_server;", site)
        self.assertEqual(site.count("listen 127.0.0.1:23443 ssl"), 2)
        self.assertNotRegex(site, r"listen 127[.]0[.]0[.]1:(80|443)\b")
        for invalid in ("listen 0.0.0.0:80;", "listen 127.0.0.1:81;", "listen 80;"):
            with self.assertRaises(ValueError):
                isolated_listeners(candidate().replace("listen 127.0.0.1:80;", invalid), 23080, 23443)
        with self.assertRaises(ValueError):
            isolated_listeners(candidate(), 23443, 23443)

    def test_only_the_expected_direct_peer_proxy_is_accepted(self):
        self.assertFalse(topology(candidate()))

    def test_shadow_location_and_proxy_mutations_block_review(self):
        for injected in (
            "location = /catalog { return 403; }",
            "location ^~ /books/ { return 403; }",
            "location ~ ^/reader/ { return 403; }",
            "location ~* ^/books/ { alias /tmp/; }",
            "location /assets/ { try_files $uri @app; }",
            "location @app { proxy_pass " + LOCAL + "; }",
            "location /internal/ { proxy_pass " + LOCAL + "; }",
            "location = /internal/mail/postbox-feedback { proxy_pass " + LOCAL + "; }",
            "location = /unknown { root /tmp; }",
            "location = /metrics { return 200; }",
            "location / { return 200; }",
            "include /tmp/extra.conf;",
            "error_page 404 = @app;",
            "rewrite ^ /catalog last;",
            "proxy_pass " + LOCAL + ";",
        ):
            with self.subTest(injected=injected):
                self.assertTrue(topology(candidate().replace(PROXY_ROOT, injected + "\n" + PROXY_ROOT)))

    def test_private_status_and_readiness_stay_distinct(self):
        for old, replacement in (
            (READINESS, "location /readyz {"),
            (READINESS, "location = /other {"),
            (CONTROL, "deny all;"),
            (CONTROL, "allow all;"),
            (CONTROL, "allow 127.0.0.1;"),
            (CONTROL, "deny all; allow 127.0.0.1;"),
            (CONTROL, "satisfy any; " + CONTROL),
            ("location = /metrics { return 404;", "location = /metrics { return 200;"),
            ("location = /internal/metrics { return 404;", "location = /internal/metrics { proxy_pass " + LOCAL + ";"),
        ):
            self.assertIn(old, candidate())
            with self.subTest(replacement=replacement):
                self.assertTrue(topology(candidate().replace(old, replacement, 1)))

    def test_inheritance_proxy_and_limit_drift(self):
        for old, replacement in (
            ("include " + HTTP + ";", ""),
            (PROXY, "/tmp/proxy.conf"), (FALLBACK, "/tmp/fallback.conf"),
            (PROXY_ROOT, PROXY_ROOT + " include " + PROXY + ";"),
            (PROXY_ROOT, PROXY_ROOT + " limit_req_dry_run off;"),
            (PROXY_ROOT, PROXY_ROOT + " if ($arg_a) { return 302 /; }"),
            (PROXY_ROOT, PROXY_ROOT + " location /assets/ { return 403; }"),
            (PROXY_ROOT, PROXY_ROOT + " proxy_pass " + LOCAL + ";"),
            (PROXY_ROOT, PROXY_ROOT + " proxy_set_header x-real-ip $http_x_real_ip;"),
            (LOCAL, "http://127.0.0.1:3100"), (LOCAL, LOCAL + "/"),
            ("X-Forwarded-For $remote_addr", "X-Forwarded-For $proxy_add_x_forwarded_for"),
            ("X-Real-IP $remote_addr", "X-Real-IP $http_x_real_ip"),
            ("X-Forwarded-Proto https", "X-Forwarded-Proto $http_x_forwarded_proto"),
            ('Forwarded ""', 'Forwarded $http_forwarded'),
            ("server_name pandaolate.ru;", "server_name pandaolate.ru other.invalid;"),
            ("listen 127.0.0.1:443 ssl;", "listen 127.0.0.1:443;"),
            ("return 308 https://pandaolate.ru$request_uri;", "proxy_pass " + LOCAL + ";"),
        ):
            self.assertIn(old, candidate())
            with self.subTest(old=old):
                self.assertTrue(topology(candidate().replace(old, replacement)))


if __name__ == "__main__":
    unittest.main()
