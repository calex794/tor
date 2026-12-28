"""Exercise the actual go-live rollback hook with fake services, no VPS."""

from pathlib import Path
import os
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SOURCE = (ROOT / "ops/go-live-postgres-vps.sh").read_text(encoding="utf-8")
OLD_SHA = "a" * 40
NEW_SHA = "b" * 40


def actual_undo_function():
    start = SOURCE.index("undo() {\n")
    end = SOURCE.index("\ntrap undo ERR", start)
    return SOURCE[start:end]


def actual_policy_guard():
    start = "# TOR_AUTH_READ_ROLLBACK_GUARD_BEGIN\n"
    end = "# TOR_AUTH_READ_ROLLBACK_GUARD_END"
    return SOURCE.split(start, 1)[1].split(end, 1)[0]


def executable(path, content):
    path.write_text(content, encoding="utf-8")
    path.chmod(0o755)


class OneClickGoLiveRollbackTests(unittest.TestCase):
    def exercise(self, mode, recovery=False, fence="closed", switched=True, stop_fails=False):
        with tempfile.TemporaryDirectory(prefix="tor-go-live-rollback-") as tmp:
            root = Path(tmp) / "opt/tor"
            old = root / "releases" / OLD_SHA
            candidate = root / "releases" / NEW_SHA
            old.mkdir(parents=True)
            candidate.mkdir()
            executable(old / "tor-web", "#!/bin/sh\nexit 0\n")
            executable(candidate / "tor-web", "#!/bin/sh\nexit 0\n")
            current = root / "current"
            current.symlink_to(candidate if switched else old)
            dropin = Path(tmp) / "service.conf"
            dropin.write_text("new\n", encoding="utf-8")
            bin_dir = Path(tmp) / "bin"
            bin_dir.mkdir()
            executable(bin_dir / "systemctl", """#!/usr/bin/env bash
printf 'SYSTEMCTL %s\n' "$*" >&2
if [[ "$1" == is-active ]]; then
  [[ "$TOR_TEST_MODE" == success ]] || exit 1
elif [[ "$1" == show ]]; then
  echo 'ActiveState=failed'
elif [[ "$1" == stop && "$TOR_TEST_STOP_FAILS" == 1 ]]; then
  exit 1
fi
exit 0
""")
            executable(bin_dir / "runuser", """#!/usr/bin/env bash
# Reject a query against any database other than the intended local catalog.
[[ "$*" == *"postgres -- timeout 8s psql -X -w -v ON_ERROR_STOP=1 -h /var/run/postgresql -p 5432 -d tor -Atqc"* ]] || exit 98
[[ "$*" == *"pg_catalog.to_regclass('public.books')"* ]] || exit 98
[[ "$*" == *"books_guest_read_rollout_closed"* ]] || exit 98
[[ "$*" == *"c.convalidated AND c.conenforced"* ]] || exit 98
[[ "$*" == *"pg_catalog.pg_get_expr(c.conbin,c.conrelid)"* ]] || exit 98
[[ "$*" == *"(guest_read_mode = ''open''::text)"* ]] || exit 98
case "$TOR_TEST_FENCE" in
  closed) printf 't\\n' ;;
  absent|unvalidated|unenforced|wrong) printf 'f\\n' ;;
  malformed) printf 't extra\\n' ;;
  unavailable) exit 7 ;;
  *) exit 98 ;;
esac
""")
            executable(bin_dir / "curl", """#!/usr/bin/env bash
[[ "$TOR_TEST_MODE" == success ]] || exit 7
printf 'ok\n'
""")
            undo = actual_undo_function().replace("/opt/tor", str(root))
            undo = undo.replace("for attempt in $(seq 1 15)", "for attempt in $(seq 1 1)")
            undo = undo.replace("sleep 1", ":")
            run = Path(tmp) / "try.sh"
            executable(run, "\n".join([
                "#!/usr/bin/env bash",
                "set -Eeuo pipefail",
                "old_target=" + str(old),
                "dropin=" + str(dropin),
                'backup_dropin=""',
                "switched=" + ("1" if switched else "0"),
                "recovery=" + ("1" if recovery else "0"),
                actual_policy_guard(),
                undo,
                "undo",
            ]) + "\n")
            syntax = subprocess.run(["bash", "-n", str(run)], capture_output=True, text=True)
            self.assertEqual(syntax.returncode, 0, syntax.stderr)
            env = os.environ.copy()
            env.update({
                "PATH": str(bin_dir) + ":" + env.get("PATH", ""),
                "TOR_TEST_MODE": mode,
                "TOR_TEST_FENCE": fence,
                "TOR_TEST_STOP_FAILS": "1" if stop_fails else "0",
            })
            result = subprocess.run(
                ["bash", str(run)], env=env, text=True,
                capture_output=True, timeout=8,
            )
            return result, current.resolve(), old

    def test_previous_binary_and_https_confirm_rollback(self):
        result, active, old = self.exercise("success")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(active, old)
        self.assertIn("ROLLBACK_VERIFIED:", result.stderr)
        self.assertNotIn("ROLLBACK_UNVERIFIED:", result.stderr)

    def test_failed_previous_service_never_claims_rollback(self):
        result, active, old = self.exercise("dead")
        self.assertEqual(active, old)
        self.assertIn("ROLLBACK_UNVERIFIED:", result.stderr)
        self.assertNotIn("ROLLBACK_VERIFIED:", result.stderr)
        self.assertIn("TOR_ROLLBACK_SERVICE_STOPPED", result.stderr)
        self.assertIn("SYSTEMCTL stop tor-web.service", result.stderr)

    def test_failed_outage_recovery_restores_pointer_without_restarting_broken_old_binary(self):
        result, active, old = self.exercise("dead", recovery=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(active, old)
        self.assertIn("ROLLBACK_UNVERIFIED:", result.stderr)
        self.assertIn("SYSTEMCTL stop tor-web.service", result.stderr)
        self.assertNotIn("SYSTEMCTL restart tor-web.service", result.stderr)
        self.assertNotIn("ROLLBACK_VERIFIED:", result.stderr)


    def test_absent_or_unverifiable_open_only_fence_never_restarts_old_binary(self):
        for fence in ("absent", "unvalidated", "unenforced", "wrong", "malformed", "unavailable"):
            with self.subTest(fence=fence):
                result, active, old = self.exercise("success", fence=fence)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(active.name, NEW_SHA)
                self.assertNotEqual(active, old)
                self.assertIn("refusing automatic rollback", result.stderr)
                self.assertIn("SYSTEMCTL stop tor-web.service", result.stderr)
                self.assertNotIn("SYSTEMCTL restart", result.stderr)
                self.assertNotIn("ROLLBACK_VERIFIED:", result.stderr)

    def test_recovery_or_pre_switch_error_still_fails_closed(self):
        for switched in (False, True):
            with self.subTest(switched=switched):
                result, active, _ = self.exercise(
                    "dead", recovery=True, fence="absent", switched=switched)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(active.name, NEW_SHA if switched else OLD_SHA)
                self.assertIn("SYSTEMCTL stop tor-web.service", result.stderr)
                self.assertNotIn("SYSTEMCTL restart", result.stderr)

    def test_stop_failure_is_not_reported_as_stopped(self):
        result, active, _ = self.exercise("success", fence="unavailable", stop_fails=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(active.name, NEW_SHA)
        self.assertIn("TOR_ROLLBACK_STOP_FAILED", result.stderr)
        self.assertNotIn("TOR_ROLLBACK_SERVICE_STOPPED", result.stderr)
        self.assertNotIn("SYSTEMCTL restart", result.stderr)


if __name__ == "__main__":
    unittest.main()
