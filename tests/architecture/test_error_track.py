import importlib.util
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("tor_probe", ROOT / "ops/error-track/probe.py")
p = importlib.util.module_from_spec(spec)
spec.loader.exec_module(p)


def xml(paths, index=False):
    tag, item = ("sitemapindex", "sitemap") if index else ("urlset", "url")
    entries = "".join(f"<{item}><loc>{p.BASE}{x}</loc></{item}>" for x in paths)
    text = f'<{tag} xmlns="{p.NS[1:-1]}">{entries}</{tag}>'
    return 200, "application/xml", "", text.encode()


def html(path):
    head = f'<head><link rel="canonical" href="{p.BASE}{path}"></head>'
    return 200, "text/html", "", head.encode()


class ErrorTrack(unittest.TestCase):
    def test_only_canonical(self):
        for bad in ["//localhost", "/books/01", "/reader/1?next=x", "/me", "/reader/%31",
                    "/api/v1/books", "/catalog?tag=x&tag=y", "/catalog?tag=%00",
                    "https://x", "/books/1\r\nfoo", "/catalog?tag=+"]:
            self.assertFalse(p.allowed(bad))
            self.assertIsNone(p.locations(xml([bad]), False))
        for good in ["/books/1", "/reader/2", "/catalog?genre=a%20b", "/catalog?tag=%D0%90"]:
            self.assertTrue(p.allowed(good))
        self.assertIsNone(p.locations((200, "application/xml", "", b'<!DOCTYPE foo>'), False))

    def test_recheck_matrix(self):
        path = "/books/42"
        for code in (401, 403, 429, 500, 503, 0):
            self.assertEqual(p.classify(path, (code, "", "", b""))[0], "inconclusive")
        self.assertEqual(p.classify(path, (302, "", "", b""))[0], "redirect")
        self.assertEqual(p.classify(path, (404, "", "", b""))[0], "remains")
        self.assertEqual(p.classify(path, html(path)), ("available", "ok"))
        self.assertEqual(p.classify(path, html("/books/1"))[1], "canonical")
        self.assertEqual(p.classify(path, (200, "text/html", "noindex", html(path)[3]))[1], "noindex")
        self.assertEqual(p.classify(path, (200, "text/html", "", b'<head><meta name="robots" content="noindex"></head>'))[1], "noindex")
        self.assertEqual(p.classify(path, (200, "text/html", "", b'<title>404</title>'))[1], "soft404")

    def test_shared_budget_restart_withdrawal_and_reopen(self):
        state = dict(version=1, times=[], seen={}, shard=0, offsets={})
        urls = [f"/books/{i}" for i in range(1, 150)]
        rows = {path + "|page|edge": {"last": 1} for path in urls[:12]}
        report = {"days": {"1": {"rows": rows}}}
        calls = []
        shard = "/sitemaps/books/0"
        now = 100000
        def send(path):
            calls.append(path)
            if path == p.INDEX:
                return xml([shard], True)
            if path == shard:
                return xml(urls if calls.count(shard) == 1 else urls[1:])
            if path == urls[0]:
                return (404, "", "", b"")
            if path == urls[1]:
                raise TimeoutError()
            return html(path)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "state.json"
            def run():
                return p.cycle(state, report, send, lambda value: p.publish(path, value), lambda: now)
            summary = run()
            self.assertEqual(summary["findings"], 0)
            self.assertEqual(summary["checked"], 12)
            self.assertEqual(summary["rows"][urls[0]][1], "remains")
            self.assertEqual(summary["rows"][urls[1]][1], "inconclusive")
            self.assertEqual(calls.count(urls[0]), 1)
            state = p.load(path)
            self.assertEqual(len(state["times"]), len(calls))
            self.assertIsNone(run())
            self.assertLessEqual(len(calls), 50)
            now += 3601
            rows[urls[1]+"|page|edge"]["last"] = now - 1
            self.assertIsNotNone(run())
            self.assertEqual(calls.count(urls[1]), 2)
            self.assertGreater(state["offsets"][shard], 40)

    def test_still_listed_defects_are_counted_without_exporting_paths(self):
        shard = "/sitemaps/books/0"
        state = dict(version=1, times=[], seen={}, shard=0, offsets={})
        def send(path):
            if path == p.READY:
                return html(path)
            if path == p.INDEX:
                return xml([shard], True)
            if path == shard:
                return xml(["/books/1", "/books/2", "/books/3"])
            if path == "/books/1":
                return 200, "text/html", "", b"<head><title>404</title></head>"
            if path == "/books/2":
                return html("/books/3")
            return 503, "", "", b""
        summary = p.cycle(state, {"days": {}}, send, lambda _: None, lambda: 100000)
        self.assertEqual(summary["defects"], {"soft404": 1, "canonical": 1})
        self.assertEqual(summary["findings"], 2)
        self.assertEqual(summary["rows"], {})

    def test_opaque_separation(self):
        fmt = (ROOT / "ops/edge/nginx-http.conf").read_text().split("log_format tor_error_v1")[1].split(";")[0]
        for field in ("$remote_addr", "$request_uri", "$args", "$http_", "$uri", "$cookie"):
            self.assertNotIn(field, fmt)
        self.assertIn("PrivateNetwork=yes", (ROOT / "ops/security/tor-security-report.service").read_text())
        self.assertNotIn("PrivateNetwork=no", (ROOT / "ops/error-track/report.conf").read_text())


if __name__ == "__main__":
    unittest.main()
