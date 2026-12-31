"""Exercise the actual security ops scripts with local synthetic inputs.

No real credentials, network requests, systemd activation or production logs.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
OPS = ROOT / "ops" / "security"


class SecurityOperations(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.tools = self.root / "bin"
        self.tools.mkdir()
        self.state = self.root / "state"
        self.state.mkdir()
        self.logs = self.root / "logs"
        self.logs.mkdir()
        self.output = self.root / "reports"
        self.output.mkdir()
        self.token = self.root / "credential"
        self.token.write_text("test-only-token\n")
        self.candidate = self.root / "candidate"
        self.active = self.state / "ipinfo_lite.mmdb"
        self.previous = self.state / "ipinfo_lite.previous.mmdb"
        self.env = {
            **os.environ,
            "PATH": str(self.tools) + os.pathsep + os.environ["PATH"],
            "TEST_CANDIDATE": str(self.candidate),
        }
        self.binary = self.executable("tor-security", """#!/usr/bin/env python3
from datetime import datetime, timedelta
import json
import os
from pathlib import Path
import sys
a = sys.argv[1:]
if a[0] == 'verify-db':
    value = Path(a[2]).read_text().split(':')[0]
    if not value.isdecimal():
        sys.exit(2)
    print(value)
    sys.exit(0)
if os.environ.get('TEST_REPORT_FAILURE') == a[0]:
    sys.exit(2)
assert a[0] in ('report', 'edge')
assert '--json' in a
assert '--db' in a if a[0] == 'report' else '--db' not in a
assert Path(a[a.index('--file') + 1]).is_file()
if os.environ.get('TEST_EMPTY_WARNING') == a[0]:
    sys.exit(1)
unit = '--hours' if '--hours' in a else '--minutes'
end = a[a.index('--at') + 1]
length = int(a[a.index(unit) + 1]) * (60 if unit == '--hours' else 1)
start = datetime.fromisoformat(end.replace('Z', '+00:00')) - timedelta(minutes=length)
minute = (start + timedelta(minutes=1)).replace(second=0)
count = int(os.environ.get('TEST_EDGE_COUNT', '10')) if a[0] == 'edge' else 10
print(json.dumps({'command': a[0], 'unit': unit, 'length': a[a.index(unit) + 1],
                  'end': end, 'args': a,
                  'schema': 'tor.edge_report.v2' if a[0] == 'edge' else 'tor.security_intelligence.v1',
                  'minutes': length, 'requests': count, 'invalid_lines': 0,
                  'coverage': {'from_utc': start.isoformat(), 'to_utc': end,
                               'input_files': 2, 'observed_before_start': True,
                               'input_truncated_by_report': False, 'empty_full_minutes_utc': []},
                  'statuses': {'200': count},
                  'per_minute': [{'minute_utc': minute.isoformat(), 'requests': count}]}))
sys.exit(int(os.environ.get('TEST_REPORT_WARNING') == a[0]))
""")
        self.executable("curl", """#!/usr/bin/env python3
import os
from pathlib import Path
import sys
a = sys.argv[1:]
assert a[0] == '--disable'
assert a[a.index('--config') + 1] == '-'
assert 'test-only-token' not in ' '.join(a)
assert sys.stdin.read() == 'url = "https://ipinfo.io/data/ipinfo_lite.mmdb?token=test-only-token"\\n'
assert a[a.index('--proto') + 1] == '=https'
assert a[a.index('--proto-redir') + 1] == '=https'
if os.environ.get('TEST_DOWNLOAD_FAILURE'):
    sys.exit(22)
