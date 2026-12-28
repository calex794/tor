"""Release entrypoint acceptance: no-input update, safe maintenance and exact pinning."""
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2] / ".github/workflows"
ENGINE = (ROOT / "tor-one-click-release.yml").read_text(encoding="utf-8")
UPDATE = (ROOT / "tor-update-site.yml").read_text(encoding="utf-8")
MAINTENANCE = (ROOT / "tor-release-maintenance.yml").read_text(encoding="utf-8")
SHA = "a" * 40


class ReleaseEntrypoints(unittest.TestCase):
    def test_manual_main_only_and_shared_engine(self):
        self.assertIn('name: "TOR — Обслуживание VPS"', MAINTENANCE)
        for caller in (UPDATE, MAINTENANCE):
            self.assertIn("on:\n  workflow_dispatch:\n", caller)
            self.assertIn("uses: ./.github/workflows/tor-one-click-release.yml", caller)
            self.assertIn("github.event_name == 'workflow_dispatch'", caller)
            self.assertIn("github.ref == 'refs/heads/main'", caller)
            self.assertIn("github.repository == 'calex794/tor'", caller)
            self.assertNotIn("\n  push:", caller)
            self.assertNotIn("\n  pull_request:", caller)
            self.assertNotIn("    runs-on:", caller)
            self.assertNotIn("    steps:", caller)
            self.assertNotIn("secrets: inherit", caller)
            secret_block = caller.split("    secrets:\n", 1)[1].split("    with:\n", 1)[0]
            expected = (
                "      TOR_DEPLOY_SSH_KEY: ${{ secrets.TOR_DEPLOY_SSH_KEY }}\n"
                "      TOR_DEPLOY_KNOWN_HOSTS: ${{ secrets.TOR_DEPLOY_KNOWN_HOSTS }}\n"
            )
            if caller == UPDATE:
                expected += "      IPINFO_TOKEN: ${{ secrets.IPINFO_TOKEN }}\n"
            self.assertEqual(secret_block, expected)
        self.assertIn("      IPINFO_TOKEN:\n        required: false\n", ENGINE)
        self.assertIn("github.repository == 'calex794/tor'", ENGINE)
        self.assertIn("environment: tor-staging", ENGINE)
        self.assertIn("  workflow_call:\n    secrets:\n", ENGINE)
        for name in ("TOR_DEPLOY_SSH_KEY", "TOR_DEPLOY_KNOWN_HOSTS"):
            self.assertIn(f"      {name}:\n        required: true\n", ENGINE)
        self.assertNotIn("secrets: inherit", ENGINE)
        self.assertIn("TOR_DEPLOY_SSH_KEY: ${{ secrets.TOR_DEPLOY_SSH_KEY }}", ENGINE)
        self.assertIn("TOR_DEPLOY_KNOWN_HOSTS: ${{ secrets.TOR_DEPLOY_KNOWN_HOSTS }}", ENGINE)

    def test_update_has_optional_exact_sha_guard_and_activates(self):
        self.assertIn("    inputs:\n      expected_sha:", UPDATE)
        self.assertIn("release_sha: ${{ inputs.expected_sha || github.sha }}", UPDATE)
        for mode in ("stage_only", "prepare_v2", "export_v2"):
            self.assertIn(f"{mode}: false", UPDATE)
        self.assertIn("release_sha: ${{ inputs.release_sha }}", MAINTENANCE)
        self.assertIn("type: choice", MAINTENANCE)
        for flag, choice in (("stage_only", "stage"), ("prepare_v2", "prepare-v2"),
                             ("export_v2", "export-v2")):
            self.assertIn(flag + ": ${{ inputs.mode == '" + choice + "' }}", MAINTENANCE)
        self.assertIn("DISPATCH_SHA: ${{ github.sha }}", ENGINE)
        self.assertIn("CALLER_WORKFLOW: ${{ github.workflow_ref }}", ENGINE)

    def test_secret_preflight_checks_presence_without_disclosure(self):
        name = 'name: "Проверить наличие секретов выпуска"'
        self.assertLess(ENGINE.index(name), ENGINE.index("check_one_click_release_ci.py"))
        self.assertLess(ENGINE.index(name), ENGINE.index("Установить SSH"))
        block = ENGINE.split(name, 1)[1].split("\n      - name:", 1)[0]
        self.assertIn("HAS_RELEASE_SSH_KEY: ${{ secrets.TOR_DEPLOY_SSH_KEY != '' }}", block)
        self.assertIn("HAS_RELEASE_KNOWN_HOSTS: ${{ secrets.TOR_DEPLOY_KNOWN_HOSTS != '' }}", block)
        self.assertNotIn("TOR_DEPLOY_SSH_KEY: ${{", block)
        self.assertNotIn("TOR_DEPLOY_KNOWN_HOSTS: ${{", block)
        script = block.split("        run: |\n", 1)[1]
        key = "true"
        hosts = "true"
        cases = [
            ("false", key, hosts, True, ()),
            ("false", "false", hosts, False, ("TOR_DEPLOY_SSH_KEY",)),
            ("false", key, "false", False, ("TOR_DEPLOY_KNOWN_HOSTS",)),
            ("false", "false", "false", False, ("TOR_DEPLOY_SSH_KEY", "TOR_DEPLOY_KNOWN_HOSTS")),
            ("true", key, "false", True, ()),
            ("true", "false", "false", False, ("TOR_DEPLOY_SSH_KEY",)),
            ("false", "", "", False, ("TOR_DEPLOY_SSH_KEY", "TOR_DEPLOY_KNOWN_HOSTS")),
        ]
        for export, ssh_key, known_hosts, accepted, missing in cases:
            with self.subTest(export=export, missing=missing):
                env = {"PATH": "/usr/bin:/bin", "EXPORT_V2": export,
                       "HAS_RELEASE_SSH_KEY": ssh_key, "HAS_RELEASE_KNOWN_HOSTS": known_hosts}
                result = subprocess.run(["bash", "-c", script], env=env,
                                        capture_output=True, text=True, timeout=5)
                self.assertEqual(result.returncode == 0, accepted, result.stderr)
                output = result.stdout + result.stderr
                for secret_name in ("TOR_DEPLOY_SSH_KEY", "TOR_DEPLOY_KNOWN_HOSTS"):
                    self.assertEqual(secret_name in output, secret_name in missing)
                self.assertEqual(len(output.splitlines()), len(missing))
                for secret_name in missing:
                    self.assertIn(f"::error::Missing required release secret {secret_name}", output)

    def test_actual_shell_preflight_rejects_accidental_activation(self):
        block = ENGINE.split('name: "Проверить сервер и выбранную ветку"', 1)[1]
        script = block.split("        run: |\n", 1)[1].split("\n      - name:", 1)[0]
        update = "tor-update-site.yml"
        maintenance = "tor-release-maintenance.yml"
        older = "b" * 40
        cases = [
            (update, SHA, "false:false:false", True),
            (update, older, "false:false:false", False),
            (update, SHA, "true:false:false", False),
            (maintenance, SHA, "false:false:false", False),
            (maintenance, older, "true:false:false", True),
            (maintenance, older, "false:true:false", True),
            (maintenance, older, "false:false:true", True),
            (maintenance, SHA, "true:true:false", False),
            ("unexpected.yml", SHA, "false:false:false", False),
        ]
        for caller, candidate, modes, accepted in cases:
            with self.subTest(caller=caller, candidate=candidate, modes=modes), tempfile.TemporaryDirectory() as tmp:
                stage, prepare, export = modes.split(":")
                env = {
                    "PATH": "/usr/bin:/bin",
                    "GITHUB_REPOSITORY": "calex794/tor",
                    "GITHUB_ENV": str(Path(tmp) / "env"),
                    "CALLER_WORKFLOW": f"calex794/tor/.github/workflows/{caller}@refs/heads/main",
                    "DISPATCH_SHA": SHA, "TARGET_SHA": candidate,
                    "STAGE_ONLY": stage, "PREPARE_V2": prepare, "EXPORT_V2": export,
                    "TOR_DEPLOY_HOST": "example.invalid", "TOR_DEPLOY_USER": "tor-deploy",
                }
                result = subprocess.run(["bash", "-c", script], env=env,
                                        capture_output=True, text=True, timeout=5)
                self.assertEqual(result.returncode == 0, accepted, result.stderr)


if __name__ == "__main__":
    unittest.main()
