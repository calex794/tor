#!/usr/bin/env python3
"""Real disposable Nginx, counted loopback upstream and privacy-safe logs.

The upstream is an inert HTTP fixture, not an actual TOR application.
Never connects to a production address or uses real credentials.
"""
from __future__ import annotations

from datetime import datetime, timezone
import http.client
import http.server
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

from fallback_smoke import available_port, request, stop_backend

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from generate_edge_routes import public_pairs, route_pairs
from edge_governance import candidate, snapshot
from edge_log_window import summarize_edge

EDGE = ROOT / "ops/edge"
FALLBACK = ROOT / "ops/fallback"
SECRET = "EDGE_TEST_SECRET_NOT_REAL"
MONITOR = {"User-Agent": "TOR-AvailabilityBot/1.0"}
FIELDS = {
    "ts", "class", "route", "method", "allowed", "status", "limit",
    "rt", "urt", "upstream_status", "bytes",
}


class Backend(http.server.BaseHTTPRequestHandler):
    def forward(self):
        self.server.calls.append((self.command, self.path))
        seo = {
            "/books/42?missing=" + SECRET: (404, "noindex,nofollow"),
            "/books/42?seo_fixture=public": (200, "index,follow"),
            "/me?seo_fixture=private": (401, "noindex,nofollow"),
        }.get(self.path) if self.command == "GET" else None
        if seo is not None:
            status, robots = seo
            body = f'<meta name="robots" content="{robots}">'.encode("ascii")
            self.send_response(status)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("X-Robots-Tag", robots)
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(204)
        self.send_header("X-Edge-Fixture", "forwarded")
        self.end_headers()

    do_GET = do_HEAD = do_POST = do_DELETE = do_PATCH = do_PUT = do_OPTIONS = forward

    def log_message(self, *_):
        pass


def start_backend():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Backend)
    server.calls = []
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, thread


