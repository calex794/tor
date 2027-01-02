"""Execute the actual go-live runtime guard with private synthetic files."""
from pathlib import Path
import base64
import json
import os
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SOURCE = (ROOT / "ops/go-live-postgres-vps.sh").read_text()
GUARD = SOURCE.split("# TOR_RUNTIME_ENV_GUARD_BEGIN\n", 1)[1].split(
    "# TOR_RUNTIME_ENV_GUARD_END", 1)[0]
TEMPLATE = (ROOT / "ops/tor-runtime.conf.example").read_bytes()
MASTER = base64.b64encode(b"a" * 32).decode()
V1 = base64.urlsafe_b64encode(b"b" * 32).decode().rstrip("=")
V2 = base64.urlsafe_b64encode(b"c" * 32).decode().rstrip("=")
MAIL_QUOTA = "4f" * 32
MAIL_MASTER = base64.b64encode(b"m" * 32).decode()
MAIL_RECIPIENT = "private-operator+ci@example.invalid"
MAIL_KEYS = (f"TOR_MAIL_QUOTA_KEY={MAIL_QUOTA}\n"
             f"TOR_POSTBOX_PROFILE_MASTER_KEY={MAIL_MASTER}\n"
             "TOR_POSTBOX_PROFILE_KEY_VERSION=1\n"
             f"TOR_MAIL_OPERATOR_TEST_RECIPIENT={MAIL_RECIPIENT}\n")
MAIL_FLAGS = ("TOR_PASSWORD_RESET_ENABLED", "TOR_PASSWORD_RESET_QUEUE_ENABLED",
              "TOR_MAIL_DISPATCH_WORKER_ENABLED")
MAIL_ON = "".join(name + "=1\n" for name in MAIL_FLAGS)
PRODUCT_FLAGS = ("TOR_MAIL_CAPTURE_REGISTRATION",
                 "TOR_MAIL_REGISTRATION_DISPATCH_ENABLED",
                 "TOR_MAIL_SUPPORT_DISPATCH_ENABLED")
AVAIL_FLAGS = (
    "TOR_RECOMMENDATIONS_ENABLED", "TOR_EDITORIAL_PROMOTION_ENABLED",
    "TOR_LAYER_PAGES_ENABLED", "TOR_S020_ACCESS_EDITOR_ENABLED",
    "TOR_MOD_OVERDUE_OBSERVER_ENABLED", "TOR_COVER_WORKER_ENABLED",
    "TOR_CHAPTER_IMPORT_WORKER_ENABLED", "TOR_SCHEDULED_RELEASE_WORKER_ENABLED",
    "TOR_GUEST_PREFIX_WORKER_ENABLED",
)
DB_PASSWORD = "d" * 64
DB_LINE = (f"DATABASE_URL=postgresql://tor_app:{DB_PASSWORD}"
           "@127.0.0.1:5432/tor?sslmode=disable")


class RuntimeEnvironmentTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.secret = self.root / "etc-tor"
        self.secret.mkdir(mode=0o700)
        self.dropins = self.root / "dropins"
        self.dropins.mkdir(mode=0o755)
        self.runtime = self.secret / "tor-runtime.env"
        self.dropin = self.dropins / "30-runtime.conf"
        self.db = self.secret / "tor-app.env"
        self.db.write_text(DB_LINE + "\n")
        self.db.chmod(0o600)
        # CI is unprivileged. Exercise real stat modes/link counts but
        # substitute root ownership for these temporary test-owned files.
        self.harness = r'''
stat() {
  local output
  output=$(/usr/bin/stat "$@") || return
  if [[ "$output" == "$(id -un):$(id -gn):"* ]]; then
    printf 'root:root:%s\n' "${output#*:*:}"
  else
    printf '%s\n' "$output"
  fi
}
'''
        self.harness += GUARD
        # Only the exact read-only systemd query is permitted in fixtures.
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.stop_reply = self.root / "stop-reply"
        self.stop_reply.write_text("2min 30s\n")
        stub = self.bin / "systemctl"
        stub.write_text(
            "#!/bin/sh\n"
            'test "$*" = "show tor-web.service --property=TimeoutStopUSec --value" || exit 98\n'
            'cat "$TOR_TEST_STOP_REPLY"\n'
        )
        stub.chmod(0o700)

    def install(self, text):
        self.runtime.write_text(text, encoding="utf-8")
        self.runtime.chmod(0o600)
        self.dropin.write_bytes(TEMPLATE)
        self.dropin.chmod(0o644)

    def guard(self, diagnostic=False):
        before = self.db.read_bytes()
        mode = "canonical" if diagnostic == "canonical" else "diagnostic"
        harness = self.harness + (f'\nvalidate_runtime_configuration "$1" "$2" {mode}\n'
                                  if diagnostic else
                                  '\npassword=$(validate_runtime_configuration "$1" "$2")\n'
                                  '[[ "$password" == "$3" ]]\n')
        result = subprocess.run(
            ["bash", "-euo", "pipefail", "-c", harness, "guard",
             str(self.secret), str(self.dropins), DB_PASSWORD],
            capture_output=True, text=True, timeout=5,
            env={**os.environ, "PATH": str(self.bin) + ":" + os.environ["PATH"],
                 "TOR_TEST_STOP_REPLY": str(self.stop_reply)},
        )
        self.assertEqual(self.db.read_bytes(), before)
        self.assertNotIn(MASTER, result.stdout + result.stderr)
        self.assertNotIn(V1, result.stdout + result.stderr)
        self.assertNotIn(V2, result.stdout + result.stderr)
        self.assertNotIn(DB_PASSWORD, result.stdout + result.stderr)
        self.assertNotIn(MAIL_QUOTA, result.stdout + result.stderr)
        self.assertNotIn(MAIL_MASTER, result.stdout + result.stderr)
        self.assertNotIn(MAIL_RECIPIENT, result.stdout + result.stderr)
        self.assertNotIn("synthetic-secret-0000", result.stdout + result.stderr)
        return result


    def test_admission_is_explicit_and_never_implicitly_trusts_proxy_headers(self):
        for mode in ("off", "observe", "enforce"):
            self.install(f"TOR_ADMISSION_MODE={mode}\n")
            self.assertEqual(self.guard().returncode, 0)
        self.install("TOR_ADMISSION_MODE=observe\nTOR_AUTH_TRUST_NGINX_REAL_IP=1\n")
        self.assertEqual(self.guard().returncode, 0)
        for setting in ("TOR_ADMISSION_MODE=yes", "TOR_AUTH_TRUST_NGINX_REAL_IP=2"):
            self.install(setting + "\n")
            self.assertNotEqual(self.guard().returncode, 0)

    def test_private_admission_metrics_never_echo_bearer_in_diagnostics(self):
        for token in ("t-" * 16, "r_" * 128, "x" * 31, "y" * 257, "x:" * 25):
            valid = 32 <= len(token) <= 256 and ":" not in token
            self.install(f"TOR_ADMISSION_MODE=observe\nTOR_METRICS_TOKEN={token}\n")
            for mode in (False, True, "canonical"):
                result = self.guard(diagnostic=mode)
                self.assertNotIn(token, result.stdout + result.stderr)
                self.assertEqual(result.returncode == 0, valid)
        self.db.write_text(DB_LINE + "\nTOR_METRICS_TOKEN=" + "a" * 64 + "\n")
        self.install("TOR_METRICS_TOKEN=" + "b" * 64 + "\n")
        result = self.guard(diagnostic=True)
        self.assertIn("duplicate-across-files", result.stderr)
        for value in ("a" * 64, "b" * 64):
            self.assertNotIn(value, result.stdout + result.stderr)

    def test_canonical_plan_is_read_only_and_preserves_full_managed_profile(self):
        values = {
            "TOR_SEO_MODE": "public",
            "TOR_SEO_HTTP_READY": "1",
            "TOR_CHAPTER_SEO_HTTP_READY": "1",
            "TOR_CHAPTER_SEO_WORKER_ENABLED": "1",
            "TOR_CHAPTER_SEO_RENDER_GENERATION": "17",
            "TOR_FREE_S3_BUCKET": "free-private-ci",
            "TOR_FREE_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
            "TOR_FREE_PACK_READER_ENABLED": "1",
            "TOR_PAID_GRANTS_ENABLED": "1",
            "TOR_PAID_AUTHOR_PUBLISH_ENABLED": "1",
            "TOR_PAID_AUTHOR_S3_ONLY_ENABLED": "1",
            "TOR_PAID_S3_BUCKET": "paid-private-ci",
            "TOR_PAID_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
            "TOR_CONTENT_KEK_V1": V1,
            "TOR_DROP_U_SELECTED_READER_ENABLED": "1",
            "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED": "1",
            "TOR_GUEST_PREFIX_WORKER_ENABLED": "1",
            "TOR_DROP_PACK_WORKER_ENABLED": "1",
            "TOR_DROP_PACK_PLANNER_ENABLED": "1",
            "TOR_DROP_PACK_CUTOVER_ENABLED": "1",
            **dict.fromkeys(MAIL_FLAGS, "1"),
        }
        def content(profile):
            return "".join(f"{key}={value}\n" for key, value in profile.items())
        # Exercise combined files, not a second parser with different rules.
        self.db.write_text(DB_LINE + "\nTOR_PASSWORD_RESET_ENABLED=1\n")
        del values["TOR_PASSWORD_RESET_ENABLED"]
        self.install(MAIL_KEYS + content(values))
        original = self.runtime.read_bytes()
        original_dropin = self.dropin.read_bytes()
        result = self.guard(diagnostic="canonical")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.runtime.read_bytes(), original)
        self.assertEqual(self.dropin.read_bytes(), original_dropin)
        self.assertIn("TOR_RUNTIME_CANONICAL_SUMMARY remove=8 replace=1 blockers=0",
                      result.stdout)
        self.assertIn("file=tor-app.env line=2 parameter=TOR_PASSWORD_RESET_ENABLED",
                      result.stdout)
        self.assertIn("parameter=TOR_SEO_MODE value=public-chapters", result.stdout)
        self.assertNotIn(V1, result.stdout)
        for name in (
            "TOR_PASSWORD_RESET_QUEUE_ENABLED", "TOR_PAID_AUTHOR_PUBLISH_ENABLED",
            "TOR_SEO_HTTP_READY", "TOR_CHAPTER_SEO_HTTP_READY",
            "TOR_CHAPTER_SEO_WORKER_ENABLED", "TOR_GUEST_PREFIX_WORKER_ENABLED",
            "TOR_DROP_PACK_WORKER_ENABLED",
        ):
            self.assertIn("parameter=" + name, result.stdout)
            del values[name]
        values["TOR_SEO_MODE"] = "public-chapters"
        self.db.write_text(DB_LINE + "\n")
        self.install(MAIL_KEYS + content(values))
        self.assertEqual(self.guard().returncode, 0)
        result = self.guard(diagnostic="canonical")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("TOR_RUNTIME_CANONICAL_OK", result.stdout)

    def test_canonical_plan_all_legacy_seo_scopes_and_explicit_zero(self):
        storage = ("TOR_CHAPTER_SEO_RENDER_GENERATION=17\n"
                   "TOR_FREE_S3_BUCKET=free-private-ci\n"
                   "TOR_FREE_S3_PUBLIC_ORIGIN=https://storage.example.invalid\n"
                   "TOR_FREE_PACK_READER_ENABLED=1\n")
        for book, chapter, worker, mode in (
            (0, 0, 0, "public"),
            (0, 0, 1, "prepare-chapters"),
            (1, 0, 0, "public-books"),
            (1, 0, 1, "public-books-prepare"),
            (1, 1, 1, "public-chapters"),
        ):
            with self.subTest(mode=mode):
                self.install(storage + "TOR_SEO_MODE=public\n"
                             f"TOR_SEO_HTTP_READY={book}\n"
                             f"TOR_CHAPTER_SEO_HTTP_READY={chapter}\n"
                             f"TOR_CHAPTER_SEO_WORKER_ENABLED={worker}\n")
                result = self.guard(diagnostic="canonical")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("remove=3", result.stdout)
                if mode != "public":
                    self.assertIn("parameter=TOR_SEO_MODE value=" + mode, result.stdout)
                else:
                    self.assertIn("replace=0", result.stdout)
                self.install(storage + "TOR_SEO_MODE=" + mode + "\n")
                self.assertEqual(self.guard(diagnostic="canonical").returncode, 0)
        self.install("TOR_SEO_HTTP_READY=0\n")
        result = self.guard(diagnostic="canonical")
        self.assertIn("reason=runtime-pair-would-be-empty", result.stdout)
        self.assertNotEqual(result.returncode, 0)

    def test_canonical_plan_blocks_legacy_paid_writer_and_invalid_inputs(self):
        self.install(f"TOR_CONTENT_KEK_V1={V1}\n"
                     "TOR_PAID_S3_BUCKET=paid-private-ci\n"
                     "TOR_PAID_S3_PUBLIC_ORIGIN=https://storage.example.invalid\n"
                     "TOR_PAID_GRANTS_ENABLED=1\nTOR_PAID_AUTHOR_PUBLISH_ENABLED=1\n")
        result = self.guard(diagnostic="canonical")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("reason=legacy-paid-write-path-needs-storage-acceptance", result.stdout)
        self.assertIn("remove=0 replace=0 blockers=1", result.stdout)
        self.assertEqual(self.guard().returncode, 0)
        self.install("TOR_PAID_AUTHOR_PUBLISH_ENABLED=1\n")
        result = self.guard(diagnostic="canonical")
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("TOR_RUNTIME_CANONICAL_", result.stdout)
        self.assertIn("paid-grants-not-enabled", result.stderr)

    def test_legacy_database_only_installation(self):
        self.assertEqual(self.guard().returncode, 0)
        self.db.write_text(DB_LINE)
        self.assertEqual(self.guard().returncode, 0)

    def test_avail_explicit_overrides_admitted_without_rewriting(self):
        for value in ("0", "1"):
            with self.subTest(value=value):
                self.install("".join(name + "=" + value + "\n" for name in AVAIL_FLAGS))
                original = self.runtime.read_bytes()
                self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
                self.assertEqual(self.guard().returncode, 0)
                self.assertEqual(self.runtime.read_bytes(), original)
        # Omitted settings preserve the existing DB-only deployment profile.
        self.runtime.unlink()
        self.dropin.unlink()
        self.assertEqual(self.guard().returncode, 0)

    def test_avail_overrides_remain_strict_and_disjoint(self):
        for name in AVAIL_FLAGS:
            with self.subTest(name=name):
                self.install(name + "=true\n")
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("parameter=" + name + " reason=expected-boolean-01",
                              result.stderr)
                self.db.write_text(DB_LINE + "\n" + name + "=1\n")
                self.install(name + "=0\n")
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("parameter=" + name + " reason=duplicate-across-files",
                              result.stderr)
                self.db.write_text(DB_LINE + "\n")

    def test_metadata_import_explicit_switch_is_admitted_without_rewriting(self):
        name = "TOR_BOOK_METADATA_IMPORT_ENABLED"
        for value in ("0", "1"):
            with self.subTest(value=value):
                self.install(name + "=" + value + "\n")
                original = self.runtime.read_bytes()
                self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
                self.assertEqual(self.guard(diagnostic="canonical").returncode, 0)
                self.assertEqual(self.guard().returncode, 0)
                self.assertEqual(self.runtime.read_bytes(), original)
        self.install(name + "=true\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parameter=" + name + " reason=expected-boolean-01", result.stderr)
        self.db.write_text(DB_LINE + "\n" + name + "=1\n")
        self.install(name + "=0\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parameter=" + name + " reason=duplicate-across-files", result.stderr)
        self.db.write_text(DB_LINE + "\n")
        self.runtime.unlink()
        self.dropin.unlink()
        self.assertEqual(self.guard().returncode, 0)
        self.assertFalse(self.runtime.exists())
        self.assertFalse(self.dropin.exists())

    def test_previously_documented_combined_app_environment(self):
        # Reproduce the old whole-file regex refusal using the actual legacy
        # configuration shape; retain both DB and application bytes.
        self.db.write_text(
            "# Existing database and Yandex S3 settings\n" + DB_LINE + "\n\n"
            f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\n"
            f"TOR_CONTENT_KEK_V1={V1}\nTOR_CONTENT_KEK_V2={V2}\n"
            "TOR_CONTENT_ACTIVE_KEK_ID=content-kek-v2\n"
            "AWS_REGION=ru-central1\n"
            "AWS_ENDPOINT_URL_S3=https://storage.yandexcloud.net\n"
            "AWS_ACCESS_KEY_ID=synthetic-access\n"
            "AWS_SECRET_ACCESS_KEY=synthetic-secret-0000\n"
            "TOR_FREE_S3_BUCKET=tore\nTOR_FREE_S3_PUBLIC_ORIGIN=https://storage.example.invalid\nTOR_PAID_GRANTS_ENABLED=0\n"
        )
        self.assertEqual(self.guard().returncode, 0)
        self.assertFalse(self.runtime.exists())
        self.assertFalse(self.dropin.exists())

    def test_combined_and_separate_disjoint_settings_are_validated_together(self):
        self.db.write_text(DB_LINE + f"\nTOR_CONTENT_KEK_V1={V1}\n")
        self.install(f"TOR_CONTENT_KEK_V2={V2}\nTOR_CONTENT_ACTIVE_KEK_ID=content-kek-v2\n")
        original = self.runtime.read_bytes()
        self.assertEqual(self.guard().returncode, 0)
        self.assertEqual(self.runtime.read_bytes(), original)
        self.install(f"TOR_CONTENT_KEK_V1={V1}\n")
        self.assertNotEqual(self.guard().returncode, 0)

    def test_combined_file_rejects_unsafe_db_and_runtime_settings(self):
        invalid = (
            "",
            DB_LINE + "\n" + DB_LINE + "\n",
            DB_LINE.replace("tor_app:", "tor_migrator:"),
            DB_LINE.replace("127.0.0.1", "example.com"),
            DB_LINE.replace(":5432", ":5433"),
            DB_LINE.replace("/tor?", "/other?"),
            DB_LINE.replace("sslmode=disable", "sslmode=require"),
            DB_LINE.replace(DB_PASSWORD, "short"),
            DB_LINE + "\nTOR_AUTH_ENABLED=0\n",
            DB_LINE + "\nTOR_DEMO_MODE=1\n",
            DB_LINE + "\nTOR_LISTEN_ADDR=0.0.0.0:3000\n",
            DB_LINE + "\nLD_PRELOAD=/tmp/untrusted.so\n",
            DB_LINE + "\nAWS_REGION=$(id)\n",
            DB_LINE + "\nTOR_S3_ADMIN_MASTER_KEY=invalid\n",
            DB_LINE + "\nAWS_ACCESS_KEY_ID=synthetic-access\n",
            DB_LINE + f"\nTOR_CONTENT_KEK_V2={V2}\n",
            DB_LINE + "\nAWS_REGION=ru-central1\nAWS_REGION=ru-central1\n",
        )
        for index, content in enumerate(invalid):
            with self.subTest(index=index):
                self.db.write_text(content)
                result = self.guard()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("REFUSE_RUNTIME_ENV", result.stderr)

    def test_combined_file_rejects_unsafe_permissions_and_links(self):
        self.db.chmod(0o644)
        self.assertNotEqual(self.guard().returncode, 0)
        self.db.chmod(0o600)
        other = self.secret / "copy"
        os.link(self.db, other)
        self.assertNotEqual(self.guard().returncode, 0)
        self.db.unlink()
        self.db.symlink_to(other)
        self.assertNotEqual(self.guard().returncode, 0)

    def test_separate_master_and_storage_keys_accepted_without_rewrite(self):
        self.install(f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\n"
                     f"TOR_CONTENT_KEK_V1={V1}\nTOR_CONTENT_KEK_V2={V2}\n"
                     "TOR_CONTENT_ACTIVE_KEK_ID=content-kek-v2\n"
                     "AWS_REGION=ru-central1\n"
                     "AWS_ENDPOINT_URL_S3=https://storage.yandexcloud.net\n"
                     "AWS_ACCESS_KEY_ID=synthetic-access\n"
                     "AWS_SECRET_ACCESS_KEY=synthetic-secret-0000\n"
                     "TOR_FREE_S3_BUCKET=tore\nTOR_FREE_S3_PUBLIC_ORIGIN=https://storage.example.invalid\nTOR_PAID_GRANTS_ENABLED=0\n")
        original = self.runtime.read_bytes()
        self.assertEqual(self.guard().returncode, 0)
        self.assertEqual(self.guard().returncode, 0)
        self.assertEqual(self.runtime.read_bytes(), original)
        self.assertEqual(self.dropin.read_bytes(), TEMPLATE)

    def test_incomplete_pair_and_bad_permissions(self):
        self.runtime.write_text(f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\n")
        self.runtime.chmod(0o600)
        self.assertNotEqual(self.guard().returncode, 0)
        self.install(f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\n")
        self.runtime.unlink()
        self.assertNotEqual(self.guard().returncode, 0)
        self.install(f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\n")
        self.runtime.chmod(0o644)
        self.assertNotEqual(self.guard().returncode, 0)
        self.runtime.chmod(0o600)
        self.dropin.chmod(0o666)
        self.assertNotEqual(self.guard().returncode, 0)

    def test_never_follow_symlinks_or_accept_modified_dropin(self):
        self.install(f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\n")
        self.runtime.rename(self.secret / "other")
        self.runtime.symlink_to(self.secret / "other")
        self.assertNotEqual(self.guard().returncode, 0)
        self.runtime.unlink()
        self.install(f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\n")
        self.dropin.write_bytes(TEMPLATE + b"Environment=TOR_AUTH_ENABLED=0\n")
        self.assertNotEqual(self.guard().returncode, 0)
        self.dropin.write_bytes(TEMPLATE)
        self.runtime.rename(self.secret / "other-new")
        os.link(self.secret / "other-new", self.runtime)
        self.assertNotEqual(self.guard().returncode, 0)

    def test_refuses_invalid_keys_overrides_and_shell_syntax(self):
        for bad in (
            "TOR_S3_ADMIN_MASTER_KEY=invalid\n",
            f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\nTOR_S3_ADMIN_MASTER_KEY={MASTER}\n",
            f"TOR_CONTENT_KEK_V2={V2}\n",
            f"TOR_CONTENT_KEK_V1={V1}\nTOR_CONTENT_KEK_V2={V1}\n",
            "TOR_CONTENT_ACTIVE_KEK_ID=content-kek-v2\n",
            "TOR_PAID_GRANTS_ENABLED=1\n",
            "DATABASE_URL=other\n", "TOR_AUTH_ENABLED=0\n",
            "TOR_DEMO_MODE=1\n", "TOR_LISTEN_ADDR=0.0.0.0:3000\n",
            "LD_PRELOAD=/tmp/untrusted.so\n",
            "AWS_ACCESS_KEY_ID=synthetic-access\n",
            "AWS_ENDPOINT_URL_S3=http://unsafe.example\n",
            "AWS_REGION=$(touch /tmp/invalid)\n",
            "AWS_REGION=ru-central1\\\n",
            "AWS_REGION=ru-central1\r\n",
        ):
            with self.subTest(variable=bad.split("=")[0]):
                self.install(bad)
                result = self.guard()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("REFUSE_RUNTIME_ENV", result.stderr)

    def test_diagnostics_report_multiple_failures_without_secret_output(self):
        unknown = "PRIVATE_UNKNOWN_IDENTIFIER_ABC"
        self.db.write_text(
            DB_LINE + "\n" + unknown + "=private-unknown-value\n"
            "AWS_REGION=UPPERCASE\n"
            "TOR_AUTH_ENABLED=0\n"
            "AWS_REGION=ru-central1\n"
            "TOR_S3_ADMIN_MASTER_KEY=private-malformed-key\n"
            "AWS_ACCESS_KEY_ID=synthetic-access\n"
        )
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        for expected in (
            "file=tor-app.env line=2 parameter=unknown reason=unsupported-parameter",
            "file=tor-app.env line=3 parameter=AWS_REGION reason=invalid-region",
            "file=tor-app.env line=4 parameter=TOR_AUTH_ENABLED reason=unsupported-parameter",
            "file=tor-app.env line=5 parameter=AWS_REGION reason=duplicate-parameter",
            "file=tor-app.env line=6 parameter=TOR_S3_ADMIN_MASTER_KEY reason=invalid-key-encoding",
            "file=tor-app.env line=7 parameter=AWS_ACCESS_KEY_ID reason=incomplete-aws-credential-pair",
        ):
            self.assertIn(expected, result.stderr)
        for secret in (unknown, "private-unknown-value", "UPPERCASE", "private-malformed-key"):
            self.assertNotIn(secret, result.stderr)
        self.assertNotEqual(self.guard().returncode, 0)

    def test_utf8_operator_comments_pass_same_release_guard(self):
        # Production refusal reproduced: the first non-ASCII byte occurs
        # on line 15, but belongs to an ignored operator comment.
        app = DB_LINE + "\n" + "\n" * 13 + "# Настройки хранилища\n"
        self.db.write_text(app, encoding="utf-8")
        self.install(" # Комментарий оператора\nAWS_REGION=ru-central1\n")
        original_app = self.db.read_bytes()
        original_runtime = self.runtime.read_bytes()
        result = self.guard(diagnostic=True)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "TOR_RUNTIME_ENV_OK\n")
        self.assertEqual(result.stderr, "")
        self.assertEqual(self.guard().returncode, 0)
        self.assertEqual(self.db.read_bytes(), original_app)
        self.assertEqual(self.runtime.read_bytes(), original_runtime)

    def test_utf8_support_does_not_relax_assignment_validation(self):
        cases = (
            ("AWS_REGION=регион\n", "parameter=AWS_REGION reason=invalid-value-syntax"),
            ("ПАРАМЕТР=value\n", "parameter=unknown reason=invalid-assignment"),
            ("# комментарий\x00\n", "parameter=unknown reason=control-character"),
        )
        for suffix, expected in cases:
            with self.subTest(expected=expected):
                self.db.write_text(DB_LINE + "\n" + suffix, encoding="utf-8")
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(expected, result.stderr)
                self.assertNotEqual(self.guard().returncode, 0)
        self.db.write_bytes(DB_LINE.encode("ascii") + b"\n# \xff\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("file=tor-app.env line=2 parameter=unknown reason=invalid-utf8-file",
                      result.stderr)
        self.assertNotEqual(self.guard().returncode, 0)

    def test_free_bucket_requires_verified_origin_before_sqlx(self):
        self.db.write_text(DB_LINE + "\nTOR_FREE_S3_BUCKET=tore\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parameter=TOR_FREE_S3_BUCKET reason=missing-TOR_FREE_S3_PUBLIC_ORIGIN",
                      result.stderr)
        self.assertNotEqual(self.guard().returncode, 0)
        self.install("TOR_FREE_S3_PUBLIC_ORIGIN=https://storage.example.invalid\n")
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        self.assertEqual(self.guard().returncode, 0)

    def test_book_seo_admission_is_explicit_and_default_off(self):
        for mode in (None, "disabled", "pilot", "public"):
            for ready in (None, "0", "1"):
                with self.subTest(mode=mode, ready=ready):
                    content = "AWS_REGION=ru-central1\n"
                    if mode is not None:
                        content += f"TOR_SEO_MODE={mode}\n"
                    if ready is not None:
                        content += f"TOR_SEO_HTTP_READY={ready}\n"
                    self.install(content)
                    original = self.runtime.read_bytes()
                    result = self.guard(diagnostic=True)
                    expected = ready != "1" or mode == "public"
                    self.assertEqual(result.returncode == 0, expected, result.stderr)
                    if expected:
                        self.assertEqual(result.stdout, "TOR_RUNTIME_ENV_OK\n")
                    else:
                        self.assertIn("reason=requires-public-seo-mode", result.stderr)
                    self.assertEqual(self.runtime.read_bytes(), original)

    def test_indexnow_guard_requires_explicit_public_book_scope(self):
        for config, reason in (
            ("TOR_INDEXNOW_ENABLED=0\n", None),
            ("TOR_INDEXNOW_ENABLED=1\n", "requires-public-book-seo"),
            ("TOR_INDEXNOW_ENABLED=true\n", "expected-boolean-01"),
            ("TOR_SEO_MODE=public\nTOR_INDEXNOW_ENABLED=1\n", "requires-public-book-seo"),
            ("TOR_SEO_MODE=public-books\nTOR_INDEXNOW_ENABLED=1\n", None),
            ("TOR_SEO_MODE=public\nTOR_SEO_HTTP_READY=1\nTOR_INDEXNOW_ENABLED=1\n", None),
        ):
            with self.subTest(config=config):
                self.install(config)
                result = self.guard(diagnostic=True)
                self.assertEqual(result.returncode == 0, reason is None, result.stderr)
                if reason:
                    self.assertIn("reason=" + reason, result.stderr)

    def test_indexnow_sender_requires_separate_approval_and_key(self):
        scope = "TOR_SEO_MODE=public-books\n"
        projection = "TOR_INDEXNOW_ENABLED=1\n"
        send = "TOR_INDEXNOW_SEND_ENABLED=1\n"
        key = "TOR_INDEXNOW_KEY=" + "a" * 32 + "\n"
        for config, reason in (
            (scope + "TOR_INDEXNOW_SEND_ENABLED=0\n", None),
            (scope + send + key, "requires-indexnow-projection"),
            (scope + projection + send, "requires-indexnow-key"),
            (scope + projection + key, None),
            (scope + projection + send + key, None),
            (scope + projection + "TOR_INDEXNOW_KEY=bad\n", "invalid-indexnow-key"),
            (scope + projection + "TOR_INDEXNOW_KEY=" + "0" * 32 + "\n",
             "invalid-indexnow-key"),
        ):
            with self.subTest(reason=reason):
                self.install(config)
                result = self.guard(diagnostic=True)
                self.assertEqual(result.returncode == 0, reason is None, result.stderr)
                if reason:
                    self.assertIn("reason=" + reason, result.stderr)
                self.assertNotIn("a" * 32, result.stdout + result.stderr)

    def test_book_seo_refuses_invalid_values_duplicates_and_origin_override(self):
        for config, reason in (
            ("TOR_SEO_MODE=PUBLIC\n", "invalid-seo-mode"),
            ("TOR_SEO_MODE=public\nTOR_SEO_HTTP_READY=true\n", "expected-boolean-01"),
            ("TOR_SEO_MODE=public\nTOR_SEO_MODE=disabled\n", "duplicate-parameter"),
            ("TOR_PUBLIC_ORIGIN=https://other.example.invalid\n", "unsupported-parameter"),
        ):
            with self.subTest(reason=reason):
                self.install(config)
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("reason=" + reason, result.stderr)
        self.db.write_text(DB_LINE + "\nTOR_SEO_MODE=public\n")
        self.install("TOR_SEO_HTTP_READY=1\n")
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        self.install("TOR_SEO_MODE=public\nTOR_SEO_HTTP_READY=1\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("reason=duplicate-across-files", result.stderr)

    def test_chapter_seo_default_off_and_preparation_only(self):
        for config in (
            "TOR_CHAPTER_SEO_WORKER_ENABLED=0\n",
            "TOR_CHAPTER_SEO_HTTP_READY=0\n",
            "TOR_CHAPTER_SEO_RENDER_GENERATION=9223372036854775807\n",
            "TOR_SEO_MODE=public\nTOR_CHAPTER_SEO_WORKER_ENABLED=1\n"
            "TOR_CHAPTER_SEO_HTTP_READY=0\nTOR_CHAPTER_SEO_RENDER_GENERATION=1\n"
            "TOR_FREE_S3_BUCKET=free-private-ci\n"
            "TOR_FREE_S3_PUBLIC_ORIGIN=https://storage.yandexcloud.net\n",
        ):
            with self.subTest(config=config):
                self.install(config)
                original = self.runtime.read_bytes()
                result = self.guard(diagnostic=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, "TOR_RUNTIME_ENV_OK\n")
                self.assertEqual(self.runtime.read_bytes(), original)

    def test_chapter_seo_http_requires_complete_single_service_profile(self):
        values = {
            "TOR_SEO_MODE": "public",
            "TOR_SEO_HTTP_READY": "1",
            "TOR_CHAPTER_SEO_HTTP_READY": "1",
            "TOR_CHAPTER_SEO_WORKER_ENABLED": "1",
            "TOR_CHAPTER_SEO_RENDER_GENERATION": "17",
            "TOR_FREE_S3_BUCKET": "free-private-ci",
            "TOR_FREE_S3_PUBLIC_ORIGIN": "https://storage.yandexcloud.net",
            "TOR_FREE_PACK_READER_ENABLED": "1",
        }
        def content(settings):
            return "".join(f"{key}={value}\n" for key, value in settings.items())
        self.install(content(values))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        for missing in values.keys() - {"TOR_CHAPTER_SEO_HTTP_READY"}:
            with self.subTest(missing=missing):
                incomplete = {key: value for key, value in values.items() if key != missing}
                self.install(content(incomplete))
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                reason = ("requires-public-seo-mode" if missing == "TOR_SEO_MODE"
                          else "missing-" + missing if missing in {
                              "TOR_CHAPTER_SEO_RENDER_GENERATION", "TOR_FREE_S3_BUCKET",
                              "TOR_FREE_S3_PUBLIC_ORIGIN"
                          } else "requires-" + missing)
                self.assertIn("reason=" + reason, result.stderr)
        for setting in ("TOR_SEO_HTTP_READY", "TOR_CHAPTER_SEO_WORKER_ENABLED",
                        "TOR_FREE_PACK_READER_ENABLED"):
            with self.subTest(disabled=setting):
                self.install(content({**values, setting: "0"}))
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("reason=requires-" + setting, result.stderr)
        # Admission combines files, but may never resolve duplicate settings.
        self.db.write_text(DB_LINE + "\nTOR_CHAPTER_SEO_RENDER_GENERATION=17\n")
        self.install(content({key: value for key, value in values.items()
                              if key != "TOR_CHAPTER_SEO_RENDER_GENERATION"}))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        self.install(content(values))
        self.assertIn("reason=duplicate-across-files", self.guard(diagnostic=True).stderr)

    def test_explicit_seo_scopes_preserve_preparation_and_publication_boundaries(self):
        generation = "TOR_CHAPTER_SEO_RENDER_GENERATION"
        bucket = "TOR_FREE_S3_BUCKET"
        origin = "TOR_FREE_S3_PUBLIC_ORIGIN"
        reader = "TOR_FREE_PACK_READER_ENABLED"
        settings = {generation: "17", bucket: "free-private-ci",
                    origin: "https://storage.example.invalid", reader: "1"}
        legacy = ("TOR_SEO_HTTP_READY", "TOR_CHAPTER_SEO_HTTP_READY",
                  "TOR_CHAPTER_SEO_WORKER_ENABLED")
        for mode in ("prepare-chapters", "public-books", "public-books-prepare",
                     "public-chapters"):
            with self.subTest(mode=mode):
                prefix = "TOR_SEO_MODE=" + mode + "\n"
                self.install(prefix)
                result = self.guard(diagnostic=True)
                self.assertEqual(result.returncode == 0, mode == "public-books", result.stderr)
                complete = prefix + "".join(f"{key}={value}\n"
                                             for key, value in settings.items())
                self.install(complete)
                original = self.runtime.read_bytes()
                self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
                self.assertEqual(self.guard().returncode, 0)
                self.assertEqual(self.runtime.read_bytes(), original)
                for flag in legacy:
                    for value in ("0", "1"):
                        self.install(complete + f"{flag}={value}\n")
                        result = self.guard(diagnostic=True)
                        self.assertNotEqual(result.returncode, 0)
                        self.assertIn("reason=conflicting-legacy-" + flag, result.stderr)
                for missing in (generation, bucket, origin, reader):
                    self.install(prefix + "".join(f"{key}={value}\n"
                                                 for key, value in settings.items()
                                                 if key != missing))
                    result = self.guard(diagnostic=True)
                    # A configured bucket always requires its origin, even
                    # for book-only SEO. Preparation needs generation/storage.
                    required = (missing == origin
                                or mode != "public-books" and missing in
                                (generation, bucket)
                                or mode == "public-chapters" and missing == reader)
                    self.assertEqual(result.returncode != 0, required, result.stderr)
        self.install("TOR_SEO_MODE=public-chapters\n" +
                     "".join(f"{key}={value}\n" for key, value in settings.items()
                             if key != reader) + f"{reader}=0\n")
        self.assertIn("reason=requires-" + reader, self.guard(diagnostic=True).stderr)

    def test_chapter_seo_rejects_malformed_generation_and_flags(self):
        for value in ("0", "-1", "+1", "01", "1.5", "9223372036854775808", "a"):
            with self.subTest(generation=value):
                self.install("TOR_CHAPTER_SEO_RENDER_GENERATION=" + value + "\n")
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("reason=invalid-chapter-seo-generation", result.stderr)
        for name in ("TOR_CHAPTER_SEO_WORKER_ENABLED", "TOR_CHAPTER_SEO_HTTP_READY"):
            self.install(name + "=true\n")
            result = self.guard(diagnostic=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("reason=expected-boolean-01", result.stderr)
        self.install("TOR_CHAPTER_SEO_WORKER_ENABLED=1\nTOR_SEO_MODE=pilot\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("reason=requires-public-seo-mode", result.stderr)
        self.assertIn("reason=missing-TOR_CHAPTER_SEO_RENDER_GENERATION", result.stderr)

    def test_guest_reading_pilot_requires_explicit_complete_profile(self):
        for value in ("0", "-1", "+1", "01", "9223372036854775808", "a"):
            self.install("TOR_GUEST_READING_PILOT_BOOK_ID=" + value + "\n")
            result = self.guard(diagnostic=True)
            if value == "0":
                self.assertEqual(result.returncode, 0, result.stderr)
            else:
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("reason=invalid-guest-reading-pilot-book", result.stderr)
        self.install("TOR_GUEST_READING_PILOT_BOOK_ID=42\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("reason=requires-TOR_CHAPTER_SEO_HTTP_READY", result.stderr)
        self.assertIn("reason=requires-TOR_GUEST_PREFIX_WORKER_ENABLED", result.stderr)
        self.install(
            "TOR_GUEST_READING_PILOT_BOOK_ID=42\n"
            "TOR_GUEST_PREFIX_WORKER_ENABLED=1\nTOR_SEO_MODE=public\n"
            "TOR_SEO_HTTP_READY=1\nTOR_CHAPTER_SEO_HTTP_READY=1\n"
            "TOR_CHAPTER_SEO_WORKER_ENABLED=1\nTOR_CHAPTER_SEO_RENDER_GENERATION=1\n"
            "TOR_FREE_PACK_READER_ENABLED=1\nTOR_FREE_S3_BUCKET=free-private-ci\n"
            "TOR_FREE_S3_PUBLIC_ORIGIN=https://storage.yandexcloud.net\n"
        )
        result = self.guard(diagnostic=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_retired_collection_switches_remain_outside_vps_allowlist(self):
        catalog = json.loads(
            (ROOT / "docs/contracts/runtime-switches-v2.json").read_text(encoding="utf-8"))
        for name in catalog["retired_runtime_switches"]:
            for bit in (0, 1):
                with self.subTest(name=name, bit=bit):
                    self.install(f"{name}={bit}\n")
                    result = self.guard(diagnostic=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("parameter=unknown reason=unsupported-parameter",
                                  result.stderr)

    def test_pack_worker_inference_preserves_explicit_stops_and_reader_gate(self):
        from itertools import product

        worker = "TOR_DROP_PACK_WORKER_ENABLED"
        planner = "TOR_DROP_PACK_PLANNER_ENABLED"
        cutover = "TOR_DROP_PACK_CUTOVER_ENABLED"
        reader = "TOR_FREE_PACK_READER_ENABLED"
        storage = ("TOR_FREE_S3_BUCKET=free-private-ci\n"
                   "TOR_FREE_S3_PUBLIC_ORIGIN=https://storage.example.invalid\n")
        for w, p, c, r in product((None, "0", "1"), (None, "1"),
                                  (None, "1"), (None, "1")):
            with self.subTest(worker=w, planner=p, cutover=c, reader=r):
                values = {name: value for name, value in
                          zip((worker, planner, cutover, reader), (w, p, c, r))
                          if value is not None}
                self.install(storage + "".join(f"{key}={value}\n"
                                               for key, value in values.items()))
                original = self.runtime.read_bytes()
                effective = w == "1" if w is not None else p == "1" or c == "1"
                expected = ((p != "1" and c != "1" or effective)
                            and (c != "1" or r == "1"))
                result = self.guard(diagnostic=True)
                self.assertEqual(result.returncode == 0, expected, result.stderr)
                self.assertEqual(self.runtime.read_bytes(), original)
        for trigger in (worker, planner, cutover):
            self.install(f"{trigger}=1\n{reader}=1\n")
            result = self.guard(diagnostic=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("parameter=" + trigger + " reason=missing-TOR_FREE_S3_BUCKET",
                          result.stderr)
        self.install(storage + f"{cutover}=1\n{reader}=0\n")
        self.assertIn("reason=requires-" + reader, self.guard(diagnostic=True).stderr)
        self.install(storage + f"{planner}=1\n{worker}=0\n")
        self.assertIn("reason=requires-" + worker, self.guard(diagnostic=True).stderr)

    def test_paid_grants_require_bucket_origin_and_key_before_sqlx(self):
        self.db.write_text(DB_LINE + "\nTOR_PAID_GRANTS_ENABLED=1\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        for required in ("TOR_CONTENT_KEK_V1", "TOR_PAID_S3_BUCKET", "TOR_PAID_S3_PUBLIC_ORIGIN"):
            self.assertIn("parameter=TOR_PAID_GRANTS_ENABLED reason=missing-" + required,
                          result.stderr)
        self.install(f"TOR_CONTENT_KEK_V1={V1}\n"
                     "TOR_PAID_S3_BUCKET=paid-bucket\n"
                     "TOR_PAID_S3_PUBLIC_ORIGIN=https://storage.example.invalid\n")
        self.assertEqual(self.guard().returncode, 0)
        self.install("TOR_PAID_AUTHOR_S3_ONLY_ENABLED=1\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parameter=TOR_PAID_GRANTS_ENABLED reason=missing-TOR_CONTENT_KEK_V1",
                      result.stderr)

    def test_paid_author_defaults_after_grants_without_overriding_explicit_flags(self):
        grants = "TOR_PAID_GRANTS_ENABLED"
        author = "TOR_PAID_AUTHOR_PUBLISH_ENABLED"
        modern = "TOR_PAID_AUTHOR_S3_ONLY_ENABLED"
        keys = (f"TOR_CONTENT_KEK_V1={V1}\n"
                "TOR_PAID_S3_BUCKET=paid-private-ci\n"
                "TOR_PAID_S3_PUBLIC_ORIGIN=https://storage.example.invalid\n")
        from itertools import product
        for read, write, s3 in product((None, "0", "1"), repeat=3):
            with self.subTest(read=read, write=write, s3=s3):
                selected = {name: value for name, value in
                            zip((grants, author, modern), (read, write, s3))
                            if value is not None}
                self.install(keys + "".join(f"{key}={value}\n"
                                            for key, value in selected.items()))
                original = self.runtime.read_bytes()
                effective_s3 = s3 == "1" if s3 is not None else read == "1" and write is None
                effective_write = write == "1" if write is not None else effective_s3
                expected = ((not effective_write or read == "1")
                            and (not effective_s3 or effective_write))
                result = self.guard(diagnostic=True)
                self.assertEqual(result.returncode == 0, expected, result.stderr)
                self.assertEqual(self.runtime.read_bytes(), original)
        self.install(keys + f"{grants}=1\n{modern}=1\n{author}=0\n")
        self.assertIn("reason=paid-author-not-enabled", self.guard(diagnostic=True).stderr)
        self.install(keys + f"{modern}=1\n")
        self.assertIn("reason=paid-grants-not-enabled", self.guard(diagnostic=True).stderr)

    def test_canonical_plan_preserves_explicit_paid_author_stop(self):
        self.install(f"TOR_CONTENT_KEK_V1={V1}\n"
                     "TOR_PAID_S3_BUCKET=paid-private-ci\n"
                     "TOR_PAID_S3_PUBLIC_ORIGIN=https://storage.example.invalid\n"
                     "TOR_PAID_GRANTS_ENABLED=1\nTOR_PAID_AUTHOR_PUBLISH_ENABLED=0\n")
        original = self.runtime.read_bytes()
        self.assertEqual(self.guard().returncode, 0)
        result = self.guard(diagnostic="canonical")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("TOR_RUNTIME_CANONICAL_OK", result.stdout)
        self.assertEqual(self.runtime.read_bytes(), original)

    def test_drop_u_flags_default_off_strict_and_disjoint(self):
        names = ("TOR_DROP_U_SELECTED_READER_ENABLED",
                 "TOR_DIRECT_SINGLE_READER_ENABLED",
                 "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED")
        self.install("".join(name + "=0\n" for name in names))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        for name in names:
            self.install(name + "=true\n")
            result = self.guard(diagnostic=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("parameter=" + name + " reason=expected-boolean-01", result.stderr)
            self.db.write_text(DB_LINE + "\n" + name + "=0\n")
            self.install(name + "=0\n")
            self.assertIn("reason=duplicate-across-files", self.guard(diagnostic=True).stderr)
            self.db.write_text(DB_LINE + "\n")

    def test_drop_u_selected_reader_does_not_enable_tariff_worker(self):
        reader = "TOR_DROP_U_SELECTED_READER_ENABLED"
        tariff = "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED"
        values = {
            "TOR_PAID_GRANTS_ENABLED": "1",
            "TOR_PAID_S3_BUCKET": "paid-private-ci",
            "TOR_PAID_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
            "TOR_CONTENT_KEK_V1": V1,
            "TOR_FREE_S3_BUCKET": "free-private-ci",
            "TOR_FREE_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
            reader: "1",
        }

        def content(settings):
            return "".join(f"{key}={value}\n" for key, value in settings.items())

        self.install(content(values))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        for required in ("TOR_PAID_GRANTS_ENABLED", "TOR_FREE_S3_BUCKET",
                         "TOR_FREE_S3_PUBLIC_ORIGIN"):
            incomplete = dict(values)
            del incomplete[required]
            self.install(content(incomplete))
            result = self.guard(diagnostic=True)
            self.assertNotEqual(result.returncode, 0)
            reason = "requires-" if required.endswith("_ENABLED") else "missing-"
            self.assertIn("parameter=" + reader + " reason=" + reason + required,
                          result.stderr)
        direct = "TOR_DIRECT_SINGLE_READER_ENABLED"
        self.install(content({**values, direct: "1"}))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        for prerequisite in (reader, "TOR_PAID_AUTHOR_S3_ONLY_ENABLED"):
            self.install(content({**values, direct: "1", prerequisite: "0"}))
            result = self.guard(diagnostic=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("parameter=" + direct + " reason=requires-" + prerequisite,
                          result.stderr)
        self.install(content({**values, tariff: "1",
                              "TOR_PAID_AUTHOR_S3_ONLY_ENABLED": "0"}))
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parameter=" + tariff + " reason=requires-TOR_PAID_AUTHOR_S3_ONLY_ENABLED",
                      result.stderr)

    def test_direct_first_refuses_automatic_pack_without_rewriting(self):
        direct = "TOR_DIRECT_SINGLE_READER_ENABLED"
        values = {
            "TOR_PAID_GRANTS_ENABLED": "1",
            "TOR_PAID_S3_BUCKET": "paid-private-ci",
            "TOR_PAID_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
            "TOR_CONTENT_KEK_V1": V1,
            "TOR_FREE_S3_BUCKET": "free-private-ci",
            "TOR_FREE_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
            "TOR_DROP_U_SELECTED_READER_ENABLED": "1",
            "TOR_FREE_PACK_READER_ENABLED": "1",
            "TOR_DROP_PACK_WORKER_ENABLED": "1",
            direct: "1",
        }

        def content(settings):
            return "".join(f"{key}={value}\n" for key, value in settings.items())

        self.install(content(values))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        for automatic in ("TOR_DROP_PACK_PLANNER_ENABLED",
                          "TOR_DROP_PACK_CUTOVER_ENABLED",
                          "TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED"):
            for mode in ("0", "1"):
                self.install(content({**values, direct: mode, automatic: "1"}))
                original = self.runtime.read_bytes()
                result = self.guard(diagnostic=True)
                if mode == "1":
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("parameter=" + direct + " reason=conflicts-" + automatic,
                                  result.stderr)
                else:
                    self.assertEqual(result.stdout, "TOR_RUNTIME_ENV_OK\n")
                self.assertEqual(self.runtime.read_bytes(), original)

    def test_drop_u_tariff_requires_complete_profile_without_rewriting(self):
        tariff = "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED"
        values = {
            "TOR_PAID_GRANTS_ENABLED": "1",
            "TOR_PAID_AUTHOR_PUBLISH_ENABLED": "1",
            "TOR_PAID_AUTHOR_S3_ONLY_ENABLED": "1",
            "TOR_DROP_U_SELECTED_READER_ENABLED": "1",
            "TOR_GUEST_PREFIX_WORKER_ENABLED": "1",
            "TOR_CHAPTER_SEO_WORKER_ENABLED": "1",
            "TOR_CHAPTER_SEO_RENDER_GENERATION": "17",
            "TOR_SEO_MODE": "public",
            "TOR_PAID_S3_BUCKET": "paid-private-ci",
            "TOR_PAID_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
            "TOR_FREE_S3_BUCKET": "free-private-ci",
            "TOR_FREE_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
            "TOR_CONTENT_KEK_V1": V1,
            tariff: "1",
        }

        def content(settings):
            return "".join(f"{key}={value}\n" for key, value in settings.items())

        self.install(content(values))
        original = self.runtime.read_bytes()
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        self.assertEqual(self.guard().returncode, 0)
        self.assertEqual(self.runtime.read_bytes(), original)
        shorthand = dict(values)
        derivatives = ("TOR_GUEST_PREFIX_WORKER_ENABLED", "TOR_CHAPTER_SEO_WORKER_ENABLED")
        del shorthand["TOR_PAID_AUTHOR_PUBLISH_ENABLED"]
        for name in derivatives:
            del shorthand[name]
        self.install(content(shorthand))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        self.assertEqual(self.guard().returncode, 0)
        for required in ("TOR_CHAPTER_SEO_RENDER_GENERATION", "TOR_FREE_S3_BUCKET",
                         "TOR_FREE_S3_PUBLIC_ORIGIN", "TOR_SEO_MODE"):
            incomplete = dict(shorthand)
            del incomplete[required]
            self.install(content(incomplete))
            result = self.guard(diagnostic=True)
            self.assertNotEqual(result.returncode, 0)
            reason = ("requires-public-seo-mode" if required == "TOR_SEO_MODE"
                      else "missing-" + required)
            self.assertIn("reason=" + reason, result.stderr)
        for required in ("TOR_DROP_U_SELECTED_READER_ENABLED",
                         "TOR_PAID_AUTHOR_S3_ONLY_ENABLED", *derivatives):
            for value in (("0",) if required in derivatives else (None, "0")):
                with self.subTest(required=required, value=value):
                    incomplete = dict(values)
                    if value is None:
                        del incomplete[required]
                    else:
                        incomplete[required] = value
                    self.install(content(incomplete))
                    result = self.guard(diagnostic=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("parameter=" + tariff + " reason=requires-" + required,
                                  result.stderr)
        self.install(content({**values, tariff: "0"}))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        # Either public transport is legal with the same worker profile.
        for direct in ("0", "1"):
            for scheduled in ("0", "1"):
                self.install(content({**values, tariff: scheduled,
                                      "TOR_DIRECT_SINGLE_READER_ENABLED": direct}))
                original = self.runtime.read_bytes()
                self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
                self.assertEqual(self.runtime.read_bytes(), original)

    def test_diagnostics_report_invalid_database_without_echoing_url(self):
        invalid = DB_LINE.replace("127.0.0.1", "private-host.invalid")
        self.db.write_text(invalid + "\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parameter=DATABASE_URL reason=invalid-local-database-url", result.stderr)
        self.assertNotIn("private-host.invalid", result.stderr)
        self.assertEqual(result.stdout, "")

    def test_diagnostics_for_split_duplicates_and_valid_configuration(self):
        self.db.write_text(DB_LINE + "\nAWS_REGION=ru-central1\n")
        self.install("AWS_REGION=ru-central1\n")
        original = self.runtime.read_bytes()
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("file=tor-runtime.env line=1 parameter=AWS_REGION reason=duplicate-across-files",
                      result.stderr)
        self.assertEqual(self.runtime.read_bytes(), original)
        self.install(f"TOR_S3_ADMIN_MASTER_KEY={MASTER}\n")
        original = self.runtime.read_bytes()
        result = self.guard(diagnostic=True)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "TOR_RUNTIME_ENV_OK\n")
        self.assertEqual(result.stderr, "")
        self.assertEqual(self.runtime.read_bytes(), original)
        self.assertEqual(self.dropin.read_bytes(), TEMPLATE)
        self.assertEqual(self.guard().returncode, 0)

    def test_diagnostic_entry_point_is_root_only_and_never_falls_through(self):
        block = SOURCE.split("# TOR_RUNTIME_ENV_DIAGNOSTIC_BEGIN\n", 1)[1].split(
            "# TOR_RUNTIME_ENV_DIAGNOSTIC_END", 1)[0]
        self.assertLess(SOURCE.index("# TOR_RUNTIME_ENV_DIAGNOSTIC_BEGIN"),
                        SOURCE.index("require_current_main_sha\n"))
        for uid, guard_status, expected in ((1000, 0, 2), (0, 0, 0), (0, 1, 1)):
            with self.subTest(uid=uid, guard_status=guard_status):
                harness = f"id() {{ echo {uid}; }}\n" + (
                    'validate_runtime_configuration() {\n'
                    '  [[ "$*" == "/etc/tor /etc/systemd/system/tor-web.service.d diagnostic" ]] || exit 98\n'
                    '  echo "GUARD_CALLED"\n'
                    f'  return {guard_status}\n'
                    '}\n'
                ) + block + "\nexit 99\n"
                result = subprocess.run(["bash", "-euo", "pipefail", "-c", harness,
                                         "go-live", "--check-runtime"],
                                        capture_output=True, text=True, timeout=5)
                self.assertEqual(result.returncode, expected)
                self.assertEqual("GUARD_CALLED" in result.stdout, uid == 0)

    def test_mail_staged_keys_and_disabled_flags_need_no_systemd_query(self):
        self.stop_reply.unlink()
        self.install(MAIL_KEYS + "".join(name + "=0\n" for name in MAIL_FLAGS))
        original = self.runtime.read_bytes()
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        self.assertEqual(self.guard().returncode, 0)
        self.assertEqual(self.runtime.read_bytes(), original)

    def test_mail_complete_configuration_requires_effective_stop_budget(self):
        self.install(MAIL_KEYS + MAIL_ON)
        for reply in ("2min 10s\n", "2min 30s\n", "3min\n", "150s\n"):
            with self.subTest(reply=reply):
                self.stop_reply.write_text(reply)
                self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        for reply in ("90s\n", "2min 9s\n", "3min 1s\n", "infinity\n",
                      "2min 90s\n", "150s\nunexpected\n", ""):
            with self.subTest(reply=reply):
                self.stop_reply.write_text(reply)
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("reason=invalid-effective-mail-stop-budget", result.stderr)
        self.stop_reply.unlink()
        self.assertNotEqual(self.guard().returncode, 0)

    def test_mail_single_managed_switch_and_legacy_compatibility(self):
        self.install(MAIL_KEYS + MAIL_FLAGS[2] + "=1\n")
        original = self.runtime.read_bytes()
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        self.assertEqual(self.guard().returncode, 0)
        self.assertEqual(self.runtime.read_bytes(), original)
        # Both independent product choices retain their existing prerequisites.
        self.install(MAIL_KEYS + MAIL_FLAGS[2] + "=1\n" +
                     "".join(name + "=1\n" for name in PRODUCT_FLAGS))
        self.assertEqual(self.guard().returncode, 0)
        for row in MAIL_KEYS.splitlines():
            self.install(MAIL_FLAGS[2] + "=1\n" + MAIL_KEYS.replace(row + "\n", ""))
            self.assertNotEqual(self.guard().returncode, 0)
        self.install(MAIL_KEYS + MAIL_FLAGS[2] + "=1\n")
        self.stop_reply.write_text("90s\n")
        self.assertIn("reason=invalid-effective-mail-stop-budget",
                      self.guard(diagnostic=True).stderr)
        self.stop_reply.write_text("150s\n")
        for legacy in MAIL_FLAGS[:2]:
            for bit in (0, 1):
                self.install(MAIL_KEYS + MAIL_FLAGS[2] + "=1\n" +
                             f"{legacy}={bit}\n")
                self.assertNotEqual(self.guard().returncode, 0)
        self.install(MAIL_KEYS + MAIL_ON)
        self.assertEqual(self.guard().returncode, 0)
        self.stop_reply.unlink()
        self.install(MAIL_FLAGS[2] + "=0\n")
        self.assertEqual(self.guard().returncode, 0)
        self.install(MAIL_FLAGS[2] + "=invalid\n")
        self.assertNotEqual(self.guard().returncode, 0)

    def test_mail_partial_enablement_and_missing_required_settings_refused(self):
        for name in MAIL_FLAGS[:2]:
            self.install(MAIL_KEYS + name + "=1\n")
            self.assertNotEqual(self.guard().returncode, 0)
        for row in MAIL_KEYS.splitlines():
            self.install(MAIL_ON + MAIL_KEYS.replace(row + "\n", ""))
            result = self.guard(diagnostic=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("REFUSE_RUNTIME_ENV", result.stderr)

    def test_mail_invalid_keys_versions_addresses_and_duplicates_refused(self):
        zero = base64.b64encode(bytes(32)).decode()
        reused = base64.b64encode(bytes.fromhex(MAIL_QUOTA)).decode()
        cases = (
            MAIL_KEYS.replace(MAIL_QUOTA, "0" * 64),
            MAIL_KEYS.replace(MAIL_QUOTA, "a" * 63),
            MAIL_KEYS.replace(MAIL_MASTER, zero),
            MAIL_KEYS.replace(MAIL_MASTER, reused),
            MAIL_KEYS.replace(MAIL_MASTER, "bad-secret"),
            MAIL_KEYS.replace("VERSION=1", "VERSION=0"),
            MAIL_KEYS.replace("VERSION=1", "VERSION=2147483648"),
            MAIL_KEYS.replace(MAIL_RECIPIENT, "Bad@example.invalid"),
            MAIL_KEYS.replace(MAIL_RECIPIENT, "bad..local@example.invalid"),
            MAIL_KEYS.replace(MAIL_RECIPIENT, "bad@localhost"),
            MAIL_KEYS.replace(MAIL_RECIPIENT, "bad@a.123"),
            MAIL_KEYS.replace(MAIL_RECIPIENT, "bad@-a.example"),
            MAIL_KEYS.replace(MAIL_RECIPIENT, "bad@example.invalid,other@example.invalid"),
            MAIL_KEYS + "TOR_PASSWORD_RESET_ENABLED=2\n",
            MAIL_KEYS + f"TOR_MAIL_QUOTA_KEY={MAIL_QUOTA}\n",
        )
        for index, content in enumerate(cases):
            with self.subTest(index=index):
                self.install(content)
                self.assertNotEqual(self.guard(diagnostic=True).returncode, 0)
        self.db.write_text(DB_LINE + f"\nTOR_MAIL_QUOTA_KEY={MAIL_QUOTA}\n")
        self.install(MAIL_KEYS)
        self.assertIn("reason=duplicate-across-files", self.guard(diagnostic=True).stderr)

    def test_product_mail_exhaustive_boolean_selection(self):
        # Exercise the actual release guard, not a second implementation.
        # All 64 combinations of the existing managed and product flags.
        from itertools import product

        for bits in product((0, 1), repeat=6):
            reset, queue, worker, capture, registration, support = bits
            with self.subTest(bits=bits):
                self.install(MAIL_KEYS + "".join(
                    f"{name}={bit}\n"
                    for name, bit in zip(MAIL_FLAGS + PRODUCT_FLAGS, bits)
                ))
                managed = reset == queue == worker == 1
                expected = ((managed or not (reset or queue or worker
                                              or registration or support))
                            and (not registration or bool(capture)))
                result = self.guard(diagnostic=True)
                self.assertEqual(result.returncode == 0, expected, result.stderr)
                if expected:
                    self.assertEqual(result.stdout, "TOR_RUNTIME_ENV_OK\n")

    def test_capture_only_requires_quota_key_not_worker_or_stop_budget(self):
        self.stop_reply.unlink()
        self.install(PRODUCT_FLAGS[0] + "=1\n")
        result = self.guard(diagnostic=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("reason=missing-TOR_MAIL_QUOTA_KEY", result.stderr)
        self.install(f"TOR_MAIL_QUOTA_KEY={MAIL_QUOTA}\n" + PRODUCT_FLAGS[0] + "=1\n")
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        self.assertEqual(self.guard().returncode, 0)

    def test_product_dispatch_requires_complete_runtime_and_effective_stop_budget(self):
        for name in PRODUCT_FLAGS[1:]:
            with self.subTest(name=name):
                self.install(MAIL_KEYS + PRODUCT_FLAGS[0] + "=1\n" + name + "=1\n")
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                for required in MAIL_FLAGS:
                    self.assertIn("reason=requires-" + required, result.stderr)
                self.install(MAIL_KEYS + MAIL_ON + PRODUCT_FLAGS[0] + "=1\n" + name + "=1\n")
                self.stop_reply.write_text("90s\n")
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("reason=invalid-effective-mail-stop-budget", result.stderr)
                self.stop_reply.write_text("150s\n")
                self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
                self.assertEqual(self.guard().returncode, 0)

    def test_product_mail_flags_disabled_invalid_duplicate_and_unknown(self):
        self.stop_reply.unlink()
        self.install("".join(name + "=0\n" for name in PRODUCT_FLAGS))
        self.assertEqual(self.guard(diagnostic=True).stdout, "TOR_RUNTIME_ENV_OK\n")
        for name in PRODUCT_FLAGS:
            with self.subTest(name=name):
                self.install(name + "=true\n")
                result = self.guard(diagnostic=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("reason=expected-boolean-01", result.stderr)
                self.db.write_text(DB_LINE + "\n" + name + "=0\n")
                self.install(name + "=0\n")
                self.assertIn("reason=duplicate-across-files", self.guard(diagnostic=True).stderr)
                self.db.write_text(DB_LINE + "\n")
        # No implicit activation of future sources or optional cloud relay.
        for name in ("TOR_MAIL_NEWS_DISPATCH_ENABLED", "TOR_MAIL_POSTBOX_RELAY_ENABLED"):
            self.install(name + "=1\n")
            result = self.guard(diagnostic=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("parameter=unknown reason=unsupported-parameter", result.stderr)

    def test_guard_precedes_migration_and_restart(self):
        self.assertLess(SOURCE.index('validate_runtime_configuration "$secret_dir" /etc'),
                        SOURCE.index('bash "$migration_script" "$sha"'))
        self.assertLess(SOURCE.index('validate_runtime_configuration "$secret_dir" "$dropin_dir"'),
                        SOURCE.index('mv -Tf "$tmp" /opt/tor/current'))
        self.assertIn("EnvironmentFile=/etc/tor/tor-app.env", SOURCE)
        self.assertIn('PGPASSWORD="$app_password" psql -X -w', SOURCE)
        self.assertLess(SOURCE.index('PGPASSWORD="$app_password" psql'),
                        SOURCE.index('bash "$migration_script" "$sha"'))
        self.assertIn('validate_runtime_configuration "$secret_dir" "$dropin_dir" >/dev/null',
                      SOURCE)
        self.assertNotIn('app_line=$(cat "$app_secret")', SOURCE)
        self.assertEqual(TEMPLATE, b"[Service]\nEnvironmentFile=/etc/tor/tor-runtime.env\n")


if __name__ == "__main__":
    unittest.main()
