"""Exercise the actual release lock guards and isolated rebuild shell blocks.

Cargo, transport and runtime smoke are controlled stubs in this fixture.
Real executable startup, companion smoke and archive roundtrip are separate CI proofs.
"""

import hashlib
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[2]
PROFILES = {
    "production": (
        "tor-one-click-release.yml",
        "Проверить исходники и получить артефакт проверенного CI",
        [
            "build --locked --release -p tor-web --features s3-covers,s3-free,s3-paid,s3-chapter-import",
            "build --release --locked -p tor-migrations --bin tor-migrate",
            "build --release --locked -p tor-observability --bin tor-trace-store",
            "build --release --locked -p tor-security --bin tor-security",
        ],
    ),
    "s3-free": (
        "tor-s3-candidate-build.yml",
        "Compile S3-enabled TOR without paid or runtime opt-in",
        [
            "build --release --locked -p tor-web --features s3-free,s3-chapter-import,s3-covers",
        ],
    ),
}
LOCK = b"# fixture lockfile\nversion = 4\n"
REBUILD = "Резервный путь: собрать и проверить production-бинарники"
READY = "Проверить точный комплект и контрольные суммы"
SECURITY = "Собрать отдельный комплект TOR Security Intelligence"
COMPANIONS = 'bash "$RUNNER_TEMP/tor-release-control/tools/build_tor_release_companions.sh"'



def build_block(workflow, name):
    body = (ROOT / ".github/workflows" / workflow).read_text()
    anchor = f'      - name: "{name}"'
    if anchor not in body:
        anchor = f"      - name: {name}"
    step = body.split(anchor + "\n", 1)[1].split("\n      - name:", 1)[0]
    return textwrap.dedent(step.split("        run: |\n", 1)[1])


def production_blocks(workflow, name, *, reuse=False):
    """Include actual post-cutover packaging without any SSH or activation."""
    return "\n".join((build_block(workflow, name),
                       "" if reuse else build_block(workflow, REBUILD),
                       build_block(workflow, READY),
                       build_block(workflow, SECURITY)))