def main():
    report = snapshot(candidate())
    assert report["result"] == "PASS", report["findings"]
    pairs = sorted(public_pairs(route_pairs()))
    with tempfile.TemporaryDirectory(prefix="tor-route-perimeter-") as tmp:
        path = Path(tmp)
        upstream, thread = start_backend()
        process = None
        try:
            site = path / "site"
            shutil.copytree(FALLBACK / "site", site)
            for name in ("nginx-http.conf", "nginx-proxy.conf", "nginx-server.conf"):
                (path / ("fallback-" + name)).write_text(
                    (FALLBACK / name).read_text(encoding="utf-8").replace(
                        "/var/lib/tor-fallback", str(site)),
                    encoding="utf-8",
                )
            log = path / "edge.jsonl"
            security_log = path / "security.log"
            wordpress_log = path / "wordpress.log"
            # Exercise the unchanged release config on a different local IP.
            shutil.copyfile(EDGE / "nginx-http.conf", path / "edge-http.conf")
            proxy = (EDGE / "nginx-proxy.conf").read_text(encoding="utf-8")
            error_log = path / "errors.jsonl"
            collector = (ROOT / "ops/error-track/collect.conf").read_text()
            proxy = proxy.replace("include /etc/nginx/tor-error-track-enabled/collect.con[f];",
                                  collector.replace("/var/log/tor-errors/pages.log", str(error_log)))
            crawler_log = path / "crawler.jsonl"
            collector = (ROOT / "ops/seo/crawler-collect.conf").read_text()
            proxy = proxy.replace("include /etc/nginx/tor-crawler-enabled/collect.con[f];",
                                  collector.replace("/var/log/tor-crawler/claims.log", str(crawler_log)))
            assert proxy.count("/var/log/nginx/tor-edge.log") == 1
            (path / "proxy.conf").write_text(
                proxy.replace("/var/log/nginx/tor-edge.log", str(log))
                .replace("/var/log/nginx/tor-security.log", str(security_log))
                .replace("/var/log/nginx/tor-wordpress-probe.log", str(wordpress_log)),
                encoding="utf-8",
            )
            port = available_port()
            priority = available_port()
            while priority == port:
                priority = available_port()
            # This second listener has no production routing and no upstream.
            # Let Nginx resolve conflicts instead of guessing PCRE order.
            (path / "enforced.conf").write_text(
                (path / "proxy.conf").read_text().replace(
                    "limit_req_dry_run on;", "limit_req_dry_run off;"
                ).replace(str(log), str(path / "enforced.jsonl"))
                .replace(str(security_log), str(path / "enforced-security.log"))
            )
            conf = path / "nginx.conf"
            conf.write_text(f"""
worker_processes 1;
pid {path}/nginx.pid;
error_log {path}/error.log warn;
events {{ worker_connections 128; }}
http {{
    access_log off;
    include /etc/nginx/mime.types;
    client_body_temp_path {path}/body;
    proxy_temp_path {path}/proxy;
    fastcgi_temp_path {path}/fastcgi;
    uwsgi_temp_path {path}/uwsgi;
    scgi_temp_path {path}/scgi;
    include {path}/edge-http.conf;
    include {path}/fallback-nginx-http.conf;
    server {{
        listen 127.0.0.1:{priority};
        location = /check/a.js {{ return 200; }}
        location ^~ /strict/ {{ return 201; }}
        location /check/ {{ return 202; }}
        location ~ ^/check/b[.]js$ {{ return 203; }}
        location ~ [.]js$ {{ return 204; }}
        location / {{ return 404; }}
    }}
    server {{
        listen 127.0.0.1:{port};
        server_name localhost;
        include {path}/fallback-nginx-server.conf;
        location / {{
            include {path}/proxy.conf;
            include {path}/fallback-nginx-proxy.conf;
            proxy_pass http://127.0.0.1:{upstream.server_port};
            proxy_connect_timeout 1s;
            proxy_read_timeout 3s;
        }}
    }}
}}
""", encoding="utf-8")
            cmd = ["nginx", "-p", str(path), "-c", str(conf)]
            subprocess.run(cmd + ["-t"], check=True, timeout=15)
            process = subprocess.Popen(cmd + ["-g", "daemon off;"])
            for _ in range(50):
                try:
                    if request(port, "/catalog", headers=MONITOR)[0] == 204:
                        break
                except OSError:
                    time.sleep(.1)
            else:
                raise AssertionError("isolated Nginx did not start")

            before = len(upstream.calls)
            for url, code in (("/check/a.js", 200), ("/strict/a.js", 201),
                              ("/check/plain", 202), ("/check/b.js", 203),
                              ("/check/c.js", 204), ("/unlisted", 404)):
                assert request(priority, url)[0] == code
            assert len(upstream.calls) == before
            print("TOR_EDGE_LOCATION_ORDER_OK cases=6", flush=True)
            logged = 1

            def check(method, uri, allowed, headers=None):
                nonlocal logged
                before = len(upstream.calls)
                status, response_headers, _ = request(
                    port, uri, method=method, headers=headers,
                )
                logged += 1
                assert status == (204 if allowed else 404), (method, uri, status)
                assert len(upstream.calls) == before + int(allowed), (method, uri)
                assert ("x-edge-fixture" in response_headers) == allowed, (method, uri)

            # Same monitor peer is not allowed to spoof trust or hide a probe.
            check("HEAD", "/catalog", True, MONITOR)
            check("GET", "/catalog?monitor_fixture=ordinary", True, MONITOR)
            # A different peer claiming the monitor address is ordinary.
            before = len(upstream.calls)
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=6,
                                              source_address=("127.0.0.2", 0))
            try:
                conn.request("HEAD", "/catalog", headers={**MONITOR,
                                                          "X-Real-IP": "127.0.0.1",
                                                          "X-Forwarded-For": "127.0.0.1"})
                response = conn.getresponse()
                assert response.status == 204
                response.read()
            finally:
                conn.close()
            logged += 1
            assert len(upstream.calls) == before + 1

            # Exercise strict auth bucket before the general burst is filled.
            # Spoofed forwarding headers and bot claims cannot provide new keys.
            for index in range(24):
                check("POST", "/login?" + SECRET, True, {
                    "User-Agent": "Googlebot " + SECRET,
                    "X-Forwarded-For": f"203.0.113.{index + 1}",
                    "Cookie": "fixture=" + SECRET,
                    "Authorization": "Bearer " + SECRET,
                    "Referer": "https://example.invalid/" + SECRET,
                })

            admitted = set()
            for method, template in pairs:
                sample = ("/" + "a" * 32 + ".txt" if template == "/{indexnow_keyfile}"
                          else re.sub(r"\{[a-z_][a-z0-9_]*\}", "42", template))
                admitted.add((method, sample))
                if method == "GET":
                    admitted.add(("HEAD", sample))
            for method, uri in sorted(admitted):
                check(method, uri, True)

            # SEO-01: use raw header pairs, not a dict that could hide a
            # second inherited X-Robots-Tag. Keep private noindex unchanged.
            for uri, status, robots in (
                ("/books/42?seo_fixture=public", 200, "index,follow"),
                ("/me?seo_fixture=private", 401, "noindex,nofollow"),
            ):
                before = len(upstream.calls)
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=6)
                try:
                    conn.request("GET", uri)
                    response = conn.getresponse()
                    values = [value for name, value in response.getheaders()
                              if name.lower() == "x-robots-tag"]
                    assert response.status == status
                    assert values == [robots], ("robots header mismatch", status)
                    assert response.read() == f'<meta name="robots" content="{robots}">'.encode("ascii")
                finally:
                    conn.close()
                logged += 1
                assert len(upstream.calls) == before + 1
            print("TOR_SEO_EDGE_ROBOTS upstream_index_and_private_noindex=PASS", flush=True)

            # All four monitor route families; ordinary same-peer and forged UA
            # requests remain in the regular traffic classes.
            monitor_start = logged
            for uri in ("/", "/reader/4", "/books/2"):
                check("HEAD", uri, True, MONITOR)
            check("HEAD", "/reader/4", True)
            check("HEAD", "/books/2", True, {"User-Agent": "TOR-AvailabilityBot/1.0 forged"})
            check("HEAD", "/reader/4?monitor_fixture=ordinary", True, MONITOR)
            check("GET", "/catalog", True, {"User-Agent": "GPTBot/1.0"})
            check("GET", "/catalog", True, {"User-Agent": "Googlebot/2.1"})

            # A WordPress string in a query or a longer unrelated path
            # must not create a ban event. Test normalized, encoded paths.
            check("GET", "/catalog?next=/wp-admin", True)
            wordpress_denied = [
                ("GET", "/WP-ADMIN"),
                ("GET", "/wp-admin/"),
                ("GET", "/wp-content/plugin"),
                ("GET", "/wp-includes/a"),
                ("GET", "/wp-login.php"),
                ("GET", "/xmlrpc.php"),
                ("GET", "/wp-json"),
                ("POST", "/wp-json/fixture"),
                ("GET", "/wordpress/wp-admin/"),
                ("GET", "/%77p-admin"),
                ("GET", "/wp-cron.php"),
                ("GET", "/wp-config.php"),
            ]

            # Keep scanner signatures, unknown paths and method mismatches
            # independent from generated positive samples.
            denied = [
                ("GET", "/.env"),
                ("GET", "/%2eenv"),
                ("GET", "/.git/config"),
                ("GET", "/users/.git"),
                ("GET", "/users/.svn"),
                ("GET", "/users/.hg"),
                ("GET", "/users/.htaccess"),
                ("GET", "/users/.htpasswd"),
                ("GET", "/users/shell.php"),
                ("GET", "/wp-jsonish"),
                ("GET", "/phpmyadmin"),
                ("GET", "/pma"),
                ("GET", "/cgi-bin/a"),
                ("GET", "/vendor/phpunit/a"),
                ("GET", "/actuator/health"),
                ("GET", "/server-status"),
                ("GET", "/__bp_honeypot/edge"),
                ("GET", "/healthz"),
                ("HEAD", "/healthz"),
                ("GET", "/readyz"),
                ("GET", "/metrics"),
                ("GET", "/internal/metrics"),
                ("POST", "/internal/unknown"),
                ("GET", "/internal/mail/postbox-feedback"),
                ("GET", "/not-a-tor-route"),
                ("GET", "/catalog/"),
                ("GET", "/Catalog"),
                ("GET", "/catalog/not-a-route"),
                ("GET", "/assets/missing-fixture.js"),
                ("GET", "/api/v1/no-such-resource"),
                ("GET", "/books/42/not-a-route"),
                ("POST", "/catalog"),
                ("DELETE", "/login"),
                ("PUT", "/robots.txt"),
                ("OPTIONS", "/catalog"),
                ("GET", "/not-a-tor-route?" + SECRET),
            ]
            # New public URLs are covered by the full registry pass above;
            # the previous branded URLs must not reach the application.
            old_urls = json.loads((ROOT / "docs/contracts/public-asset-url-cutover.json")
                                  .read_text(encoding="utf-8"))
            denied.extend(wordpress_denied)
            denied.extend(("GET", old) for old in old_urls)
            denied.append(("GET", "/_tor-fallback/game.js"))
            for method, uri in denied:
                headers = MONITOR if (method, uri) in {("POST", "/catalog"), ("GET", "/.env")} else {
                    "User-Agent": "Googlebot " + SECRET,
                }
                if (method, uri) in wordpress_denied:
                    headers["X-Forwarded-For"] = "203.0.113.99"
                check(method, uri, False, headers)

            # Browser 404 is static in the same location, so both edge logs
            # retain the denial. Forged document headers cannot dress probes.
            document = {"Accept": "text/html", "Sec-Fetch-Dest": "document"}
            for uri, branded in (
                ("/not-a-tor-route", True), ("/catalog/not-a-route", True),
                ("/api/v1/no-such-resource", False), ("/assets/missing-fixture.js", False),
                ("/wp-admin", False), ("/.env", False),
            ):
                before = len(upstream.calls)
                status, headers, body = request(port, uri, headers=document)
                logged += 1
                denied.append(("GET", uri))
                assert status == 404 and len(upstream.calls) == before
                assert (b'class="panel edge-error-card"' in body) == branded
                if branded:
                    assert "text/html" in headers["content-type"]
                    assert b"noindex,nofollow" in body
            wordpress_denied.append(("GET", "/wp-admin"))
            for extra, branded in (
                ({"Accept": "application/json, text/html; q=0.8"}, True),
                ({"Accept": "text/html;q=0, */*"}, False),
                ({"Accept": "text/html-extra"}, False),
                ({"Sec-Fetch-Mode": "cors"}, False),
                ({"X-Requested-With": "XMLHttpRequest"}, False),
                ({"Range": "bytes=0-5"}, False),
            ):
                before = len(upstream.calls)
                uri = "/not-a-tor-route"
                status, _, body = request(port, uri, headers={**document, **extra})
                logged += 1
                denied.append(("GET", uri))
                assert status == 404 and len(upstream.calls) == before
                assert (b'class="panel edge-error-card"' in body) == branded, extra

            # Exercise collection after the normal traffic sequence. Requests
            # from the real diagnostic peer itself must have produced no rows.
            assert not error_log.read_bytes()
            for uri, ref in [
                ("/books/42?missing=" + SECRET, "https://pandaolate.ru/reader/7?" + SECRET),
                ("/books/42?missing=" + SECRET, "https://pandaolate.ru.evil.org/" + SECRET),
                ("/unknown-" + SECRET, "https://pandaolate.ru/login?" + SECRET),
            ]:
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=6,
                                                  source_address=("127.0.0.2", 0))
                try:
                    conn.request("GET", uri, headers={"Referer": ref, "Cookie": SECRET,
                                                      "X-Real-IP": "127.0.0.1"})
                    response = conn.getresponse()
                    assert response.status == 404
                    response.read()
                finally:
                    conn.close()
                logged += 1
            safe = error_log.read_text()
            assert SECRET not in safe and "127.0." not in safe and "evil.org" not in safe
            assert [(r["origin"], r["path"], r["from"]) for r in
                    map(json.loads, safe.splitlines())] == [
                        ("upstream", "/books/42", "/reader/7"),
                        ("upstream", "/books/42", ""),
                        ("edge", "", ""),
                    ]
            # The crawler claim log excludes local diagnostic peers, private
            # routes, unsupported agents and ambiguous multiple provider claims.
            assert not crawler_log.read_bytes()
            for agent in ("Googlebot/2.1", "YandexBot/3.0", "bingbot/2.0",
                          "Googlebot/2.1 bingbot/2.0", "GPTBot/1.0", "ordinary"):
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=6,
                                                  source_address=("127.0.0.2", 0))
                try:
                    conn.request("GET", "/catalog?crawler_fixture=" + SECRET,
                                 headers={"User-Agent": agent, "Cookie": SECRET,
                                          "X-Forwarded-For": "203.0.113.99"})
                    response = conn.getresponse()
                    assert response.status == 204
                    response.read()
                finally:
                    conn.close()
                logged += 1
            crawler_raw = crawler_log.read_text()
            assert SECRET not in crawler_raw and "203.0.113.99" not in crawler_raw
            claims = [json.loads(line) for line in crawler_raw.splitlines()]
            assert [(r["provider"], r["ip"], r["surface"], r["status"]) for r in claims] == [
                ("google", "127.0.0.2", "page", 204),
                ("yandex", "127.0.0.2", "page", 204),
                ("bing", "127.0.0.2", "page", 204),
            ]
            assert all(set(r) == {"ts", "provider", "ip", "status", "surface"} for r in claims)
            # The dedicated log is unbuffered and carries no request data.
            wordpress_rows = wordpress_log.read_text(encoding="utf-8").splitlines()
            assert len(wordpress_rows) == len(wordpress_denied), wordpress_rows
            assert all(re.fullmatch(
                r'127[.]0[.]0[.]1 - - \[[^]]+\] "TOR_WORDPRESS_PROBE" 404', row
            ) for row in wordpress_rows)

            # Exact local fallback assets never require Rust. Internal fallback
            # documents and unmatched local paths remain inaccessible.
            before = len(upstream.calls)
            for asset in ("style.css", "game.js", "config.json"):
                assert request(port, "/_fallback/" + asset)[0] == 200
            for asset in ("index.html", "plain.txt", "unknown"):
                assert request(port, "/_fallback/" + asset)[0] == 404
            assert len(upstream.calls) == before

            # Access logs are buffered with a one-second flush. Verify that
            # all proxied-location requests appear, including those denied
            # before proxy_pass. Do not print the raw log.
            for _ in range(40):
                raw = log.read_text(encoding="utf-8") if log.exists() else ""
                if len(raw.splitlines()) >= logged:
                    break
                time.sleep(.1)
            else:
                raise AssertionError("bounded edge access log did not flush")
            assert SECRET not in raw
            assert "203.0.113." not in raw
            assert "127.0.0.1" not in raw
            records = [json.loads(line) for line in raw.splitlines()]
            assert len(records) == logged
            summary = summarize_edge(raw.splitlines(), now=datetime.now(timezone.utc))
            assert summary["requests"] == logged and summary["invalid_lines"] == 0
            assert summary["forwarded_denials"] == 0
            assert summary["classes"]["scanner_candidate"]["upstream"] == 0
            assert summary["classes"]["unmatched"]["upstream"] == 0
            assert summary["classes"]["crawler_claimed"]["would_reject"] > 0
            assert summary["classes"]["allowed_other"]["upstream_time"]["samples"] > 0
            assert all(set(row) == FIELDS for row in records)
            assert all(row["class"] in {
                "allowed_other", "crawler_claimed", "ai_crawler_claimed", "local_peer",
                "scanner_candidate", "unmatched", "monitoring",
            } for row in records)
            assert all(row["upstream_status"] in ("-", "") for row in records
                       if row["allowed"] == "0")
            assert sum(row["allowed"] == "0" for row in records) == len(denied) + 1
            assert any(row["class"] == "scanner_candidate" for row in records)
            assert any(row["class"] == "unmatched" for row in records)
            assert any(row["class"] == "crawler_claimed" for row in records)
            assert records[1]["class"] == "monitoring"
            assert records[2]["class"] == "local_peer"
            assert records[3]["class"] == "allowed_other"
            assert [r["class"] for r in records[monitor_start:monitor_start + 8]] == [
                "monitoring", "monitoring", "monitoring",
                "local_peer", "local_peer", "local_peer",
                "ai_crawler_claimed", "crawler_claimed",
            ]
            assert summary["classes"]["monitoring"]["requests"] == 5
            from security_log_report import parse_line
            for _ in range(40):
                private = security_log.read_text(encoding="utf-8")
                if len(private.splitlines()) >= logged:
                    break
                time.sleep(.1)
            assert SECRET not in private and "monitor_fixture" not in private
            security = [parse_line(line) for line in private.splitlines()]
            assert len(security) == logged and all(row is not None for row in security)
            assert security[1]["route"] == "monitoring"
            assert security[2]["route"] == "local_peer"
            assert security[3]["route"] == "discovery"
            assert [r["route"] for r in security[monitor_start:monitor_start + 8]] == [
                "monitoring", "monitoring", "monitoring",
                "local_peer", "local_peer", "local_peer", "discovery", "discovery",
            ]
            assert any(row["route"] == "trap" and row["status"] == 404 for row in security)
            assert any(row["route"] == "auth"
                       and row["method"] == "POST"
                       and row["limit"] == "REJECTED_DRY_RUN"
                       and row["status"] == "204" for row in records)
            assert any(row["route"] != "auth"
                       and row["limit"] == "REJECTED_DRY_RUN"
                       and row["status"] == "204" for row in records)
            assert not any(row["status"] == "429" for row in records)
            print(f"TOR_EDGE_PERIMETER registered_shapes={len(pairs)} "
                  f"forwarded_samples={len(admitted)} denied_no_upstream={len(denied)} "
                  f"local_fallback_checks=6 dry_run=PASS bounded_log=PASS", flush=True)
            # Browser checks run after exact log-count assertions, without changing
            # the observed denial matrix above.
            subprocess.run(["node", str(ROOT / "tests/edge/error_brand_browser.cjs"),
                            f"http://127.0.0.1:{port}"], cwd=ROOT, check=True, timeout=60)
            # A separate, throwaway instance exercises actual 429s with fresh
            # shared memory. The reviewed include stays in observation mode.
            process.terminate()
            process.wait(timeout=10)
            conf.write_text(conf.read_text().replace("include " + str(path / "proxy.conf"),
                                                      "include " + str(path / "enforced.conf")))
            subprocess.run(cmd + ["-t"], check=True, timeout=15)
            process = subprocess.Popen(cmd + ["-g", "daemon off;"])
            for _ in range(50):
                try:
                    if request(priority, "/check/a.js")[0] == 200:
                        break
                except OSError:
                    time.sleep(.1)
            else:
                raise AssertionError("isolated enforcement listener unavailable")
            for method, url, count in (("POST", "/login", 18), ("GET", "/catalog", 140)):
                statuses = set()
                for _ in range(count):
                    before = len(upstream.calls)
                    status = request(port, url, method=method)[0]
                    assert status in {204, 429}
                    assert len(upstream.calls) == before + int(status == 204)
                    statuses.add(status)
                assert statuses == {204, 429}, statuses
            print("TOR_EDGE_ISOLATED_ENFORCEMENT_OK public=429 auth=429 rejected_upstream=0",
                  flush=True)
        finally:
            if process is not None:
                process.terminate()
                process.wait(timeout=10)
            stop_backend(upstream, thread)


if __name__ == "__main__":
    main()
