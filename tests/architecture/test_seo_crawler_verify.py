"""SEO-AUTO: DNS identity is diagnostic, bounded, and never a crawler bypass."""
import importlib.util
import ipaddress
import json
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("crawler", ROOT / "ops/seo/crawler_verify.py")
c = importlib.util.module_from_spec(spec)
spec.loader.exec_module(c)
NOW = 1800000000


def row(ip, provider="google", status=200, ts=NOW):
    return json.dumps(dict(ts=ts, ip=ip, provider=provider, status=status, surface="page"))


class CrawlerIdentity(unittest.TestCase):
    def test_exact_suffix_and_forward_confirmation(self):
        ip = ipaddress.ip_address("8.8.8.8")
        for provider, host in (("google", "crawl.example.googlebot.com."),
                               ("yandex", "crawler.yandex.net"),
                               ("bing", "crawler.search.msn.com")):
            calls = []
            def forward(name):
                calls.append(name)
                return ["8.8.4.4", str(ip)]
            self.assertEqual(c.verify(provider, ip, lambda _: host, forward), "verified")
            self.assertEqual(calls, [host.rstrip(".") + "."])
            self.assertEqual(c.verify(provider, ip, lambda _: host, lambda _: ["8.8.4.4"]),
                             "mismatch")
            self.assertEqual(c.verify(provider, ip, lambda _: host, lambda _: []), "unknown")
        for host in ("fakegooglebot.com", "googlebot.com.evil.example", "googlebot.com",
                     "crawler.yandex.ru", "127.0.0.1"):
            self.assertEqual(c.verify("google", ip, lambda _: host,
                                      lambda _: self.fail("unexpected forward query")),
                             "mismatch")
        self.assertEqual(c.verify("google", ip, lambda _: "invalid host", lambda _: []), "unknown")
        def unavailable(_):
            raise OSError()
        self.assertEqual(c.verify("google", ip, unavailable, lambda _: []), "unknown")
        self.assertEqual(c.verify("google", ipaddress.ip_address("127.0.0.1"),
                                  lambda _: self.fail("private address resolved"),
                                  lambda _: []), "unknown")

    def test_ipv6_and_dns_case(self):
        ip = ipaddress.ip_address("2607:f8b0:4000::1")
        self.assertEqual(c.verify("google", ip, lambda _: "CRAWL.GOOGLEBOT.COM.",
                                  lambda _: ["2607:f8b0:4000:0:0:0:0:1"]), "verified")

    def test_observed_only_and_no_ip_in_public_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "claims.log"
            log.with_name("claims.log.1").write_text(row("8.8.8.8", status=404) + "\n")
            log.write_text("\n".join((
                row("8.8.8.8"), row("8.8.4.4", "bing", 503),
                row("127.0.0.2"), row("9.9.9.9", ts=NOW - 3601),
                "bad", row("1.1.1.1")[:-2],
            )))
            groups, unknown, partial, invalid = c.observe(log, NOW)
            self.assertTrue(partial)
            self.assertEqual(invalid, 1)
            result, cache, queries = c.summarize(groups, unknown, {}, NOW,
                                                  lambda p, _: "verified" if p == "google" else "unknown")
            self.assertEqual(queries, 2)
            self.assertEqual(result[0]["states"]["verified"], dict(requests=2, http_404=1, http_5xx=0))
            self.assertEqual(result[0]["states"]["unknown"]["requests"], 1)
            self.assertEqual(result[2]["states"]["unknown"]["http_5xx"], 1)
            self.assertNotIn("8.8.", json.dumps(result))
            self.assertNotIn("127.0.", json.dumps(result))
            self.assertEqual(len(cache), 2)
            saved = c.cached(json.dumps(cache), NOW + 100)
            self.assertEqual(len(saved), 2)
            again, _, queries = c.summarize(groups, unknown, saved, NOW + 100,
                                              lambda *_: self.fail("unexpected network"))
            self.assertEqual(again, result)
            self.assertEqual(queries, 0)
            self.assertEqual(c.cached(json.dumps(cache), NOW + 21600), {})

    def test_lookup_budget_and_expiry(self):
        groups = {("google", f"8.8.4.{i}"): c.Counter(requests=1) for i in range(1, 81)}
        unknown = {p: c.Counter() for p in c.SUFFIXES}
        result, cache, queries = c.summarize(groups, unknown, {}, NOW, lambda *_: "verified")
        self.assertEqual(queries, 32)
        self.assertEqual(len(cache), 32)
        self.assertEqual(result[0]["states"]["unknown"]["requests"], 48)
        self.assertEqual(result[0]["states"]["verified"]["requests"], 32)
        self.assertEqual(len(c.cached(json.dumps(cache), NOW + 21599)), 32)
        self.assertEqual(c.cached(json.dumps(cache), NOW + 21600), {})

    def test_unsafe_input_is_not_consumed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            target = root / "target"
            target.write_text(row("8.8.8.8") + "\n")
            link = root / "claims.log"
            link.symlink_to(target)
            with self.assertRaises(OSError):
                c.read_regular(link, c.MAX_FILE)
            with self.assertRaises(ValueError):
                c.read_regular(target, 10)
            target.write_text(row("8.8.8.8", ts=NOW + 1000) + "\n")
            with self.assertRaises(ValueError):
                c.parse(target.read_bytes(), NOW)

    def test_no_access_privileges_or_log_leakage(self):
        http = (ROOT / "ops/edge/nginx-http.conf").read_text()
        fmt = http.split("log_format tor_crawler_v1", 1)[1].split(";", 1)[0]
        self.assertIn("$remote_addr", fmt)
        for banned in ("$request_uri", "$uri", "$args", "$http_", "$cookie", "$upstream"):
            self.assertNotIn(banned, fmt)
        self.assertIn('~^crawler_claimed:0:(?:GET|HEAD):', http)
        self.assertNotIn("tor_crawler", http.split("# SEO-AUTO:", 1)[0])
        unit = (ROOT / "ops/seo/tor-seo-crawlers.service").read_text()
        self.assertIn("User=tor-seo-crawler", unit)
        self.assertIn("SupplementaryGroups=tor-seo-read", unit)
        self.assertIn("ProtectSystem=strict", unit)
        self.assertNotIn("SupplementaryGroups=adm", unit)
        self.assertIn("PrivateNetwork=yes",
                      (ROOT / "ops/security/tor-security-report.service").read_text())


if __name__ == "__main__":
    unittest.main()