class LockedReleaseBuildTests(unittest.TestCase):
    def exercise(self, profile, mode, *, reuse=False):
        workflow, name, expected = PROFILES[profile]
        if reuse:
            self.assertEqual(profile, "production")
            expected = []
        with tempfile.TemporaryDirectory(prefix="tor-lock-release-") as directory:
            root = Path(directory)
            repo = root / "repo"
            repo.mkdir()
            temp = root / "runner"
            temp.mkdir()
            bin_dir = root / "bin"
            bin_dir.mkdir()
            calls = root / "cargo.calls"

            def git(*args):
                subprocess.run(
                    ["git", "-C", str(repo), *args],
                    capture_output=True, check=True,
                )

            git("init", "-q")
            git("config", "user.name", "Lock fixture")
            git("config", "user.email", "fixture@example.invalid")
            (repo / "tools").mkdir()
            ops = repo / "ops/security"
            ops.mkdir(parents=True)
            for entry in ("refresh-mmdb.sh", "report.sh", "tor-security-geo.service",
                          "tor-security-geo.timer", "tor-security-report.service",
                          "tor-security-report.timer"):
                (ops / entry).write_text("fixture")
            (repo / "tools/check_feature_layout.py").write_text("pass\n")
            (repo / "tools/build_tor_production_web.sh").write_bytes(
                (ROOT / "tools/build_tor_production_web.sh").read_bytes())
            (repo / "tools/test_tor_production_web_startup.sh").write_text("set -eu\ntest -x target/release/tor-web\n")
            control = temp / "tor-release-control/tools"
            control.mkdir(parents=True)
            (control / "build_tor_release_companions.sh").write_bytes(
                (ROOT / "tools/build_tor_release_companions.sh").read_bytes())
            # Transport verification itself is covered by test_release_ci_artifact.
            # Stub its boundary here, so the real shell lock checks are exercised
            # even when using prebuilt artifacts without invoking cargo.
            (control / "release_ci_artifact.py").write_text(
                "import os, pathlib, sys\n"
                "assert sys.argv[1] in ('fetch', 'verify-web', 'verify-security')\n"
                "if sys.argv[1] == 'fetch' and os.environ.get('REUSE') == '1':\n"
                "    root = pathlib.Path('target/release')\n"
                "    root.mkdir(parents=True)\n"
                "    for name in ('tor-web', 'tor-migrate', 'tor-trace-store', 'tor-security'):\n"
                "        path = root / name\n"
                "        path.write_text('fixture prebuilt binary')\n"
                "        path.chmod(0o755)\n"
                "    if os.environ.get('LOCK_MODE') == 'tamper':\n"
                "        with open('Cargo.lock', 'ab') as lock: lock.write(b'# tampered')\n"
                "if sys.argv[1] == 'verify-web':\n"
                "    assert all(pathlib.Path('target/release', n).is_file() for n in "
                "('tor-web', 'tor-migrate', 'tor-trace-store', 'tor-security'))\n"
                "if sys.argv[1] == 'verify-security':\n"
                "    stage = pathlib.Path(sys.argv[sys.argv.index('--directory') + 1])\n"
                "    assert (stage / 'tor-security').read_bytes() == "
                "pathlib.Path('target/release/tor-security').read_bytes()\n")
            lock = repo / "Cargo.lock"
            if mode != "untracked":
                lock.write_bytes(b"" if mode == "empty" else LOCK)
            git("add", ".")
            git("commit", "-qm", "fixture")
            if mode == "missing":
                lock.unlink()
            elif mode == "untracked":
                lock.write_bytes(LOCK)
            elif mode in ("dirty", "staged"):
                lock.write_bytes(LOCK + b"# modified\n")
                if mode == "staged":
                    git("add", "Cargo.lock")

            cargo = bin_dir / "cargo"
            cargo.write_text(
                '#!/bin/bash\n'
                'set -eu\n'
                'printf "%s\\n" "$*" >> "$BUILD_CALLS"\n'
                'test "$1" = build && { [[ "$2:$3" == --release:--locked ]] || '
                '[[ "$2:$3" == --locked:--release ]]; }\n'
                'if [[ "$LOCK_MODE" == stale ]]; then exit 101; fi\n'
                'case "$5" in\n'
                '  tor-web) name=tor-web ;;\n'
                '  tor-migrations) name=tor-migrate ;;\n'
                '  tor-observability) name=tor-trace-store ;;\n'
                '  tor-security) name=tor-security ;;\n'
                '  *) exit 2 ;;\n'
                'esac\n'
                'mkdir -p target/release\n'
                'printf "%s\\n" "#!/bin/bash" '
                "'if [[ \"${1:-}\" == --release-sha ]]; then' "
                '"  echo ${TOR_BUILD_SHA:-unknown}" '
                "'elif [[ \"${1:-}\" == --release-build-time ]]; then' "
                '"  echo ${TOR_BUILD_STARTED_AT:-unknown}" '
                "'else' "
                '"  echo TOR_RELEASE_CAPABILITIES s3-covers=true s3-free=true s3-paid=true s3-chapter-import=true" '
                "'fi' "
                '> "target/release/$name"\n'
                'if [[ "$name" == tor-migrate ]]; then\n'
                '  printf "%s\\n" "#!/bin/bash" "echo TOR_SQLX_APPLIED_OK 354/354" > "target/release/$name"\n'
                'elif [[ "$name" == tor-trace-store ]]; then\n'
                '  printf "%s\\n" "#!/bin/bash" "echo retained=0 matches=0 shown=0 expired=0 capacity_evicted=0" > "target/release/$name"\n'
                'elif [[ "$name" == tor-security ]]; then\n'
                '  count=1; if [[ "$LOCK_MODE" == bad_report ]]; then count=0; fi\n'
                '  cat > "target/release/$name" <<EOF\n'
                '#!/bin/bash\n'
                '[[ "\\$1" == edge && -s "\\$3" ]] || exit 2\n'
                'echo \'{"schema":"tor.edge_report.v2","requests":$count,'
                '"invalid_lines":0,"forwarded_denials":0}\'\n'
                'EOF\n'
                'fi\n'
                'chmod +x "target/release/$name"\n'
                'if [[ "$LOCK_MODE" == tamper ]]; then printf "# tampered\\n" >> Cargo.lock; fi\n'
            )
            cargo.chmod(0o755)
            sha = subprocess.check_output(["git", "-C", str(repo), "rev-parse", "HEAD"],
                                          text=True).strip()
            env = dict(os.environ, PATH=str(bin_dir) + os.pathsep + os.environ["PATH"],
                       RUNNER_TEMP=str(temp), BUILD_CALLS=str(calls), LOCK_MODE=mode,
                       GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted",
                       GITHUB_OUTPUT=str(temp / "output"),
                       GITHUB_WORKSPACE=str(repo), TARGET_SHA=sha, REUSE="1" if reuse else "0",
                       MIGRATOR_URL="postgresql://tor_migrator:tor-obs09-migrator@127.0.0.1:5432/tor_ci",
                       TEST_DATABASE_URL="postgresql://tor_app:tor-obs09-app@127.0.0.1:5432/tor_ci")
            script = (production_blocks(workflow, name, reuse=reuse)
                      if profile == "production" else build_block(workflow, name))
            result = subprocess.run(
                ["bash", "-c", script],
                cwd=repo, env=env, capture_output=True, text=True,
            )
            actual = calls.read_text().splitlines() if calls.exists() else []
            evidence = temp / "tor-release-lock.sha256"
            if mode == "valid":
                self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
                self.assertEqual(actual, expected)
                self.assertEqual(evidence.read_text().split()[0], hashlib.sha256(LOCK).hexdigest())
                self.assertEqual(lock.read_bytes(), LOCK)
                if profile == "production":
                    with tarfile.open(temp / "tor-security.tar") as archive:
                        self.assertEqual(archive.extractfile("tor-security").read(),
                                         (repo / "target/release/tor-security").read_bytes())
                        self.assertEqual(archive.extractfile("release-sha").read(),
                                         (sha + "\n").encode())
                    self.assertIn("ready=true", (temp / "output").read_text())
            else:
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertFalse(evidence.exists(), "failed build must not emit success checksum")
                if mode in ("missing", "untracked", "empty", "dirty", "staged"):
                    self.assertEqual(actual, [], "invalid snapshot must fail before Cargo")
                elif mode == "stale":
                    self.assertEqual(actual, expected[:1])
                else:
                    self.assertEqual(actual, expected)

    def test_exact_shell_positive_and_negative_controls(self):
        for profile in PROFILES:
            for mode in ("valid", "missing", "untracked", "empty", "dirty",
                         "staged", "stale", "tamper"):
                with self.subTest(profile=profile, mode=mode):
                    self.exercise(profile, mode)

    def test_reuse_still_enforces_lock_snapshot_without_cargo(self):
        for mode in ("valid", "missing", "untracked", "empty", "dirty", "staged", "tamper"):
            with self.subTest(mode=mode):
                self.exercise("production", mode, reuse=True)

    def test_bad_security_report_stops_rebuild_before_checksums(self):
        self.exercise("production", "bad_report")

    def test_lock_evidence_is_before_any_binary_signing_or_transfer(self):
        for workflow, name, expected in PROFILES.values():
            with self.subTest(workflow=workflow):
                body = (ROOT / ".github/workflows" / workflow).read_text()
                production = workflow == "tor-one-click-release.yml"
                block = production_blocks(workflow, name) if production else build_block(workflow, name)
                helper = "bash tools/build_tor_production_web.sh"
                first_build = helper if helper in block else "cargo build"
                expanded = block.replace(helper, (ROOT / "tools/build_tor_production_web.sh").read_text())
                expanded = expanded.replace(COMPANIONS, (ROOT / "tools/build_tor_release_companions.sh").read_text())
                commands = [x.replace('"', "").replace("'", "")
                            for x in re.findall(r"(?m)^cargo (.*)$", expanded)]
                self.assertEqual(commands, expected)
                self.assertLess(block.index("git diff --exit-code HEAD -- Cargo.lock"),
                                block.index(first_build))
                self.assertLess(block.rindex(COMPANIONS if production else "cargo build"),
                                block.index("cmp Cargo.lock"))
                self.assertLess(block.index("cmp Cargo.lock"), block.index("sha256sum Cargo.lock"))
                self.assertIn("tor-release-lock.sha256", body.split("uses: actions/upload-artifact@v4", 1)[1])
                if workflow == "tor-one-click-release.yml":
                    self.assertLess(body.index("sha256sum Cargo.lock"), body.index("ssh-keygen -Y sign"))
                    self.assertLess(body.index("sha256sum Cargo.lock"), body.index("scp -p"))


if __name__ == "__main__":
    unittest.main()
