"""Static contract for the optional operator-installed WordPress jail."""
import configparser
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
FILTER = ROOT / "ops/security/fail2ban/filter.d/tor-wordpress.conf"
JAIL = ROOT / "ops/security/fail2ban/jail.d/tor-wordpress.local"


class WordPressBanTests(unittest.TestCase):
    def test_single_probe_web_only_temporary_ban(self):
        cfg = configparser.ConfigParser(interpolation=None)
        cfg.read(JAIL)
        jail = cfg["tor-wordpress"]
        expected = {
            "enabled": "true", "maxretry": "1", "bantime": "86400",
            "bantime.increment": "false", "port": "80,443", "protocol": "tcp",
            "usedns": "no", "ignoreself": "true", "backend": "polling",
            "filter": "tor-wordpress", "banaction": "nftables-multiport",
            "action": "%(action_)s",
            "logpath": "/var/log/nginx/tor-wordpress-probe.log",
        }
        for key, value in expected.items():
            self.assertEqual(jail[key], value)

    def test_fixed_event_only(self):
        cfg = configparser.ConfigParser(interpolation=None)
        cfg.read(FILTER)
        pattern = cfg["Definition"]["failregex"]
        self.assertEqual(pattern, r'^<ADDR> - - \[\] "TOR_WORDPRESS_PROBE" 404\s*$')
        pattern = pattern.replace("<ADDR>", r"(?:[0-9.]+|[0-9a-fA-F:]+)")
        self.assertIsNotNone(re.fullmatch(pattern, '192.0.2.1 - - [] "TOR_WORDPRESS_PROBE" 404'))
        self.assertIsNotNone(re.fullmatch(pattern, '2001:db8::1 - - [] "TOR_WORDPRESS_PROBE" 404'))
        for line in [
            '192.0.2.1 - - [] "TOR_WORDPRESS_PROBE" 200',
            '192.0.2.1 - - [] "GET /wp-admin HTTP/1.1" 404',
            '192.0.2.1 - - [] "TOR_WORDPRESS_PROBE" 404 injected',
        ]:
            self.assertIsNone(re.fullmatch(pattern, line))

    @unittest.skipUnless(shutil.which("fail2ban-regex"), "Fail2ban not installed")
    def test_real_fail2ban_filter_ipv4_ipv6(self):
        lines = [
            '192.0.2.1 - - [28/Dec/2026:12:34:56 +0000] "TOR_WORDPRESS_PROBE" 404',
            '2001:db8::1 - - [28/Dec/2026:12:34:57 +0000] "TOR_WORDPRESS_PROBE" 404',
            '192.0.2.1 - - [28/Dec/2026:12:34:58 +0000] "TOR_WORDPRESS_PROBE" 200',
        ]
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "probe.log"
            log.write_text("\n".join(lines) + "\n", encoding="ascii")
            result = subprocess.run(
                ["fail2ban-regex", "--usedns=no", str(log), str(FILTER)],
                check=True, capture_output=True, text=True, timeout=30
            )
            self.assertIn("2 matched", result.stdout)


if __name__ == "__main__":
    unittest.main()