Path(a[a.index('--output') + 1]).write_bytes(Path(os.environ['TEST_CANDIDATE']).read_bytes())
""")
        for stem in ("tor-security.log", "tor-edge.log"):
            for name in (stem, stem + ".1", stem + ".2.gz"):
                (self.logs / name).write_text("synthetic")

    def executable(self, name, content):
        path = self.tools / name
        path.write_text(content)
        path.chmod(0o700)
        return path

    def run_script(self, name, *args, **env):
        return subprocess.run(
            ["bash", str(OPS / name), *map(str, args)],
            env={**self.env, **env},
            capture_output=True,
            text=True,
            timeout=30,
        )

    def refresh(self, candidate, **env):
        self.candidate.write_text(candidate)
        result = self.run_script(
            "refresh-mmdb.sh", self.binary, self.state, self.token, **env
        )
        self.assertNotIn("test-only-token", result.stdout + result.stderr)
        self.assertEqual(sorted(p.name for p in self.state.glob(".refresh.*")), [".refresh.lock"])
        return result

    def test_scripts_parse(self):
        for name in ("refresh-mmdb.sh", "report.sh"):
            subprocess.run(["bash", "-n", str(OPS / name)], check=True)

    def test_refresh_validates_before_replacing(self):
        self.assertEqual(self.refresh("100:first").returncode, 0)
        self.assertEqual(self.active.read_text(), "100:first")
        self.assertFalse(self.previous.exists())
        self.assertEqual(self.refresh("101:second").returncode, 0)
        self.assertEqual(self.previous.read_text(), "100:first")
        self.assertEqual(self.active.read_text(), "101:second")
        self.assertIn("UNCHANGED", self.refresh("101:second").stdout)
        for candidate in ("corrupt", "99:older", "101:changed"):
            self.assertNotEqual(self.refresh(candidate).returncode, 0)
            self.assertEqual(self.active.read_text(), "101:second")
            self.assertEqual(self.previous.read_text(), "100:first")
        self.assertNotEqual(
            self.refresh("102:new", TEST_DOWNLOAD_FAILURE="1").returncode, 0
        )
        self.assertEqual(self.active.read_text(), "101:second")
        self.active.write_text("corrupt")
        for value in ("99:old", "100:different", "99999999999:future"):
            self.assertNotEqual(self.refresh(value).returncode, 0)
            self.assertEqual(self.previous.read_text(), "100:first")
            self.assertEqual(self.active.read_text(), "corrupt")
        self.assertEqual(self.refresh("103:recovery").returncode, 0)
        self.assertEqual(self.active.read_text(), "103:recovery")
        self.assertEqual(self.previous.read_text(), "100:first")

    def test_reports_use_one_window_and_keep_schemas_separate(self):
        result = self.run_script("report.sh", self.binary, self.logs, self.output, self.active)
        self.assertEqual(result.returncode, 0, result.stderr)
        ends = set()
        for period, unit, length in (("15min", "--minutes", "15"), ("hourly", "--hours", "1"),
                                     ("daily", "--hours", "24"), ("weekly", "--hours", "168")):
            for command, stem in (("report", "tor-security.log"), ("edge", "tor-edge.log")):
                path = self.output / f"{period}-{command}.json"
                report = json.loads(path.read_text())
                self.assertEqual(report["command"], command)
                self.assertEqual(report["unit"], unit)
                self.assertEqual(report["length"], length)
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
                args = report["args"]
                rotations = [args[i + 1] for i, value in enumerate(args) if value == "--previous"]
                self.assertEqual(rotations, [
                    str(self.logs / (stem + ".2.gz")),
                    str(self.logs / (stem + ".1")),
                ])
                self.assertEqual(args[args.index("--file") + 1], str(self.logs / stem))
                ends.add(report["end"])
        self.assertEqual(len(ends), 1)
        paired = json.loads((self.output / "daily-pair.json").read_text())
        self.assertEqual(paired["state"], "matched_observed_aggregates")
        self.assertEqual(paired["edge_minus_security"], 0)
        self.assertEqual(paired["different_minutes"], 0)
        self.assertEqual((self.output / "daily-pair.json").stat().st_mode & 0o777, 0o600)
        path = self.output / "daily-report.json"
        path.write_text("last-success")
        result = self.run_script("report.sh", self.binary, self.logs, self.output, self.active,
                                 TEST_REPORT_FAILURE="report")
        self.assertEqual(result.returncode, 2)
        self.assertEqual(path.read_text(), "last-success")
        result = self.run_script("report.sh", self.binary, self.logs, self.output, self.active,
                                 TEST_REPORT_WARNING="report")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(json.loads(path.read_text())["command"], "report")

    def test_daily_pair_reports_disagreement_without_adding_counts(self):
        result = self.run_script("report.sh", self.binary, self.logs, self.output,
                                 self.active, TEST_EDGE_COUNT="72")
        self.assertEqual(result.returncode, 0, result.stderr)
        pair = json.loads((self.output / "daily-pair.json").read_text())
        self.assertEqual(pair["state"], "partial_or_different")
        self.assertEqual(pair["edge_minus_security"], 62)
        self.assertEqual(pair["status_delta"], {"200": 62})
        self.assertEqual(pair["different_minutes"], 1)
        self.assertEqual(pair["edge_excess"], 62)
        self.assertEqual(pair["security_excess"], 0)
        self.assertNotIn("total", pair)

    def test_scheduled_windows_are_independent(self):
        # Fixed UTC time: rolling 15m/hour refresh every run; day and week
        # retain a matched pair within their refresh bucket.
        self.executable("date", """#!/bin/sh
