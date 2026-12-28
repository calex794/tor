"""SEC-OBS: private staged configuration and exact restart-aware deltas."""
import importlib.util
import json
import os
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
OPS = ROOT / "ops/security"


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, OPS / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


metrics = load("rust_metrics", "rust-metrics.py")
prepare = load("prepare_rust_metrics", "prepare-rust-metrics.py")
TOKEN = b"a" * 64
OLD_TOKEN = b"b" * 64
A = "1" * 32
B = "2" * 32
NOW = 1800000000
SCANNER = "tor_security_scanner_rejected_total"


def sample(stamp, invocation=A, count=0, observe=True, **extra):
    counters = dict.fromkeys(metrics.KEYS.values(), count)
    counters.update(extra)
    return stamp, invocation, counters, observe


def fixture_text():
    return "\n".join(f"{key} 1" for key in metrics.KEYS) + "\ntor_admission_observe 1\n"


class RustMetricsTests(unittest.TestCase):
    def test_cgroup_identity_rejects_bad_invocation_or_ambiguous_pid(self):
        with tempfile.TemporaryDirectory() as directory:
            group = Path(directory)
            procs = group / "cgroup.procs"
            procs.write_bytes(b"725\n")
            root = mock.Mock(st_uid=0, st_mode=0o755)
            with mock.patch.object(metrics.os, "fstat", return_value=root), \
                 mock.patch.object(metrics.os, "getxattr", return_value=A.encode()) as attr:
                self.assertEqual(metrics.group_identity(group), (A, "725"))
                self.assertEqual(attr.call_args.args[1], "user.invocation_id")
                for bad in (b"", b"0\n", b"123\n456\n", b"abc", b"1" * 100):
                    procs.write_bytes(bad)
                    with self.assertRaises(metrics.Refused):
                        metrics.group_identity(group)
                procs.write_bytes(b"725\n")
                for bad in (b"0" * 32, b"id", b"1" * 33):
                    attr.return_value = bad
                    with self.assertRaises(metrics.Refused):
                        metrics.group_identity(group)
                attr.return_value = A.encode()
                for owner, mode in ((1000, 0o755), (0, 0o775)):
                    root.st_uid, root.st_mode = owner, mode
                    with self.assertRaises(metrics.Refused):
                        metrics.group_identity(group)

    def test_manager_fallback_only_for_unavailable_cgroup_interface(self):
        show = f"ActiveState=active\nInvocationID={A}\nMainPID=201\n"
        with mock.patch.object(metrics, "group_identity") as group, \
             mock.patch.object(metrics.subprocess, "check_output", return_value=show) as systemctl:
            group.return_value = (B, "500")
            self.assertEqual(metrics.invocation(), (B, "500"))
            group.side_effect = metrics.Refused("web_pid")
            with self.assertRaises(metrics.Refused):
                metrics.invocation()
            systemctl.assert_not_called()
            group.side_effect = OSError()
            self.assertEqual(metrics.invocation(), (A, "201"))
            systemctl.return_value = show.replace("=active", "=inactive")
            with self.assertRaises(metrics.Refused):
                metrics.invocation()

    def test_diagnostics_only_emit_fixed_categories(self):
        private = TOKEN.decode()
        for error, expected in ((metrics.Refused(private), "invalid"),
                                (metrics.Refused("web_identity"), "web_identity"),
                                (PermissionError(private), "permission"),
                                (metrics.subprocess.CalledProcessError(1, private), "systemctl"),
                                (sqlite3.Error(private), "sqlite")):
            self.assertEqual(metrics.diagnostic(error), expected)

    def test_only_fixed_counter_names_and_labels(self):
        text = fixture_text() + 'unknown{secret="do-not-store"} 91\n'
        counters, observe = metrics.parse_metrics(text)
        self.assertTrue(observe)
        self.assertEqual(set(counters), set(metrics.KEYS.values()))
        self.assertTrue(all(v == 1 for v in counters.values()))
        self.assertNotIn("do-not-store", repr(counters))

    def test_invalid_missing_duplicate_or_overflow_is_not_zero(self):
        for text in (
            fixture_text().replace(f"{SCANNER} 1\n", ""),
            fixture_text() + f"{SCANNER} 9\n",
            fixture_text().replace(f"{SCANNER} 1", f"{SCANNER} -1"),
            fixture_text().replace(f"{SCANNER} 1", f"{SCANNER} 18446744073709551616"),
            fixture_text().replace("tor_admission_observe 1", "tor_admission_observe 2"),
        ):
            with self.subTest(case=text[-80:]), self.assertRaises(metrics.Refused):
                metrics.parse_metrics(text)

    def test_no_sample_or_single_baseline_is_unknown(self):
        for rows in ([], [sample(NOW - 1, count=5000)]):
            report = metrics.summarize(rows, NOW, scrape_ok=False)
            self.assertIsNone(report["scanner_rejected"])
            self.assertIsNone(report["admission"])
            self.assertEqual(report["covered_seconds"], 0)
            self.assertEqual(report["uncovered_seconds"], 86400)

    def test_complete_same_invocation_day_and_real_zero(self):
        rows = [sample(NOW - 86400, count=50), sample(NOW, count=50)]
        report = metrics.summarize(rows, NOW, scrape_ok=True)
        self.assertEqual(report["covered_seconds"], 86400)
        self.assertEqual(report["scanner_rejected"], 0)
        self.assertEqual(report["observe_seconds"], 86400)
        self.assertEqual(report["admission"]["total"]["requests"], 0)
        self.assertIsNone(report["admission"]["total"]["would_limit_percent"])

    def test_restart_counts_only_measured_intervals(self):
        rows = [sample(NOW - 86401, count=1), sample(NOW - 86400, count=100),
                sample(NOW - 60, count=125), sample(NOW - 40, B, count=700),
                sample(NOW, B, count=703)]
        report = metrics.summarize(rows, NOW, scrape_ok=True)
        self.assertEqual(report["scanner_rejected"], 28)
        self.assertEqual(report["restart_intervals"], 1)
        self.assertEqual(report["uncovered_seconds"], 20)
        self.assertEqual(report["covered_seconds"], 86380)
        self.assertEqual(report["admission"]["total"]["requests"], 28 * 20)

    def test_regression_and_mode_change_never_count_as_delta(self):
        for rows in ([sample(NOW - 60, count=5), sample(NOW, count=1)],
                     [sample(NOW - 60, observe=False), sample(NOW, count=2)]):
            report = metrics.summarize(rows, NOW, scrape_ok=True)
            self.assertEqual(report["counter_reset_intervals"], 1)
            self.assertIsNone(report["scanner_rejected"])

    def test_same_process_scrape_gap_does_not_invent_new_requests(self):
        rows = [sample(NOW - 3660, count=5), sample(NOW - 60, count=9)]
        report = metrics.summarize(rows, NOW, scrape_ok=False)
        self.assertEqual(report["scanner_rejected"], 4)
        self.assertEqual(report["covered_seconds"], 3600)
        self.assertEqual(report["longest_valid_interval_seconds"], 3600)
        self.assertFalse(report["latest_scrape_ok"])
        self.assertEqual(report["last_sample_epoch"], NOW - 60)

    def test_one_sample_per_minute_and_clock_regression(self):
        with sqlite3.connect(":memory:") as db:
            metrics.init(db)
            metrics.store(db, sample(NOW, count=1))
            metrics.store(db, sample(NOW + 1, count=900))
            metrics.store(db, sample(NOW + 60, count=2))
            with self.assertRaises(metrics.Refused):
                metrics.store(db, sample(NOW - 10))
            rows = metrics.read_samples(db, NOW, NOW + 60)
            self.assertEqual(len(rows), 2)
            self.assertEqual(rows[0][2][SCANNER], 1)
            self.assertEqual(metrics.summarize(rows, NOW + 60, scrape_ok=True)["scanner_rejected"], 1)

    def test_private_atomic_report_without_raw_metrics_or_token(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            token = root / "metrics.token"
            token.write_bytes(TOKEN + b"\n")
            with mock.patch.object(metrics, "scrape", return_value=sample(NOW)), \
                 mock.patch.object(metrics.time, "time", return_value=NOW):
                self.assertEqual(metrics.collect(root, token), 0)
            path = root / "daily-rust.json"
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertNotIn(TOKEN.decode(), path.read_text())
            self.assertIsNone(json.loads(path.read_text())["scanner_rejected"])
            with mock.patch.object(metrics, "scrape", side_effect=metrics.Refused("private")), \
                 mock.patch.object(metrics.time, "time", return_value=NOW + 60):
                self.assertEqual(metrics.collect(root, token), 1)
            self.assertFalse(json.loads(path.read_text())["latest_scrape_ok"])

    def test_local_http_only_and_restart_during_request_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            token = Path(directory) / "token"
            token.write_bytes(TOKEN + b"\n")
            response = mock.Mock(status=200)
            response.getheader.return_value = "text/plain; version=0.0.4"
            response.read.return_value = fixture_text().encode()
            connection = mock.Mock()
            connection.getresponse.return_value = response
            with mock.patch.object(metrics, "invocation", side_effect=[(A, "10"), (B, "11")]), \
                 mock.patch.object(metrics.http.client, "HTTPConnection", return_value=connection) as http:
                with self.assertRaises(metrics.Refused):
                    metrics.scrape(token)
            http.assert_called_once_with("127.0.0.1", 3000, timeout=5)
            connection.request.assert_called_once_with(
                "GET", "/metrics", headers={"Authorization": "Bearer " + TOKEN.decode(),
                                             "Connection": "close"})
            connection.close.assert_called_once()

    def test_units_limit_secret_and_network_access(self):
        unit = (OPS / "tor-rust-metrics.service").read_text()
        timer = (OPS / "tor-rust-metrics.timer").read_text()
        for value in ("DynamicUser=yes", "StateDirectoryMode=0700",
                      "LoadCredential=metrics.token:/etc/tor/tor-rust-metrics.token",
                      "IPAddressDeny=any", "IPAddressAllow=127.0.0.1/32",
                      "ProtectSystem=strict", "NoNewPrivileges=yes"):
            self.assertIn(value, unit)
        self.assertNotIn("tor-app.env", unit)
        self.assertNotIn("tor-runtime.env", unit)
        self.assertNotIn("Requires=tor-web", unit)
        self.assertIn("OnCalendar=*-*-* *:*:00 UTC", timer)


class SetupTests(unittest.TestCase):
    def test_missing_settings_are_added_without_changing_original_lines(self):
        originals = {prepare.APP: b"# comment\nDATABASE_URL=private"}
        result, token = prepare.plan(originals, generate=lambda: TOKEN)
        self.assertEqual(token, TOKEN)
        self.assertEqual(result[prepare.APP], originals[prepare.APP] + b"\n"
                         b"TOR_ADMISSION_MODE=observe\nTOR_METRICS_TOKEN=" + TOKEN + b"\n")
        retry, same = prepare.plan(result, token)
        self.assertEqual(retry, result)
        self.assertEqual(same, token)

    def test_existing_runtime_assignments_and_token_are_preserved(self):
        originals = {prepare.APP: b"DATABASE_URL=private\n",
                     prepare.RUNTIME: b"# keep\nTOR_ADMISSION_MODE=off\n"
                                      b"TOR_METRICS_TOKEN=" + TOKEN + b"\n"}
        result, token = prepare.plan(originals)
        self.assertEqual(result[prepare.APP], originals[prepare.APP])
        self.assertEqual(result[prepare.RUNTIME], originals[prepare.RUNTIME].replace(
            b"TOR_ADMISSION_MODE=off", b"TOR_ADMISSION_MODE=observe"))
        self.assertEqual(token, TOKEN)

    def test_enforce_duplicate_and_conflicting_token_are_refused(self):
        for originals, saved in (
            ({prepare.APP: b"TOR_ADMISSION_MODE=enforce\n"}, None),
            ({prepare.APP: b"TOR_ADMISSION_MODE=off\n", prepare.RUNTIME:
              b"TOR_ADMISSION_MODE=observe\n"}, None),
            ({prepare.APP: b"TOR_METRICS_TOKEN=" + TOKEN + b"\n"}, OLD_TOKEN),
            ({prepare.APP: b"TOR_METRICS_TOKEN=weak\n"}, None),
        ):
            with self.subTest(originals=originals), self.assertRaises(prepare.Refused):
                prepare.plan(originals, saved)

    def test_automatic_plan_preserves_operator_modes_and_token(self):
        for mode in (b"off", b"observe", b"enforce"):
            with self.subTest(mode=mode):
                originals = {prepare.APP: b"DATABASE_URL=private\n",
                             prepare.RUNTIME: b"# preserve\nTOR_ADMISSION_MODE=" + mode
                                              + b"\nTOR_METRICS_TOKEN=" + TOKEN + b"\n"}
                result, token = prepare.plan(originals, TOKEN, automatic=True)
                self.assertEqual(result, originals)
                self.assertEqual(token, TOKEN)
        originals = {prepare.APP: b"DATABASE_URL=private\n"}
        result, token = prepare.plan(originals, generate=lambda: TOKEN, automatic=True)
        self.assertEqual(token, TOKEN)
        self.assertEqual(result[prepare.APP], originals[prepare.APP]
                         + b"TOR_ADMISSION_MODE=observe\nTOR_METRICS_TOKEN=" + TOKEN + b"\n")
        with self.assertRaises(prepare.Refused):
            prepare.plan(result, OLD_TOKEN, automatic=True)

    def test_signed_hooks_preserve_single_web_restart(self):
        shell = (ROOT / "ops/go-live-postgres-vps.sh").read_text()
        pre = shell.split("# TOR_RUST_METRICS_AUTO_PREPARE_BEGIN", 1)[1].split(
            "# TOR_RUST_METRICS_AUTO_PREPARE_END", 1)[0]
        post = shell.split("# TOR_RUST_METRICS_AUTO_START_BEGIN", 1)[1].split(
            "# TOR_RUST_METRICS_AUTO_START_END", 1)[0]
        self.assertIn('if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 && '
                      '$forward_release == 1 && $recovery == 0 ]]; then', pre)
        self.assertIn('validate_runtime_configuration "$secret_dir" "$dropin_dir" diagnostic', pre)
        self.assertIn('if [[ $rust_metrics_prepared == 1 ]]; then', post)
        self.assertIn("systemctl enable --now tor-rust-metrics.timer", post)
        self.assertIn("systemctl start tor-rust-metrics.service", post)
        self.assertIn("TOR_RUST_METRICS_SETUP_INCOMPLETE stage=start", post)
        self.assertNotIn("systemctl restart", pre + post)
        self.assertLess(shell.index("# TOR_RUST_METRICS_AUTO_PREPARE_END"),
                        shell.index("\nsystemctl restart tor-web.service\n"))
        self.assertLess(shell.index('mv -fT "$pg_active_tmp" "$pg_active_marker"'),
                        shell.index("# TOR_RUST_METRICS_AUTO_START_BEGIN"))

    def test_signed_upgrade_restores_previous_files_on_validation_failure(self):
        candidate = Path("/opt/tor/releases/" + "a" * 40 + "/go-live-postgres-vps.sh")
        active = Path("/opt/tor/releases/" + "b" * 40 + "/go-live-postgres-vps.sh")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            config, scripts, units, source = (root / n for n in ("etc", "lib", "units", "source"))
            for path in (config, scripts, units, source):
                path.mkdir()
            env = config / prepare.APP
            credential = config / "token"
            original = b"# unchanged\nDATABASE_URL=private\nTOR_ADMISSION_MODE=off\nTOR_METRICS_TOKEN=" + TOKEN + b"\n"
            env.write_bytes(original)
            env.chmod(0o600)
            credential.write_bytes(TOKEN + b"\n")
            credential.chmod(0o600)
            files = [(source / "rust-metrics.py", scripts / "collector.py", 0o755),
                     (source / "tor-rust-metrics.service", units / "tor-rust-metrics.service", 0o644),
                     (source / "tor-rust-metrics.timer", units / "tor-rust-metrics.timer", 0o644)]
            for origin, target, mode in files:
                origin.write_bytes(b"new " + origin.name.encode())
                target.write_bytes(b"old " + origin.name.encode())
                target.chmod(mode)
            def local_trust(path, **kwargs):
                return mock.Mock() if path == candidate else path.lstat()
            with mock.patch.multiple(prepare, ROOT=config, SCRIPTS=scripts,
                                     UNITS=units, TOKEN_FILE=credential,
                                     trusted=local_trust, parent_chain=lambda path: None,
                                     runtime_guard=lambda: active), \
                 mock.patch.object(prepare, "validate") as guard, \
                 mock.patch.object(prepare.subprocess, "run") as verify:
                verify.return_value.returncode = 1
                with self.assertRaises(prepare.Refused):
                    prepare.install(source, automatic=True, candidate=candidate)
                for origin, target, mode in files:
                    self.assertEqual(target.read_bytes(), b"old " + origin.name.encode())
                    self.assertEqual(target.stat().st_mode & 0o777, mode)
                verify.return_value.returncode = 0
                guard.side_effect = [None, None, None, prepare.Refused("runtime_guard_refused")]
                with self.assertRaises(prepare.Refused):
                    prepare.install(source, automatic=True, candidate=candidate)
                for origin, target, _mode in files:
                    self.assertEqual(target.read_bytes(), b"old " + origin.name.encode())
                guard.side_effect = None
                guard.reset_mock()
                prepare.install(source, automatic=True, candidate=candidate)
                self.assertEqual(guard.call_args_list, [mock.call(active), mock.call(candidate),
                                                        mock.call(active), mock.call(candidate)])
                for origin, target, _mode in files:
                    self.assertEqual(target.read_bytes(), origin.read_bytes())
                before = [p.stat().st_ino for p in (env, credential, *(f[1] for f in files))]
                prepare.install(source, automatic=True, candidate=candidate)
                self.assertEqual([p.stat().st_ino for p in (env, credential, *(f[1] for f in files))],
                                 before)
                self.assertEqual(env.read_bytes(), original)
                self.assertEqual(credential.read_bytes(), TOKEN + b"\n")

    def test_stage_does_not_restart_or_enable_any_service(self):
        source = (OPS / "prepare-rust-metrics.py").read_text()
        self.assertIn('sys.argv[1:] == ["--stage"]', source)
        self.assertIn('str(script), "--check-runtime"', source)
        self.assertIn("LOCK = Path", source)
        self.assertIn("flock", source)
        self.assertNotIn('"restart"', source)
        self.assertNotIn('"enable"', source)
        self.assertNotIn("shell=True", source)
        self.assertIn("timer_started=false", source)


if __name__ == "__main__":
    unittest.main()
