"""EDGE-01/02: fail closed on route drift and unreviewed shapes."""
from pathlib import Path
import re
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from generate_edge_routes import (
    BLOCKED, GENERATED, public_pairs, path_pattern, render_http, route_pairs,
)


def expressions(text):
    route_map = text.split('map "$request_method:$uri" $tor_edge_route_allowed {', 1)[1]
    route_map = route_map.split("\n}", 1)[0]
    return [re.compile(line.strip()[1:-3]) for line in route_map.splitlines()
            if line.strip().startswith("~^")]


class EdgeRouteContract(unittest.TestCase):
    def test_committed_nginx_map_matches_reviewed_registry(self):
        pairs = route_pairs()
        expected = render_http(pairs)
        self.assertEqual((ROOT / GENERATED).read_text(encoding="utf-8"), expected)
        patterns = expressions(expected)
        for method, path in public_pairs(pairs):
            sample = ("/" + "a" * 32 + ".txt" if path == "/{indexnow_keyfile}"
                      else re.sub(r"\{[a-z_][a-z0-9_]*\}", "42", path))
            self.assertTrue(any(p.fullmatch(f"{method}:{sample}") for p in patterns),
                            (method, path))
            if method == "GET":
                self.assertTrue(any(p.fullmatch(f"HEAD:{sample}") for p in patterns),
                                ("HEAD", path))
        for method, path in BLOCKED:
            sample = path.replace("{*trap_name}", "probe")
            self.assertFalse(any(p.fullmatch(f"{method}:{sample}") for p in patterns))

    def test_panda_routes_are_never_public(self):
        pairs = route_pairs()
        patterns = expressions(render_http(pairs))
        for route in ("/internal/panda/v1/inbox/claim", "/internal/panda/v1/inbox/commit",
                      "/internal/panda/v1/delivery/claim", "/internal/panda/v1/delivery/begin",
                      "/internal/panda/v1/delivery/record"):
            self.assertIn(("POST", route), pairs)
            self.assertNotIn(("POST", route), public_pairs(pairs))
            for method in ("GET", "HEAD", "POST"):
                self.assertFalse(any(p.fullmatch(f"{method}:{route}") for p in patterns))
        with self.assertRaises(ValueError):
            public_pairs({("POST", "/internal/panda/v1/inbox/new")})

    def test_indexnow_root_proof_shape_is_narrow(self):
        patterns = expressions(render_http({("GET", "/{indexnow_keyfile}")}))
        good = "/" + "a" * 32 + ".txt"
        for method in ("GET", "HEAD"):
            self.assertTrue(any(p.fullmatch(f"{method}:{good}") for p in patterns))
        for target in ("POST:" + good, "GET:/arbitrary.txt", "GET:/unknown",
                       "GET:/" + "a" * 31 + ".txt",
                       "GET:/" + "A" * 32 + ".txt", "GET:" + good + "/extra"):
            self.assertFalse(any(p.fullmatch(target) for p in patterns))
        with self.assertRaises(ValueError):
            public_pairs({("POST", "/{indexnow_keyfile}")})

    def test_social_preview_asset_is_read_only_and_exact(self):
        patterns = expressions(render_http(route_pairs()))
        for method in ("GET", "HEAD"):
            self.assertTrue(any(p.fullmatch(f"{method}:/assets/brand/social-preview.png")
                                for p in patterns))
        for request in ("POST:/assets/brand/social-preview.png",
                        "GET:/assets/brand/social-preview.png/extra",
                        "GET:/assets/brand/social-preview-unknown.png"):
            self.assertFalse(any(p.fullmatch(request) for p in patterns))

    def test_exact_case_method_and_segment_boundaries(self):
        patterns = expressions(render_http({("GET", "/catalog"),
                                            ("POST", "/books/{id}/save")}))
        for accepted in ("GET:/catalog", "HEAD:/catalog", "POST:/books/42/save"):
            self.assertTrue(any(p.fullmatch(accepted) for p in patterns))
        for denied in ("POST:/catalog", "GET:/Catalog", "GET:/catalog/",
                       "GET:/catalog/unknown", "GET:/books/42/save",
                       "POST:/books/42/extra/save", "POST:/books//save"):
            self.assertFalse(any(p.fullmatch(denied) for p in patterns))

    def test_unknown_syntax_and_internal_routes_require_review(self):
        for path in ("/{*anything}", "/x/{id}.json", "/a//b", "/a/"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                path_pattern(path)
        for pair in (("GET", "/internal/new"), ("TRACE", "/catalog"),
                     ("HEAD", "/metrics"), ("POST", "/readyz"),
                     ("GET", "/internal"), ("GET", "/_fallback"),
                     ("GET", "/_fallback/new"), ("GET", "/_tor-fallback"),
                     ("GET", "/_tor-fallback/new"), ("GET", "/__bp_honeypot/new")):
            with self.subTest(pair=pair), self.assertRaises(ValueError):
                public_pairs({pair})

    def test_proxy_policy_is_not_an_unconditional_proxy(self):
        text = (ROOT / "ops/edge/nginx-proxy.conf").read_text(encoding="utf-8")
        self.assertIn("if ($tor_edge_allowed = 0) { return 404; }", text)
        self.assertIn("if ($tor_edge_browser_miss = 1) { return 404 $tor_edge_missing_html; }", text)
        http = render_http(route_pairs())
        self.assertIn('map "$tor_edge_allowed:$tor_edge_scan:$tor_edge_error_resource:'
                      '$request_method:$tor_edge_navigation:$tor_edge_accepts_html" '
                      '$tor_edge_browser_miss {', http)
        self.assertIn("~^0:0:0:(?:GET|HEAD):1:1$ 1;", http)
        self.assertIn("~^document:(?:navigate)?::::$ 1;", http)
        self.assertIn("limit_req_dry_run on;", text)
        self.assertNotIn("proxy_pass", text)
        self.assertNotIn("limit_req_dry_run off;", text)

    def test_monitor_is_only_a_bounded_log_class(self):
        text = render_http(route_pairs())
        block = text.split(
            'map "$remote_addr|$server_addr|$request_method|$request_uri|$http_user_agent" $tor_edge_monitor {',
            1,
        )[1].split("\n}", 1)[0]
        self.assertIn("default 0;", block)
        self.assertEqual(block.count(" 1;"), 1)
        self.assertIn(r"[|]\\1[|]", block)
        self.assertIn("TOR-AvailabilityBot/1[.]0$", block)
        self.assertIn("/reader/[0-9]+|/books/[0-9]+", block)
        self.assertNotIn("45.144.30.90", block)
        self.assertNotIn("$http_x_forwarded_for", block)
        allowed = text.split('map "$tor_edge_scan:$tor_edge_route_allowed" $tor_edge_allowed {', 1)[1]
        self.assertNotIn("monitor", allowed.split("\n}", 1)[0])
        self.assertIn('~^0:1:[^:]+:1:[01]$ monitoring;', text)
        self.assertIn('~^0:1:ai_crawler_claimed:0:[01]$ ai_crawler_claimed;', text)
        self.assertIn('~^0:1:other:0:1$ local_peer;', text)
        private = text.split("log_format tor_security ", 1)[1].split(";", 1)[0]
        self.assertIn("ip=$remote_addr", private)
        for forbidden in ("$request_uri", "$args", "$http_user_agent", "$http_cookie",
                          "$http_authorization", "$http_referer", "$http_x_forwarded_for"):
            self.assertNotIn(forbidden, private)

    def test_wordpress_jail_consumes_only_private_fixed_events(self):
        text = render_http(route_pairs())
        block = text.split("map $uri $tor_edge_wordpress_probe {", 1)[1].split("\n}", 1)[0]
        self.assertIn("default 0;", block)
        self.assertIn("wp-json", block)
        self.assertIn("default $tor_edge_wordpress_probe;", text)
        log = text.split("log_format tor_wordpress_probe ", 1)[1].split(";", 1)[0]
        self.assertEqual(log.strip(), """'$remote_addr - - [$time_local] "TOR_WORDPRESS_PROBE" $status'""")
        proxy = (ROOT / "ops/edge/nginx-proxy.conf").read_text(encoding="utf-8")
        self.assertIn(
            "access_log /var/log/nginx/tor-wordpress-probe.log tor_wordpress_probe "
            "if=$tor_edge_wordpress_probe;", proxy
        )

    def test_access_log_uses_no_untrusted_or_private_values(self):
        text = render_http(route_pairs()).split("log_format tor_edge_v1", 1)[1]
        for forbidden in ("$remote_addr", "$binary_remote_addr", "$request_uri",
                          "$uri", "$args", "$request ", "$http_user_agent",
                          "$http_cookie", "$http_authorization", "$http_referer",
                          "$upstream_addr"):
            self.assertNotIn(forbidden, text)


if __name__ == "__main__":
    unittest.main()