if [ "$1" = "+%s" ]; then echo "$TEST_NOW"; else exec /bin/date "$@"; fi
""")
        args = ("report.sh", self.binary, self.logs, self.output, self.active, "--scheduled")
        result = self.run_script(*args, TEST_NOW="1800000001")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(list(self.output.glob("*.json"))), 9)
        for path in self.output.glob("*.json"):
            if path.name == "daily-pair.json":
                continue
            report = json.loads(path.read_text())
            self.assertEqual(report["args"].count("--previous"), 2 if "weekly" in path.name else 1)
        prior = {p.name: p.read_bytes() for p in self.output.glob("*.json")}
        (self.output / "hourly-edge.json").unlink()
        result = self.run_script(*args, TEST_NOW="1800000901")
        self.assertEqual(result.returncode, 0, result.stderr)
        for path in self.output.glob("*.json"):
            if path.name == "daily-pair.json":
                self.assertEqual(json.loads(path.read_text())["inputs"], "cached")
                continue
            updated = path.name.startswith(("15min", "hourly"))
            self.assertEqual(path.read_bytes() != prior[path.name], updated)
        (self.output / "weekly-edge.json").unlink()
        result = self.run_script(*args, TEST_NOW="1800001801")
        self.assertEqual(result.returncode, 0, result.stderr)
        for kind in ("report", "edge"):
            self.assertNotEqual((self.output / f"weekly-{kind}.json").read_bytes(),
                                prior[f"weekly-{kind}.json"])
        before = (self.output / "15min-report.json").read_bytes()
        result = self.run_script(*args, TEST_NOW="1800002701", TEST_EMPTY_WARNING="report")
        self.assertEqual(result.returncode, 2)
        self.assertEqual((self.output / "15min-report.json").read_bytes(), before)

    def test_duplicate_rotation_refused(self):
        (self.logs / "tor-security.log.1.gz").write_text("duplicate")
        result = self.run_script("report.sh", self.binary, self.logs, self.output, self.active)
        self.assertEqual(result.returncode, 2)
        self.assertIn("AMBIGUOUS_ROTATION", result.stderr)
        self.assertFalse((self.output / "daily-report.json").exists())
        self.assertTrue((self.output / "daily-edge.json").exists())

    def test_failed_refresh_cannot_republish_old_agreement(self):
        args = ("report.sh", self.binary, self.logs, self.output, self.active)
        self.assertEqual(self.run_script(*args).returncode, 0)
        sources = [self.output / ("daily-" + kind + ".json") for kind in ("report", "edge")]
        prior = [p.read_bytes() for p in sources]
        for stem in ("tor-security.log", "tor-edge.log"):
            (self.logs / (stem + ".1.gz")).touch()
        self.assertEqual(self.run_script(*args).returncode, 2)
        self.assertEqual([p.read_bytes() for p in sources], prior)
        pair = json.loads((self.output / "daily-pair.json").read_text())
        self.assertEqual(pair["state"], "unavailable")
        self.assertNotIn("edge_minus_security", pair)

    def test_equal_but_invalid_cached_aggregates_are_unavailable(self):
        self.executable("date", """#!/bin/sh
