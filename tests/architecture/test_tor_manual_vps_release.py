"""Ensure retired TOR staging workflow cannot deploy; test extracted legacy script."""

from pathlib import Path
import os
import re
import subprocess
import textwrap
import unittest


ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = (ROOT / ".github/workflows/tor-vps-staging.yml").read_text(
    encoding="utf-8"
)
START = "      - name: Validate target and explicit installation approval\n        run: |\n"
END = "      - uses: actions/checkout@v4\n"
GOOD_SHA = "a" * 40
OTHER_SHA = "b" * 40


def approval_shell() -> str:
    """Test the exact script deployed in the workflow, not a reimplementation."""
    if WORKFLOW.count(START) != 1:
        raise AssertionError("missing or duplicate release approval step")
    body = WORKFLOW.split(START, 1)[1].split(END, 1)[0]
    return textwrap.dedent(body)


def run_approval(install: bool, confirmation: str, sha: str = GOOD_SHA):
    env = os.environ.copy()
    env.update({
        "TARGET_SHA": sha,
        "AUTO_INSTALL": "true" if install else "false",
        "INSTALL_CONFIRM_SHA": confirmation,
        "TOR_DEPLOY_HOST": "localhost",
        "TOR_DEPLOY_USER": "tor-deploy",
        "TOR_DEPLOY_SSH_KEY": "fake-key-for-local-test",
        "TOR_DEPLOY_KNOWN_HOSTS": "fake-host-for-local-test",
    })
    return subprocess.run(
        ["bash", "-euo", "pipefail", "-c", approval_shell()],
        capture_output=True,
        text=True,
        env=env,
        timeout=5,
    )


class ManualVpsReleaseTests(unittest.TestCase):
    def test_legacy_job_is_permanently_inert_even_on_manual_dispatch(self):
        # The retired workflow is kept only to exercise the old shell rollback
        # behavior. It must never reach SSH or receive environment secrets.
        self.assertIn("on:\n  workflow_dispatch:", WORKFLOW)
        self.assertNotIn("  workflow_run:", WORKFLOW)
        self.assertNotIn("  push:", WORKFLOW)
        self.assertNotIn("TOR_AUTO_DEPLOY", WORKFLOW)
        self.assertIn("\n  stage:\n", WORKFLOW)
        self.assertIn("    if: ${{ false }}", WORKFLOW)
        self.assertNotIn(
            "if: github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main'",
            WORKFLOW,
        )
        self.assertIn("TARGET_SHA: ${{ github.sha }}", WORKFLOW)
        self.assertIn("AUTO_INSTALL: ${{ inputs.install }}", WORKFLOW)
        self.assertIn("INSTALL_CONFIRM_SHA: ${{ inputs.confirm_sha }}", WORKFLOW)


    def test_retired_workflow_has_no_other_runnable_jobs(self):
        jobs_source = WORKFLOW.split("\njobs:\n", 1)[1]
        job_keys = re.findall(r"^  ([A-Za-z0-9_-]+):$", jobs_source, re.MULTILINE)
        self.assertEqual(job_keys, ["stage"])
        self.assertEqual(WORKFLOW.count("    if: ${{ false }}"), 1)

    def test_only_expected_release_workflows_reference_deploy_secrets(self):
        workflows = ROOT / ".github/workflows"
        candidates = {
            path.name for path in workflows.glob("*.yml")
            if (
                "TOR_DEPLOY_SSH_KEY" in path.read_text(encoding="utf-8")
                or "environment: tor-staging" in path.read_text(encoding="utf-8")
            )
        }
        self.assertEqual(candidates, {
            "tor-one-click-release.yml",
            "tor-vps-staging.yml",
            "tor-update-site.yml",
            "tor-release-maintenance.yml",
        })
        for name in ("tor-update-site.yml", "tor-release-maintenance.yml"):
            caller = (workflows / name).read_text(encoding="utf-8")
            self.assertIn("uses: ./.github/workflows/tor-one-click-release.yml", caller)
            self.assertNotIn("environment: tor-staging", caller)
            self.assertNotIn("    runs-on:", caller)
            self.assertNotIn("    steps:", caller)
            self.assertNotIn("secrets: inherit", caller)
            secret_block = caller.split("    secrets:\n", 1)[1].split("    with:\n", 1)[0]
            expected = (
                "      TOR_DEPLOY_SSH_KEY: ${{ secrets.TOR_DEPLOY_SSH_KEY }}\n"
                "      TOR_DEPLOY_KNOWN_HOSTS: ${{ secrets.TOR_DEPLOY_KNOWN_HOSTS }}\n"
            )
            if name == "tor-update-site.yml":
                expected += "      IPINFO_TOKEN: ${{ secrets.IPINFO_TOKEN }}\n"
            self.assertEqual(secret_block, expected)
        self.assertEqual({
            path.name for path in workflows.glob("*.yml")
            if "IPINFO_TOKEN" in path.read_text(encoding="utf-8")
        }, {"tor-update-site.yml", "tor-one-click-release.yml"})
        active = (workflows / "tor-one-click-release.yml").read_text(encoding="utf-8")
        self.assertIn("check_one_click_release_ci.py", active)
        self.assertIn("sudo -n /usr/local/sbin/tor-one-click-release", active)
        self.assertIn("    if: ${{ false }}", WORKFLOW)

    def test_verification_precedes_checkout_and_transfer(self):
        self.assertLess(
            WORKFLOW.index(START),
            WORKFLOW.index("      - uses: actions/checkout@v4"),
        )
        self.assertLess(
            WORKFLOW.index("Validate target and explicit installation approval"),
            WORKFLOW.index("Transfer verified production binaries"),
        )
        self.assertIn("Verify current main is the selected release", WORKFLOW)
        self.assertIn("Refuse obsolete main release before switching active binary", WORKFLOW)

    def test_stage_without_confirmation_is_allowed(self):
        result = run_approval(False, "")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_stage_with_confirmation_is_refused(self):
        result = run_approval(False, GOOD_SHA)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("REFUSE_STAGE:", result.stderr)

    def test_install_with_exact_current_sha_is_allowed(self):
        result = run_approval(True, GOOD_SHA)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_install_with_mismatched_or_partial_sha_is_refused(self):
        for confirmation in ("", OTHER_SHA, GOOD_SHA[:12], GOOD_SHA + "0"):
            with self.subTest(confirmation=confirmation):
                result = run_approval(True, confirmation)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("REFUSE_INSTALL:", result.stderr)

    def test_invalid_target_sha_is_refused_even_for_staging(self):
        for sha in ("not-a-sha", "A" * 40, "a" * 39):
            with self.subTest(sha=sha):
                self.assertNotEqual(run_approval(False, "", sha).returncode, 0)


if __name__ == "__main__":
    unittest.main()