if [ "$1" = "+%s" ]; then echo 1800000001; else exec /bin/date "$@"; fi
""")
        args = ("report.sh", self.binary, self.logs, self.output, self.active)
        for field, corrupt in (("statuses", {"200": 9}),
                               ("per_minute", [{"minute_utc": "2000-01-01T00:00:00Z",
                                                "requests": 10}])):
            with self.subTest(field=field):
                self.assertEqual(self.run_script(*args).returncode, 0)
                for name in ("daily-report.json", "daily-edge.json"):
                    path = self.output / name
                    data = json.loads(path.read_text())
                    data[field] = corrupt
                    path.write_text(json.dumps(data))
                self.assertEqual(self.run_script(*args, "--scheduled").returncode, 0)
                pair = json.loads((self.output / "daily-pair.json").read_text())
                self.assertEqual(pair["state"], "unavailable")
                self.assertNotIn("edge_minus_security", pair)

    def test_scheduled_partial_refresh_recovers_both_sides_then_reuses_cache(self):
        self.executable("date", """#!/bin/sh
if [ "$1" = "+%s" ]; then echo "$TEST_NOW"; else exec /bin/date "$@"; fi
""")
        args = ("report.sh", self.binary, self.logs, self.output, self.active, "--scheduled")
        def run(now, expected, **env):
            result = self.run_script(*args, TEST_NOW=str(now), **env)
            self.assertEqual(result.returncode, expected, result.stderr)
            for path in self.output.glob("daily-*.json"):
                os.utime(path, (now, now))
            return json.loads((self.output / "daily-pair.json").read_text())

        self.assertEqual(run(1800000000, 2, TEST_REPORT_FAILURE="report")["state"], "unavailable")
        recovered = run(1800000900, 0, TEST_EDGE_COUNT="72")
        self.assertEqual(recovered["state"], "partial_or_different")
        self.assertEqual(recovered["edge_minus_security"], 62)
        cached = run(1800001800, 0)
        self.assertEqual(cached["edge"], recovered["edge"])
        self.assertEqual(cached["security"], recovered["security"])
        self.assertEqual(cached["inputs"], "cached")
        self.assertNotEqual(cached["generated_at"], recovered["generated_at"])
        # Even copied files with a new mtime must not count as this hour's data.
        for path in self.output.glob("daily-*.json"):
            os.utime(path, (1800003600, 1800003600))
        fresh = run(1800003600, 0)
        self.assertEqual(fresh["inputs"], "refreshed")
        self.assertEqual(fresh["edge_minus_security"], 0)



class SecurityRelease(unittest.TestCase):
    def setUp(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location(
            "security_release", OPS / "install-release.py")
        self.module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.module)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.key = self.root / "key"
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "",
                        "-f", str(self.key)], check=True, capture_output=True)
        self.signers = self.root / "signers"
        public = (self.root / "key.pub").read_text().split()
        self.signers.write_text("tor-release " + " ".join(public[:2]) + "\n")
        self.sha = "a" * 40

    def bundle(self, stage, *, sha=None, extra=None, wrong_namespace=False):
        import io
        import tarfile
        stage.mkdir()
        archive = stage / "bundle.tar"
        with tarfile.open(archive, "w", format=tarfile.USTAR_FORMAT) as tar:
            for name in list(self.module.FILES) + ([extra] if extra else []):
                content = ((sha or self.sha) + "\n").encode() if name == "release-sha" else b"fixture"
                member = tarfile.TarInfo(name)
                member.size = len(content)
                tar.addfile(member, io.BytesIO(content))
        subprocess.run(["ssh-keygen", "-Y", "sign", "-f", str(self.key),
                        "-n", "tor-release" if wrong_namespace else self.module.NAMESPACE,
                        str(archive)], capture_output=True, check=True)
        (stage / "bundle.tar.sig").rename(stage / "signature")

    def test_signed_exact_active_release(self):
        stage = self.root / "good"
        self.bundle(stage)
        extracted = self.module.verify_bundle(stage, self.signers, self.sha)
        self.assertEqual((extracted / "tor-security").read_bytes(), b"fixture")
        for name, kwargs in (("other", {"sha": "b" * 40}),
                             ("extra", {"extra": "../bad"}),
                             ("namespace", {"wrong_namespace": True})):
            with self.subTest(name=name):
                stage = self.root / name
                self.bundle(stage, **kwargs)
                with self.assertRaises(self.module.Refused):
                    self.module.verify_bundle(stage, self.signers, self.sha)
        stage = self.root / "altered"
        self.bundle(stage)
        with (stage / "bundle.tar").open("ab") as out:
            out.write(b"altered")
        with self.assertRaises(self.module.Refused):
            self.module.verify_bundle(stage, self.signers, self.sha)

    def test_bounded_stdin_and_secret_separation(self):
        import io
        stage = self.root / "input"
        stage.mkdir()
        self.assertEqual(self.module.receive(io.BytesIO(b"test-token\n3\nsigarchive"), stage),
                         b"test-token")
        self.assertEqual((stage / "signature").read_bytes(), b"sig")
        self.assertEqual((stage / "bundle.tar").read_bytes(), b"archive")
        for data in (b"bad token\n3\nsigarchive", b"x" * 129 + b"\n3\nsigarchive",
                     b"token\n8193\n", b"token\n3\nx", b"token\n1\nx"):
            with self.subTest(data=data[:16]), tempfile.TemporaryDirectory() as temp:
                with self.assertRaises(self.module.Refused):
                    self.module.receive(io.BytesIO(data), Path(temp))
        with tempfile.TemporaryDirectory() as temp:
            self.assertEqual(self.module.receive(io.BytesIO(b"\n1\nxarchive"), Path(temp)), b"")

    def test_public_executable_directory_is_traversable_under_private_umask(self):
        import stat
        from unittest.mock import patch
        path = self.root / "scripts"
        old = os.umask(0o077)
        try:
            # CI is unprivileged; root ownership checks are covered on the VM.
            with patch.object(self.module, "trusted",
                              side_effect=lambda path, directory=False: path.lstat()):
                self.module.root_dir(path)
                self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o755)
                private = self.root / "private"
                self.module.root_dir(private, 0o700)
                self.assertEqual(stat.S_IMODE(private.stat().st_mode), 0o700)
                with self.assertRaises(self.module.Refused):
                    self.module.root_dir(private)
        finally:
            os.umask(old)

    def test_optional_secret_only_in_real_update(self):
        workflow = (ROOT / ".github/workflows/tor-one-click-release.yml").read_text()
        update = (ROOT / ".github/workflows/tor-update-site.yml").read_text()
        maintenance = (ROOT / ".github/workflows/tor-release-maintenance.yml").read_text()
        self.assertIn("IPINFO_TOKEN:", update)
        self.assertNotIn("IPINFO_TOKEN", maintenance)
        self.assertIn("IPINFO_TOKEN:\n        required: false", workflow)
        block = workflow.split('name: "Обновить автономную аналитику и IPinfo Lite"', 1)[1]
        block = block.split('      - name:', 1)[0]
        self.assertIn("inputs.prepare_v2 == false && inputs.export_v2 == false && inputs.stage_only == false", block)
        self.assertIn("continue-on-error: true", block)
        self.assertIn("unset IPINFO_TOKEN", block)
        self.assertIn("StrictHostKeyChecking=yes", block)
        self.assertIn("sudo -n /usr/local/sbin/tor-security-install", block)
        self.assertLess(workflow.index("TOR_DEPLOYED_OK"), workflow.index("id: security_bundle"))
        artifacts = workflow.split('name: "Сохранить контрольные суммы выпуска"', 1)[1]
        self.assertNotIn("tor-security.tar", artifacts)
        bootstrap = (OPS / "bootstrap-release.sh").read_text()
        self.assertIn('NOLOG_INPUT: NOLOG_OUTPUT: /usr/local/sbin/tor-security-install ""', bootstrap)
        subprocess.run(["bash", "-n", str(OPS / "bootstrap-release.sh")], check=True)


if __name__ == "__main__":
    unittest.main()
