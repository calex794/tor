#!/usr/bin/env bash
# TOR: one-time go-live from S0 RAM demo to real PostgreSQL runtime.
# Run only on the dedicated TOR VPS as root with a verified staged main SHA.
set -Eeuo pipefail
umask 077

# TOR_RUNTIME_ENV_GUARD_BEGIN
# Accept previously documented combined app settings as well as the optional
# operator-installed runtime pair. Never source either file as shell or rewrite
# it. Stdout is private: the caller captures only the validated DB password.
validate_runtime_configuration() {
  local app_file="$1/tor-app.env" mode="${3:-release}"
  local runtime_file="$1/tor-runtime.env" runtime_dropin="$2/30-runtime.conf"
  [[ "$mode" == release || "$mode" == diagnostic || "$mode" == canonical ]] || return 2
  if [[ -L "$1" || $(stat -c '%U:%G:%a' "$1" 2>/dev/null) != root:root:700 ]]; then
    echo 'REFUSE_RUNTIME_ENV: unsafe secret directory /etc/tor' >&2
    return 1
  fi
  if [[ -L "$app_file" || ! -f "$app_file" ||
        $(stat -c '%U:%G:%a:%h' "$app_file" 2>/dev/null) != root:root:600:1 ]]; then
    echo 'REFUSE_RUNTIME_ENV: missing or unsafe tor-app.env' >&2
    return 1
  fi
  if [[ ! -e "$runtime_file" && ! -L "$runtime_file" &&
        ! -e "$runtime_dropin" && ! -L "$runtime_dropin" ]]; then
    runtime_file=""
  else
    if [[ -L "$2" || $(stat -c '%U:%G:%a' "$2" 2>/dev/null) != root:root:755 ]]; then
      echo 'REFUSE_RUNTIME_ENV: unsafe runtime drop-in directory' >&2
      return 1
    fi
    if [[ -L "$runtime_file" || ! -f "$runtime_file" ||
          $(stat -c '%U:%G:%a:%h' "$runtime_file" 2>/dev/null) != root:root:600:1 ]]; then
      echo 'REFUSE_RUNTIME_ENV: missing or unsafe tor-runtime.env' >&2
      return 1
    fi
    if [[ -L "$runtime_dropin" || ! -f "$runtime_dropin" ||
          $(stat -c '%U:%G:%a:%h' "$runtime_dropin" 2>/dev/null) != root:root:644:1 ]]; then
      echo 'REFUSE_RUNTIME_ENV: missing or unsafe 30-runtime.conf' >&2
      return 1
    fi
    if ! cmp -s "$runtime_dropin" <(printf '[Service]\nEnvironmentFile=/etc/tor/tor-runtime.env\n'); then
      echo 'REFUSE_RUNTIME_ENV: unexpected runtime systemd drop-in' >&2
      return 1
    fi
  fi
  # A deliberately small subset of systemd EnvironmentFile: unquoted ASCII
  # assignments and UTF-8 comments. Never relax credential/value validation.
  # Refuse unknown/duplicate names, continuation, expansion and raw diagnostics.
  if ! python3 -I - "$app_file" "$runtime_file" "$mode" <<'PY'
import base64
import binascii
import re
import subprocess
import sys
from pathlib import Path

flags = {
    "TOR_AUTH_TRUST_NGINX_REAL_IP",
    "TOR_PAID_GRANTS_ENABLED", "TOR_PAID_AUTHOR_PUBLISH_ENABLED",
    "TOR_PAID_AUTHOR_S3_ONLY_ENABLED", "TOR_FREE_PACK_READER_ENABLED",
    "TOR_DROP_U_SELECTED_READER_ENABLED", "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED",
    "TOR_DIRECT_SINGLE_READER_ENABLED",
    "TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED", "TOR_DROP_PACK_WORKER_ENABLED",
    "TOR_DROP_PACK_PLANNER_ENABLED", "TOR_DROP_PACK_CUTOVER_ENABLED",
    # META-IMPORT: default-on, user-requested metadata egress; explicit 0 stops it.
    "TOR_BOOK_METADATA_IMPORT_ENABLED",
    # AVAIL: compatible 0/1 overrides for default-on product capabilities.
    # This list does not admit financial, external delivery or storage cutover gates.
    "TOR_RECOMMENDATIONS_ENABLED", "TOR_EDITORIAL_PROMOTION_ENABLED",
    "TOR_LAYER_PAGES_ENABLED", "TOR_S020_ACCESS_EDITOR_ENABLED",
    "TOR_MOD_OVERDUE_OBSERVER_ENABLED", "TOR_COVER_WORKER_ENABLED",
    "TOR_CHAPTER_IMPORT_WORKER_ENABLED", "TOR_SCHEDULED_RELEASE_WORKER_ENABLED",
    "TOR_GUEST_PREFIX_WORKER_ENABLED",
    "TOR_PASSWORD_RESET_ENABLED", "TOR_PASSWORD_RESET_QUEUE_ENABLED",
    "TOR_MAIL_DISPATCH_WORKER_ENABLED",
    "TOR_MAIL_CAPTURE_REGISTRATION", "TOR_MAIL_REGISTRATION_DISPATCH_ENABLED",
    "TOR_MAIL_SUPPORT_DISPATCH_ENABLED",
    # S060: projection and external sender are independently opt-in.
    "TOR_INDEXNOW_ENABLED", "TOR_INDEXNOW_SEND_ENABLED",
}
mail_capture = "TOR_MAIL_CAPTURE_REGISTRATION"
mail_registration = "TOR_MAIL_REGISTRATION_DISPATCH_ENABLED"
mail_support = "TOR_MAIL_SUPPORT_DISPATCH_ENABLED"
mail_flags = (
    "TOR_PASSWORD_RESET_ENABLED", "TOR_PASSWORD_RESET_QUEUE_ENABLED",
    "TOR_MAIL_DISPATCH_WORKER_ENABLED",
)
mail_key = "TOR_MAIL_QUOTA_KEY"
mail_master = "TOR_POSTBOX_PROFILE_MASTER_KEY"
mail_version = "TOR_POSTBOX_PROFILE_KEY_VERSION"
mail_recipient = "TOR_MAIL_OPERATOR_TEST_RECIPIENT"
buckets = {
    "TOR_FREE_S3_BUCKET", "TOR_CHAPTER_IMPORT_S3_BUCKET",
    "TOR_COVER_S3_BUCKET", "TOR_PAID_S3_BUCKET",
}
origins = {"TOR_FREE_S3_PUBLIC_ORIGIN", "TOR_PAID_S3_PUBLIC_ORIGIN"}
keyring = {"TOR_CONTENT_KEK_V1", "TOR_CONTENT_KEK_V2"}
seo_mode = "TOR_SEO_MODE"
seo_ready = "TOR_SEO_HTTP_READY"
chapter_seo_worker = "TOR_CHAPTER_SEO_WORKER_ENABLED"
chapter_seo_ready = "TOR_CHAPTER_SEO_HTTP_READY"
chapter_seo_generation = "TOR_CHAPTER_SEO_RENDER_GENERATION"
guest_reading_pilot = "TOR_GUEST_READING_PILOT_BOOK_ID"
allowed = flags | buckets | origins | keyring | {
    seo_mode, seo_ready, chapter_seo_worker, chapter_seo_ready, chapter_seo_generation,
    guest_reading_pilot, "TOR_ADMISSION_MODE", "TOR_METRICS_TOKEN",
} | {
    "AWS_REGION", "AWS_ENDPOINT_URL_S3", "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY", "TOR_S3_ADMIN_MASTER_KEY",
    "TOR_CONTENT_ACTIVE_KEK_ID",
    mail_key, mail_master, mail_version, mail_recipient,
    "TOR_INDEXNOW_KEY",
}

# Report only fixed filenames, line numbers, reviewed variable names and
# static reason codes. In particular, an unknown identifier could itself be
# a secret, so never echo it (or a raw line, value or exception message).
known_names = allowed | {
    "DATABASE_URL", "TOR_AUTH_ENABLED", "TOR_DEMO_MODE",
    "TOR_LISTEN_ADDR", "LD_PRELOAD",
}
problems = []


def check(ok, reason, file, line=0, name=None):
    if not ok:
        safe_name = name if name in known_names else "unknown"
        problems.append(
            f"TOR_RUNTIME_ENV_DIAG file={file} line={line} "
            f"parameter={safe_name} reason={reason}"
        )
    return bool(ok)


db_url = re.compile(
    r"postgresql://tor_app:([0-9a-f]{64})@127[.]0[.]0[.]1:5432/tor[?]sslmode=disable"
)


def read_env(path, *, app):
    file = "tor-app.env" if app else "tor-runtime.env"
    values, locations, seen = {}, {}, set()
    try:
        with Path(path).open("rb") as stream:
            raw = stream.read(65537)
    except OSError:
        check(False, "unreadable-file", file)
        return values, locations
    if not check(0 < len(raw) <= 65536, "empty-or-oversized-file", file):
        return values, locations
    # Preserve the old DB-only file's acceptance with or without final LF.
    check(app or raw.endswith(b"\n"), "missing-final-lf", file)
    try:
        lines = raw.decode("utf-8").split("\n")
    except UnicodeDecodeError as exc:
        check(False, "invalid-utf8-file", file, raw.count(b"\n", 0, exc.start) + 1)
        return values, locations
    for number, line in enumerate(lines, 1):
        if not line.strip(" ") or line.lstrip(" ").startswith("#"):
            check(not re.search(r"[\x00-\x1f\x7f]", line),
                  "control-character", file, number)
            continue
        match = re.fullmatch(r"([A-Z][A-Z0-9_]*)=(.*)", line)
        if not check(match is not None, "invalid-assignment", file, number):
            continue
        name, value = match.groups()
        if not check(name not in seen, "duplicate-parameter", file, number, name):
            continue
        seen.add(name)
        if app and name == "DATABASE_URL":
            if not check(db_url.fullmatch(value), "invalid-local-database-url",
                         file, number, name):
                continue
        else:
            if not check(name in allowed, "unsupported-parameter", file, number, name):
                continue
            # Only the explicitly allowlisted operator mailbox admits '@'.
            syntax = (r"[a-z0-9._+@-]{1,254}" if name == mail_recipient
                      else r"[A-Za-z0-9+/=_:.-]{1,2048}")
            if not check(re.fullmatch(syntax, value),
                         "invalid-value-syntax", file, number, name):
                continue
        values[name] = value
        locations[name] = (file, number)
    check(bool(values), "no-valid-assignments", file)
    return values, locations


def valid_mail_recipient(value):
    # Conservative subset of the application's canonical ASCII transport
    # address policy. Syntax does NOT establish ownership or deliverability.
    local, sep, domain = value.partition("@")
    if (not sep or not re.fullmatch(r"[a-z0-9._+-]{1,64}", local)
            or local.startswith(".") or local.endswith(".") or ".." in local
            or "." not in domain or domain.rsplit(".", 1)[-1].isdigit()):
        return False
    return all(re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
               for label in domain.split("."))


def mail_stop_budget_ok():
    # Read effective service configuration, never the environment/credentials.
    # systemctl formats integral seconds as e.g. "2min 30s".
    try:
        result = subprocess.run(
            ["systemctl", "show", "tor-web.service", "--property=TimeoutStopUSec", "--value"],
            capture_output=True, text=True, timeout=5, check=True,
        )
        match = re.fullmatch(r"(?:(\d{1,3})min(?: (\d{1,2})s)?|(\d{1,3})s)\n?",
                             result.stdout)
        if not match:
            return False
        minutes, seconds, total = match.groups()
        if seconds and int(seconds) >= 60:
            return False
        duration = int(total) if total else int(minutes) * 60 + int(seconds or "0")
        # A bounded 130–180s stop budget leaves room for the 95s mail
        # drain and other collectors, without an unbounded release stop.
        return 130 <= duration <= 180
    except (OSError, ValueError, subprocess.SubprocessError):
        return False


def validate(values, locations):
    def setting(ok, name, reason):
        file, line = locations[name]
        return check(ok, reason, file, line, name)

    for name, value in values.items():
        if name in flags or name in {seo_ready, chapter_seo_worker, chapter_seo_ready}:
            setting(value in {"0", "1"}, name, "expected-boolean-01")
        elif name == "TOR_ADMISSION_MODE":
            setting(value in {"off", "observe", "enforce"}, name, "invalid-admission-mode")
        elif name == "TOR_METRICS_TOKEN":
            setting(re.fullmatch(r"[A-Za-z0-9_-]{32,256}", value),
                    name, "invalid-metrics-token")
        elif name == chapter_seo_generation:
            setting(re.fullmatch(r"[1-9][0-9]{0,18}", value)
                    and int(value) <= 9223372036854775807,
                    name, "invalid-chapter-seo-generation")
        elif name == guest_reading_pilot:
            setting(value == "0" or (re.fullmatch(r"[1-9][0-9]{0,18}", value)
                    and int(value) <= 9223372036854775807),
                    name, "invalid-guest-reading-pilot-book")
        elif name == seo_mode:
            setting(value in {"disabled", "pilot", "public", "prepare-chapters",
                              "public-books", "public-books-prepare",
                              "public-chapters"}, name, "invalid-seo-mode")
        elif name in buckets:
            setting(re.fullmatch(r"[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]", value)
                    and ".." not in value, name, "invalid-bucket-name")
        elif name in origins:
            setting(re.fullmatch(r"https://[a-zA-Z0-9](?:[a-zA-Z0-9.-]*[a-zA-Z0-9])?", value)
                    and ".." not in value, name, "invalid-https-origin")
        elif name == "AWS_REGION":
            setting(re.fullmatch(r"[a-z0-9-]{2,64}", value), name, "invalid-region")
        elif name == "AWS_ENDPOINT_URL_S3":
            setting(value == "https://storage.yandexcloud.net", name, "unsupported-s3-endpoint")
        elif name == "AWS_ACCESS_KEY_ID":
            setting(8 <= len(value) <= 128, name, "invalid-access-key-length")
        elif name == "AWS_SECRET_ACCESS_KEY":
            setting(16 <= len(value) <= 256, name, "invalid-secret-key-length")
        elif name == "TOR_INDEXNOW_KEY":
            setting(re.fullmatch(r"[0-9a-f]{32}", value) and value != "0" * 32,
                    name, "invalid-indexnow-key")
        elif name == mail_key:
            setting(re.fullmatch(r"[0-9a-f]{64}", value) and value != "0" * 64,
                    name, "invalid-mail-quota-key")
        elif name == mail_version:
            setting(re.fullmatch(r"[1-9][0-9]{0,9}", value)
                    and int(value) <= 2147483647, name, "invalid-mail-key-version")
        elif name == mail_recipient:
            setting(valid_mail_recipient(value), name, "invalid-operator-mailbox")
        elif name in {"TOR_S3_ADMIN_MASTER_KEY", mail_master} or name in keyring:
            try:
                if name in {"TOR_S3_ADMIN_MASTER_KEY", mail_master}:
                    key = base64.b64decode(value, validate=True)
                    canonical = base64.b64encode(key).decode()
                else:
                    key = base64.b64decode(value + "=", altchars=b"-_", validate=True)
                    canonical = base64.urlsafe_b64encode(key).decode().rstrip("=")
                valid = (len(key) == 32 and canonical == value
                         and (name != mail_master or any(key)))
            except (ValueError, binascii.Error):
                valid = False
            setting(valid, name, "invalid-key-encoding")
        elif name == "TOR_CONTENT_ACTIVE_KEK_ID":
            setting(value in {"content-kek-v1", "content-kek-v2"},
                    name, "invalid-active-kek-id")
    # The explicit named scope replaces three legacy switches only when
    # the operator chooses it. Old public mode remains staged/default-off.
    mode = values.get(seo_mode, "disabled")
    explicit_scope = mode in {"prepare-chapters", "public-books",
                              "public-books-prepare", "public-chapters"}
    if explicit_scope:
        for legacy in (seo_ready, chapter_seo_ready, chapter_seo_worker):
            setting(legacy not in values, seo_mode, "conflicting-legacy-" + legacy)
    public_policy = mode == "public" or explicit_scope
    book_http = (mode in {"public-books", "public-books-prepare", "public-chapters"} if explicit_scope
                 else values.get(seo_ready) == "1")
    chapter_http = (mode == "public-chapters" if explicit_scope
                    else values.get(chapter_seo_ready) == "1")
    if book_http:
        setting(public_policy, seo_mode if explicit_scope else seo_ready,
                "requires-public-seo-mode")
    if values.get("TOR_INDEXNOW_ENABLED") == "1":
        setting(public_policy and book_http, "TOR_INDEXNOW_ENABLED",
                "requires-public-book-seo")
    if values.get("TOR_INDEXNOW_SEND_ENABLED") == "1":
        setting(values.get("TOR_INDEXNOW_ENABLED") == "1",
                "TOR_INDEXNOW_SEND_ENABLED", "requires-indexnow-projection")
        setting("TOR_INDEXNOW_KEY" in values,
                "TOR_INDEXNOW_SEND_ENABLED", "requires-indexnow-key")
    # Chapter preparation may prewarm receipts before chapter HTTP publication.
    # This single-service VPS guard does not accept a detached worker profile:
    # publication needs a managed worker, one reviewed generation and PACK
    # fallback for full session-bound/non-SEO readers. No flags are installed.
    tariff_requested = values.get("TOR_DROP_U_SCHEDULED_TARIFF_ENABLED") == "1"
    chapter_seo_preparation = (
        tariff_requested or mode in {"prepare-chapters", "public-books-prepare", "public-chapters"}
        if explicit_scope else
        values.get(chapter_seo_worker, "1" if tariff_requested else "0") == "1"
    )
    for name, enabled in ((chapter_seo_worker, chapter_seo_preparation),
                          (chapter_seo_ready, chapter_http)):
        if enabled:
            # Attribute implied prerequisites to the explicit selector.
            source = (seo_mode if explicit_scope else name if name in locations
                      else "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED")
            setting(public_policy, source, "requires-public-seo-mode")
            for required in (chapter_seo_generation, "TOR_FREE_S3_BUCKET",
                             "TOR_FREE_S3_PUBLIC_ORIGIN"):
                setting(required in values, source, "missing-" + required)
    if chapter_http:
        source = seo_mode if explicit_scope else chapter_seo_ready
        setting(book_http, source, "requires-" + seo_ready)
        setting(values.get("TOR_FREE_PACK_READER_ENABLED") == "1", source,
                "requires-TOR_FREE_PACK_READER_ENABLED")
        setting(chapter_seo_preparation, source, "requires-" + chapter_seo_worker)
    if values.get(guest_reading_pilot, "0") != "0":
        setting(chapter_http, guest_reading_pilot, "requires-" + chapter_seo_ready)
        setting(values.get("TOR_GUEST_PREFIX_WORKER_ENABLED") == "1",
                guest_reading_pilot, "requires-TOR_GUEST_PREFIX_WORKER_ENABLED")
    if (mail_master in values) != (mail_version in values):
        name = mail_master if mail_master in values else mail_version
        setting(False, name, "incomplete-mail-master-key-pair")
    # These are independent long-lived keys. Never reuse quota material as
    # profile encryption material (or vice versa).
    if mail_key in values and mail_master in values:
        try:
            different = bytes.fromhex(values[mail_key]) != base64.b64decode(
                values[mail_master], validate=True)
        except (ValueError, binascii.Error):
            different = False
        setting(different, mail_master, "reused-or-invalid-mail-key-material")
    # Capture alone only records keyed signup evidence. It does not enqueue
    # or authorize delivery. Product dispatch requires the complete managed
    # runtime and, for registration, explicit capture.
    if values.get(mail_capture) == "1":
        setting(mail_key in values, mail_capture, "missing-" + mail_key)
    if values.get(mail_registration) == "1":
        setting(values.get(mail_capture) == "1", mail_registration,
                "requires-" + mail_capture)
    selected = [name for name in (*mail_flags, mail_registration, mail_support)
                if values.get(name) == "1"]
    if selected:
        # The single worker selector implies both ingress selectors ONLY
        # when neither legacy setting is present. A partial explicit legacy
        # configuration is still refused. Never enable the historical MTA.
        managed_shorthand = (
            values.get("TOR_MAIL_DISPATCH_WORKER_ENABLED") == "1"
            and "TOR_PASSWORD_RESET_ENABLED" not in values
            and "TOR_PASSWORD_RESET_QUEUE_ENABLED" not in values
        )
        for required in mail_flags:
            setting(managed_shorthand or values.get(required) == "1",
                    selected[0], "requires-" + required)
        for required in (mail_key, mail_master, mail_version, mail_recipient):
            setting(required in values, selected[0], "missing-" + required)
        if not problems:
            setting(mail_stop_budget_ok(), selected[0], "invalid-effective-mail-stop-budget")
    if ("AWS_ACCESS_KEY_ID" in values) != ("AWS_SECRET_ACCESS_KEY" in values):
        name = "AWS_ACCESS_KEY_ID" if "AWS_ACCESS_KEY_ID" in values else "AWS_SECRET_ACCESS_KEY"
        setting(False, name, "incomplete-aws-credential-pair")
    if "TOR_CONTENT_KEK_V2" in values:
        setting("TOR_CONTENT_KEK_V1" in values, "TOR_CONTENT_KEK_V2", "missing-kek-v1")
        if "TOR_CONTENT_KEK_V1" in values:
            setting(values["TOR_CONTENT_KEK_V1"] != values["TOR_CONTENT_KEK_V2"],
                    "TOR_CONTENT_KEK_V2", "duplicate-kek-material")
    if values.get("TOR_CONTENT_ACTIVE_KEK_ID") in {"content-kek-v1", "content-kek-v2"}:
        required = ("TOR_CONTENT_KEK_V2" if values["TOR_CONTENT_ACTIVE_KEK_ID"] == "content-kek-v2"
                    else "TOR_CONTENT_KEK_V1")
        setting(required in values, "TOR_CONTENT_ACTIVE_KEK_ID", "missing-active-kek")
    # The authenticated startup wires FREE grants whenever a FREE bucket is
    # configured; its browser origin must be provided, never guessed.
    if "TOR_FREE_S3_BUCKET" in values:
        setting("TOR_FREE_S3_PUBLIC_ORIGIN" in values, "TOR_FREE_S3_BUCKET",
                "missing-TOR_FREE_S3_PUBLIC_ORIGIN")
    # Explicit planning/cutover implies only the candidate worker when its
    # switch is absent. Never infer the reader or the mutating cutover.
    pack_worker = "TOR_DROP_PACK_WORKER_ENABLED"
    pack_planner = "TOR_DROP_PACK_PLANNER_ENABLED"
    pack_cutover = "TOR_DROP_PACK_CUTOVER_ENABLED"
    planning = values.get(pack_planner) == "1"
    activating = values.get(pack_cutover) == "1"
    effective_pack_worker = values.get(
        pack_worker, "1" if planning or activating else "0"
    ) == "1"
    for dependent, enabled in ((pack_planner, planning), (pack_cutover, activating)):
        if enabled:
            setting(effective_pack_worker, dependent, "requires-" + pack_worker)
    if effective_pack_worker:
        source = pack_worker if pack_worker in values else (
            pack_planner if planning else pack_cutover
        )
        setting("TOR_FREE_S3_BUCKET" in values, source, "missing-TOR_FREE_S3_BUCKET")
    if activating:
        setting(values.get("TOR_FREE_PACK_READER_ENABLED") == "1", pack_cutover,
                "requires-TOR_FREE_PACK_READER_ENABLED")
    if values.get("TOR_PAID_GRANTS_ENABLED") == "1":
        for required in ("TOR_CONTENT_KEK_V1", "TOR_PAID_S3_BUCKET", "TOR_PAID_S3_PUBLIC_ORIGIN"):
            setting(required in values, "TOR_PAID_GRANTS_ENABLED", "missing-" + required)
    author_flag = "TOR_PAID_AUTHOR_PUBLISH_ENABLED"
    s3_only_flag = "TOR_PAID_AUTHOR_S3_ONLY_ENABLED"
    grants = values.get("TOR_PAID_GRANTS_ENABLED") == "1"
    # The protected writer is the default after explicit grant admission;
    # either explicit author selector retains its historical behavior.
    s3_only = values.get(s3_only_flag, "1" if grants and author_flag not in values else "0") == "1"
    author = values.get(author_flag, "1" if s3_only else "0") == "1"
    # Inferred selectors have no source line. Report the explicit setting
    # that activated the mode, including grant-only default-on profiles.
    s3_source = s3_only_flag if s3_only_flag in values else "TOR_PAID_GRANTS_ENABLED"
    author_source = author_flag if author_flag in values else s3_source
    if author:
        setting(grants, author_source, "paid-grants-not-enabled")
    if s3_only:
        setting(author, s3_source, "paid-author-not-enabled")
    selected_reader = "TOR_DROP_U_SELECTED_READER_ENABLED"
    scheduled_tariff = "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED"
    if values.get(selected_reader) == "1":
        setting(values.get("TOR_PAID_GRANTS_ENABLED") == "1", selected_reader,
                "requires-TOR_PAID_GRANTS_ENABLED")
        for required in ("TOR_FREE_S3_BUCKET", "TOR_FREE_S3_PUBLIC_ORIGIN"):
            setting(required in values, selected_reader, "missing-" + required)
    direct_single = "TOR_DIRECT_SINGLE_READER_ENABLED"
    if values.get(direct_single) == "1":
        setting(values.get(selected_reader) == "1", direct_single,
                "requires-" + selected_reader)
        setting(s3_only, direct_single, "requires-" + s3_only_flag)
        # Keep existing PACK readable and inactive build jobs independent.
        # Do not silently override an explicit automatic placement request.
        for automatic in (pack_planner, pack_cutover, "TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED"):
            setting(values.get(automatic) != "1", direct_single, "conflicts-" + automatic)
    if values.get(scheduled_tariff) == "1":
        # Explicit tariff admission requires both derivative workers.
        # Missing derivative switches imply strict preparation; a deliberate
        # stop still contradicts the dependent profile. The binary probes
        # provider/schema readiness before starting the tariff worker.
        setting(values.get(selected_reader) == "1", scheduled_tariff,
                "requires-" + selected_reader)
        setting(s3_only, scheduled_tariff, "requires-" + s3_only_flag)
        prefix_worker = "TOR_GUEST_PREFIX_WORKER_ENABLED"
        setting(values.get(prefix_worker, "1") == "1", scheduled_tariff,
                "requires-" + prefix_worker)
        setting(chapter_seo_preparation, scheduled_tariff, "requires-" + chapter_seo_worker)



def canonical_plan(values, locations):
    """Report only reviewed selectors; never edit a file or echo other values.

    Called after the complete existing production guard accepts the input.
    Preserve the effective behavior, not merely the number of assignments.
    """
    removals, blockers = set(), {}
    replacements = {}

    def remove(name):
        if name in values:
            removals.add(name)

    # A valid managed mail profile is either complete or entirely off.
    # Both historical ingress flags can be omitted together.
    for name in mail_flags[:2]:
        remove(name)

    author = "TOR_PAID_AUTHOR_PUBLISH_ENABLED"
    s3 = "TOR_PAID_AUTHOR_S3_ONLY_ENABLED"
    if values.get(author) == "1" and values.get(s3) != "1":
        blockers[author] = "legacy-paid-write-path-needs-storage-acceptance"
    elif (values.get(author) == "0" and s3 not in values
          and values.get("TOR_PAID_GRANTS_ENABLED") == "1"):
        # Removing this explicit stop would now turn on the writer.
        pass
    else:
        remove(author)

    tariff = values.get("TOR_DROP_U_SCHEDULED_TARIFF_ENABLED") == "1"
    mode = values.get(seo_mode, "disabled")
    legacy = (seo_ready, chapter_seo_ready, chapter_seo_worker)
    if mode == "public":
        book = values.get(seo_ready) == "1"
        chapter = values.get(chapter_seo_ready) == "1"
        # Preserve standalone prewarm intent even after a later tariff stop.
        # An omitted worker is only inferred while tariff is enabled.
        standalone_prepare = values.get(chapter_seo_worker) == "1"
        if chapter:
            target = "public-chapters"
        elif book and standalone_prepare:
            target = "public-books-prepare"
        elif book:
            target = "public-books"
        elif standalone_prepare:
            target = "prepare-chapters"
        else:
            target = "public"
        if target != mode:
            replacements[seo_mode] = target
    # In a validated disabled/pilot profile these legacy flags can only
    # select off. Named scopes already forbid mixing the legacy selectors.
    for name in legacy:
        remove(name)

    if tariff and values.get(guest_reading_pilot, "0") == "0":
        remove("TOR_GUEST_PREFIX_WORKER_ENABLED")
    if (values.get("TOR_DROP_PACK_PLANNER_ENABLED") == "1"
            or values.get("TOR_DROP_PACK_CUTOVER_ENABLED") == "1"):
        remove("TOR_DROP_PACK_WORKER_ENABLED")

    # Prove the proposed in-memory configuration still passes the actual
    # guard before printing any actionable changes. Never write either file.
    candidate = {name: value for name, value in values.items() if name not in removals}
    candidate.update(replacements)
    validate(candidate, {name: locations[name] for name in candidate})
    if problems:
        print("TOR_RUNTIME_CANONICAL_BLOCK reason=candidate-validation-failed")
        return False

    for name in sorted(removals):
        file, line = locations[name]
        print(f"TOR_RUNTIME_CANONICAL_REMOVE file={file} line={line} parameter={name}")
    for name, value in sorted(replacements.items()):
        file, line = locations[name]
        print(f"TOR_RUNTIME_CANONICAL_REPLACE file={file} line={line} "
              f"parameter={name} value={value}")
    for name, reason in sorted(blockers.items()):
        file, line = locations[name]
        print(f"TOR_RUNTIME_CANONICAL_BLOCK file={file} line={line} "
              f"parameter={name} reason={reason}")
    if removals and not any(
        name not in removals and file == "tor-runtime.env"
        for name, (file, _) in locations.items()
    ) and any(locations[name][0] == "tor-runtime.env" for name in removals):
        print("TOR_RUNTIME_CANONICAL_NOTE reason=runtime-pair-would-be-empty")
    print(f"TOR_RUNTIME_CANONICAL_SUMMARY remove={len(removals)} "
          f"replace={len(replacements)} blockers={len(blockers)}")
    if removals or replacements or blockers:
        return False
    print("TOR_RUNTIME_CANONICAL_OK")
    return True


try:
    values, locations = read_env(sys.argv[1], app=True)
    check("DATABASE_URL" in values, "missing-valid-database-url", "tor-app.env",
          name="DATABASE_URL")
    password = db_url.fullmatch(values.pop("DATABASE_URL")).group(1) if "DATABASE_URL" in values else None
    if sys.argv[2]:
        separate, other_locations = read_env(sys.argv[2], app=False)
        for name in sorted(values.keys() & separate.keys()):
            file, line = other_locations[name]
            check(False, "duplicate-across-files", file, line, name)
        for name, value in separate.items():
            if name not in values:
                values[name] = value
                locations[name] = other_locations[name]
    validate(values, locations)
    if problems:
        for problem in problems:
            print(problem, file=sys.stderr)
        sys.exit(1)
    if sys.argv[3] == "diagnostic":
        print("TOR_RUNTIME_ENV_OK")
    elif sys.argv[3] == "canonical":
        # Exit 1 for a valid but noncanonical profile, without treating it
        # as an invalid release configuration or exposing the DB password.
        sys.exit(0 if canonical_plan(values, locations) else 1)
    else:
        print(password)
except Exception:
    # No exception trace or text can be allowed to leak secret material.
    print("TOR_RUNTIME_ENV_DIAG reason=internal-validation-error", file=sys.stderr)
    sys.exit(1)
PY
  then
    if [[ "$mode" != canonical ]]; then
      echo 'REFUSE_RUNTIME_ENV: invalid or unsupported runtime settings' >&2
    fi
    return 1
  fi
}
# TOR_RUNTIME_ENV_GUARD_END

# TOR_RUNTIME_ENV_DIAGNOSTIC_BEGIN
# Read-only operator command: no candidate, SQL, network or service actions.
if [[ $# == 1 && ( $1 == --check-runtime || $1 == --check-runtime-canonical ) ]]; then
  if [[ $(id -u) -ne 0 ]]; then
    echo "REFUSE_RUNTIME_ENV: root privileges required" >&2
    exit 2
  fi
  mode=diagnostic
  if [[ $1 == --check-runtime-canonical ]]; then
    mode=canonical
  fi
  validate_runtime_configuration /etc/tor /etc/systemd/system/tor-web.service.d "$mode"
  exit 0
fi
# TOR_RUNTIME_ENV_DIAGNOSTIC_END

sha=${1:-}
recovery=0
forward_release=0
if [[ $# == 2 && $2 == --forward ]]; then
  forward_release=1
elif [[ $# == 3 && $2 == --recover && $3 == --forward ]]; then
  recovery=1; forward_release=1
elif [[ $# == 2 && $2 == --recover ]]; then
  recovery=1
elif [[ $# != 1 ]]; then
  echo "Usage: root bash go-live-postgres-vps.sh <STAGED_MAIN_SHA> [--recover] [--forward] | --check-runtime | --check-runtime-canonical" >&2
  exit 2
fi
if [[ $(id -u) -ne 0 || ! $sha =~ ^[0-9a-f]{40}$ ]]; then
  echo "Refusing: root and a full SHA required" >&2
  exit 2
fi

# TOR_MAIN_SHA_GUARD_BEGIN
# Manual activation stays exact-main; trusted root helpers opt in to forward-only.
require_current_main_sha() {
  if [[ ${forward_release:-0} == 1 ]]; then
    local guard=/usr/local/sbin/tor-release-ancestry
    if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 ]]; then
      # v2 always uses its independently installed immutable helper module,
      # not a Python file delivered by the candidate or the v1 inbox.
      guard=/usr/local/lib/tor-release-v2/release_ancestry.py
      [[ ! -L /usr/local/lib/tor-release-v2 &&
         $(stat -c '%U:%G:%a' /usr/local/lib/tor-release-v2) == root:root:700 &&
         -f "$guard" && ! -L "$guard" &&
         $(stat -c '%U:%G:%a:%h' "$guard") == root:root:600:1 ]] ||
        { echo "REFUSE_RELEASE_ANCESTRY: trusted v2 guard missing" >&2; return 1; }
    else
      [[ -f "$guard" && ! -L "$guard" && $(stat -c '%U:%G:%a' "$guard") == root:root:755 ]] ||
        { echo "REFUSE_RELEASE_ANCESTRY: trusted guard missing" >&2; return 1; }
    fi
    python3 -I "$guard" "$sha" --from-active
    return
  fi
  local actual_main_sha
  if ! command -v python3 >/dev/null 2>&1; then
    echo "REFUSE_OBSOLETE_MAIN: python3 is required to verify GitHub main" >&2
    return 1
  fi
  actual_main_sha=$(
    curl --fail --silent --show-error --location --retry 2 --max-time 15 \
      -H "Accept: application/vnd.github+json" \
      https://api.github.com/repos/calex794/tor/git/ref/heads/main |
      python3 -c '
import json
import sys
payload = json.load(sys.stdin)
if payload.get("ref") != "refs/heads/main":
    sys.exit(1)
print(payload.get("object", {}).get("sha", ""))
'
  ) || {
    echo "REFUSE_OBSOLETE_MAIN: could not verify GitHub main; no release permitted" >&2
    return 1
  }
  if [[ ! "$actual_main_sha" =~ ^[0-9a-f]{40}$ || "$actual_main_sha" != "$sha" ]]; then
    echo "REFUSE_OBSOLETE_MAIN: staged SHA differs from verified GitHub main" >&2
    return 1
  fi
}
# TOR_MAIN_SHA_GUARD_END
require_current_main_sha

release="/opt/tor/releases/$sha"
if [[ ! -x $release/tor-web || ! -x $release/tor-migrate ||
      -L $release || $(readlink -f "$release") != "$release" ||
      ! -f $release/tor-migrate.sha256 ]]; then
  echo "TOR release $sha was not staged with both Rust binaries" >&2
  exit 1
fi
(cd "$release" && sha256sum -c --status tor-migrate.sha256) || {
  echo "SQLx migration binary checksum mismatch" >&2
  exit 1
}
systemctl is-active --quiet postgresql@18-main.service
if [[ "$recovery" == 1 ]]; then
  [[ $(cat /var/lib/tor-release/pg-activated) == PG_ACTIVATED ]] || {
    echo "Refusing recovery without verified previous PostgreSQL activation" >&2
    exit 1
  }
  if systemctl is-active --quiet tor-web.service &&
     [[ $(curl -fsS --max-time 5 http://127.0.0.1:3000/readyz 2>/dev/null || true) == ok ]]; then
    echo "Refusing recovery: existing website is healthy" >&2
    exit 1
  fi
else
  systemctl is-active --quiet tor-web.service
fi

# Verify the actual staged executable's compiled profile before any SQLx
# migration, not just the workflow command or a string in the manifest.
# Run without credentials and without root privileges.
expected_profile='TOR_RELEASE_CAPABILITIES s3-covers=true s3-free=true s3-paid=true s3-chapter-import=true'
actual_profile=$(runuser -u tor-deploy -- env -i PATH=/usr/bin:/bin \
  timeout 10s "$release/tor-web" --release-capabilities 2>/dev/null) || {
  echo "REFUSE_RELEASE_PROFILE: cannot read staged binary capabilities" >&2
  exit 1
}
[[ "$actual_profile" == "$expected_profile" ]] || {
  echo "REFUSE_RELEASE_PROFILE: incomplete production S3 capabilities" >&2
  exit 1
}
printf '%s\n' "$actual_profile"

secret_dir=/etc/tor
app_secret=$secret_dir/tor-app.env
migrator_secret=$secret_dir/tor-migrator.env
if [[ $(stat -c '%U:%G:%a' "$secret_dir") != root:root:700 ]]; then
  echo "Refusing unexpected TOR secret directory permissions" >&2
  exit 1
fi
for secret in "$app_secret" "$migrator_secret"; do
  if [[ -L $secret || ! -f $secret ||
        $(stat -c '%U:%G:%a' "$secret") != root:root:600 ]]; then
    echo "Refusing unsafe file permissions for $secret" >&2
    exit 1
  fi
done

# Fail before migrations if either configuration is unsafe. Capture the
# password privately and still prove a real local TCP login as tor_app.
app_password=$(validate_runtime_configuration "$secret_dir" /etc/systemd/system/tor-web.service.d)
app_whoami=$(PGHOST=127.0.0.1 PGPORT=5432 PGSSLMODE=disable PGUSER=tor_app PGDATABASE=tor \
 PGPASSWORD="$app_password" psql -X -w -v ON_ERROR_STOP=1 -Atqc 'SELECT current_user' 2>/dev/null)
unset app_password
if [[ $app_whoami != tor_app ]]; then
  echo "Application role TCP/SCRAM authentication failed" >&2
  exit 1
fi

# Apply the canonical SQLx migrator from the verified staged release.
# It creates the initial schema or upgrades additive migrations in place.
if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 ]]; then
  # The installed root v2 executor verifies the immutable signed scripts.
  migration_script="$release/apply-tor-migrations-vps.sh"
  [[ -f "$migration_script" && ! -L "$migration_script" &&
     $(stat -c '%U:%G:%a' "$migration_script") == root:root:644 ]] || {
    echo "Signed migration script missing or unsafe" >&2
    exit 1
  }
  bash -n "$migration_script"
else
  migration_script=$(mktemp /root/.tor-migration.XXXXXXXX)
  trap 'rm -f "$migration_script"' EXIT
  curl --fail --silent --show-error --location --retry 3 \
    "https://raw.githubusercontent.com/calex794/tor/$sha/ops/apply-tor-migrations-vps.sh" \
    -o "$migration_script"
  bash -n "$migration_script"
fi
if [[ "$recovery" == 1 ]]; then
  # Stop the known-broken service's restart loop only after validation.
  systemctl stop tor-web.service
  bash "$migration_script" "$sha" --recover
else
  bash "$migration_script" "$sha"
fi
if [[ ${TOR_RELEASE_SIGNED_V2:-0} != 1 ]]; then
  rm -f "$migration_script"
  trap - EXIT
fi

hist=$(runuser -u postgres -- psql -X -v ON_ERROR_STOP=1 -d tor -Atqc \
  "SELECT count(*) FROM _sqlx_migrations WHERE success = TRUE")
hist_total=$(runuser -u postgres -- psql -X -v ON_ERROR_STOP=1 -d tor -Atqc \
  "SELECT count(*) FROM _sqlx_migrations")
donor_hist=$(runuser -u postgres -- psql -X -v ON_ERROR_STOP=1 -d tor -Atqc \
  "SELECT count(*) FROM _sqlx_migrations WHERE success = TRUE
   AND version IN (202610120001,202610120002,202610120003,202610120004,
                   202610120005,202610120006,202610130001,202610130002,
                   202610130003)")
if [[ ! $hist =~ ^[0-9]+$ || $hist -lt 9 ||
      $hist_total != "$hist" || $donor_hist != 9 ]]; then
  echo "Refusing: SQLx history is incomplete or dirty" >&2
  exit 1
fi
roles_ok=$(runuser -u postgres -- psql -X -v ON_ERROR_STOP=1 -d tor -Atqc \
  "SELECT has_table_privilege('tor_app','public._sqlx_migrations','SELECT')::text
       || ',' || has_table_privilege('tor_app','public._sqlx_migrations','INSERT')::text
       || ',' || has_table_privilege('tor_app','public._sqlx_migrations','UPDATE')::text
       || ',' || has_table_privilege('tor_app','public._sqlx_migrations','DELETE')::text")
if [[ $roles_ok != true,false,false,false ]]; then
  echo "Refusing: runtime user lacks read-only SQLx history permission" >&2
  exit 1
fi

# Root-owned release marker records verified database schema, not code state.
# The restricted tor-deploy SSH user can READ it but cannot forge a version.
latest_schema=$(runuser -u postgres -- psql -X -v ON_ERROR_STOP=1 -d tor -Atqc \
  "SELECT max(version) FROM _sqlx_migrations WHERE success=TRUE")
if [[ ! $latest_schema =~ ^[0-9]{12}$ ]]; then
  echo "Refusing: could not verify last successful SQLx schema version" >&2
  exit 1
fi
schema_dir=/var/lib/tor-release
schema_marker=$schema_dir/schema-version
if [[ -L $schema_dir || -L $schema_marker ]]; then
  echo "Refusing symlink at schema marker location" >&2
  exit 1
fi
install -d -o root -g root -m 0755 "$schema_dir"
schema_tmp=$(mktemp "$schema_dir/.schema-version.XXXXXXXX")
printf '%s\n' "$latest_schema" > "$schema_tmp"
chown root:root "$schema_tmp"
chmod 0644 "$schema_tmp"
mv -fT "$schema_tmp" "$schema_marker"
echo "TOR_SCHEMA_MARKED $latest_schema"

# Recheck before cutover. Forward mode permits main to advance, but still
# refuses off-main candidates and downgrades from the currently active SHA.
require_current_main_sha

dropin_dir=/etc/systemd/system/tor-web.service.d
dropin="$dropin_dir/20-postgres.conf"
install -d -m 0755 -o root -g root "$dropin_dir"
[[ ! -L $dropin ]] || { echo "Unsafe systemd override symlink" >&2; exit 1; }

old_target=$(readlink /opt/tor/current || true)
if [[ -z $old_target || ! -x "$old_target/tor-web" ]]; then
  echo "Could not identify previously working TOR web executable" >&2
  exit 1
fi
backup_dropin=""
if [[ -e $dropin ]]; then
  backup_dropin=$(mktemp /root/.tor-dropin-backup.XXXXXXXX)
  cp -a "$dropin" "$backup_dropin"
fi

# TOR_AUTH_READ_ROLLBACK_GUARD_BEGIN
# A healthy old executable may not enforce AUTH-READ. Absence of the
# validated, enforced open-only CHECK (even with zero restricted rows)
# must never authorize automatic rollback to an unreviewed executable.
# Query only catalog metadata, with a bounded local owner connection.
rollback_policy_fence_closed() {
  local closed
  closed=$(runuser -u postgres -- timeout 8s psql -X -w -v ON_ERROR_STOP=1 -h /var/run/postgresql -p 5432 -d tor -Atqc \
    "SELECT EXISTS (
       SELECT 1 FROM pg_catalog.pg_constraint c
       WHERE c.conrelid = pg_catalog.to_regclass('public.books')
         AND c.conname = 'books_guest_read_rollout_closed'
         AND c.contype = 'c' AND c.convalidated AND c.conenforced
         AND pg_catalog.pg_get_expr(c.conbin,c.conrelid) =
             '(guest_read_mode = ''open''::text)'
     )" 2>/dev/null) || return 1
  [[ "$closed" == t ]]
}
# TOR_AUTH_READ_ROLLBACK_GUARD_END

switched=0
undo() {
  trap - ERR
  if ! rollback_policy_fence_closed; then
    # Leave the candidate pointer/config intact. In particular do not
    # restore an older executable before attempting a fail-closed stop.
    # No automatic policy rewrite, migration rollback or receipt deletion.
    echo "ROLLBACK_UNVERIFIED: AUTH-READ open-only constraint not verified; refusing automatic rollback." >&2
    if systemctl stop tor-web.service; then
      echo "TOR_ROLLBACK_SERVICE_STOPPED: manual compatible recovery required" >&2
    else
      echo "TOR_ROLLBACK_STOP_FAILED: immediate operator intervention required" >&2
      return 1
    fi
    return 0
  fi
  echo "Production cutover failed. Returning to prior service configuration." >&2
  if [[ -n $backup_dropin ]]; then
    cp -a "$backup_dropin" "$dropin"
  else
    rm -f "$dropin"
  fi
  if [[ $switched == 1 ]]; then
    back="/opt/tor/.rollback-$$"
    ln -s "$old_target" "$back"
    mv -Tf "$back" /opt/tor/current
  fi
  systemctl daemon-reload || true
  if [[ "$recovery" == 1 ]]; then
    # The previous binary was already broken at entry. Never restart it
    # indefinitely or advertise a restored service during recovery.
    systemctl stop tor-web.service || true
    echo "ROLLBACK_UNVERIFIED: previous binary pointer restored; recovery failed, service stopped; SQLx migrations are preserved." >&2
    return 0
  fi
  systemctl restart tor-web.service || true
  # A restored symlink alone is NOT proof that the previous binary works with
  # the new additive SQLx schema. Never claim rollback success without HTTP.
  rollback_healthy=0
  for attempt in $(seq 1 15); do
    if systemctl is-active --quiet tor-web.service &&
       [[ $(curl -fsS --max-time 3 http://127.0.0.1:3000/readyz 2>/dev/null || true) == ok ]]; then
      rollback_healthy=1
      break
    fi
    sleep 1
  done
  if [[ "$rollback_healthy" == 1 ]] &&
     [[ $(curl -fsS --max-time 6 --resolve pandaolate.ru:443:127.0.0.1 https://pandaolate.ru/readyz 2>/dev/null || true) == ok ]]; then
    echo "ROLLBACK_VERIFIED: previous TOR binary healthy; SQLx migrations are preserved." >&2
  else
    echo "ROLLBACK_UNVERIFIED: previous binary restored but real HTTPS readiness failed; SQLx migrations are preserved." >&2
    systemctl show tor-web.service --no-pager -p ActiveState -p SubState -p Result -p ExecMainStatus || true
    if [[ "$rollback_healthy" != 1 ]]; then
      systemctl stop tor-web.service || true
      echo "TOR_ROLLBACK_SERVICE_STOPPED: manual recovery required" >&2
    fi
  fi
}
trap undo ERR

# Retain the existing PostgreSQL drop-in. The separate runtime pair is
# operator-owned, never rewritten, generated or removed by a release.
# Recheck it before switching (operator changes must not race a release).
validate_runtime_configuration "$secret_dir" "$dropin_dir" >/dev/null
# Validate mandatory security invariants and retain the operator's settings.
if [[ -f "$dropin" ]]; then
  for line in \
    'Environment=TOR_DEMO_MODE=0' \
    'Environment=TOR_AUTH_ENABLED=1' \
    'Environment=TOR_PUBLIC_ORIGIN=https://pandaolate.ru' \
    'EnvironmentFile=/etc/tor/tor-app.env'; do
    grep -Fxq "$line" "$dropin" || {
      echo "Refusing unsafe production systemd override" >&2
      false
    }
  done
else
  # First-time PostgreSQL activation only; PIN 1 reads the root-only secret.
  cat > "$dropin" <<'SYSTEMD'
[Unit]
Description=TOR Rust + PostgreSQL website
After=postgresql@18-main.service
Wants=postgresql@18-main.service

[Service]
Environment=TOR_DEMO_MODE=0
Environment=TOR_AUTH_ENABLED=1
Environment=TOR_PUBLIC_ORIGIN=https://pandaolate.ru
EnvironmentFile=/etc/tor/tor-app.env
SYSTEMD
  chmod 0644 "$dropin"
fi


# TOR_RUST_METRICS_AUTO_PREPARE_BEGIN
# The signed V2 executor has already authenticated this embedded payload and
# holds the global release lock. Prepare the private settings before the
# existing web restart, never trigger another web restart. Recovery and
# staging must not install or activate this companion.
rust_metrics_prepared=0
if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 && $forward_release == 1 && $recovery == 0 ]]; then
  if /usr/bin/python3 -I - "$release/go-live-postgres-vps.sh" <<'TOR_RUST_METRICS_PY'
# TOR_RUST_METRICS_PAYLOAD
raise SystemExit("TOR_RUST_METRICS_NOT_EMBEDDED")
TOR_RUST_METRICS_PY
  then
    rust_metrics_prepared=1
  else
    echo "TOR_RUST_METRICS_SETUP_INCOMPLETE stage=prepare" >&2
  fi
  # The independent runtime guard is still mandatory even on companion
  # failure; an invalid environment must never be used for cutover.
  validate_runtime_configuration "$secret_dir" "$dropin_dir" diagnostic >/dev/null
fi
# TOR_RUST_METRICS_AUTO_PREPARE_END

# TOR_SECURITY_DASHBOARD_PREPARE_BEGIN
# Normal signed activation only, before the existing web restart.
# A failure must not change the app environment or stop a healthy site.
security_dashboard_prepared=0
if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 && $forward_release == 1 && $recovery == 0 ]]; then
  if /usr/bin/python3 -I - "$release/go-live-postgres-vps.sh" <<'TOR_SECURITY_DASHBOARD_PY'
# TOR_SECURITY_DASHBOARD_PAYLOAD
raise SystemExit("TOR_SECURITY_DASHBOARD_NOT_EMBEDDED")
TOR_SECURITY_DASHBOARD_PY
  then
    security_dashboard_prepared=1
  else
    echo "TOR_SECURITY_DASHBOARD_SETUP_INCOMPLETE stage=prepare" >&2
  fi
fi
# TOR_SECURITY_DASHBOARD_PREPARE_END

tmp="/opt/tor/.go-live-$$"
ln -s "$release" "$tmp"
mv -Tf "$tmp" /opt/tor/current
switched=1
systemctl daemon-reload
if [[ "$recovery" == 1 ]]; then
  systemctl reset-failed tor-web.service
fi
systemctl restart tor-web.service

ok=0
for attempt in $(seq 1 30); do
  if curl -fsS --max-time 2 http://127.0.0.1:3000/readyz 2>/dev/null | grep -qx ok; then
    ok=1
    break
  fi
  sleep 1
done
[[ $ok == 1 ]] || { echo "Database-backed /readyz failed" >&2; false; }
curl -fsS --max-time 6 http://127.0.0.1:3000/catalog >/dev/null
register_html=$(curl -fsS --max-time 6 http://127.0.0.1:3000/register)
login_html=$(curl -fsS --max-time 6 http://127.0.0.1:3000/login)
[[ $register_html == *"Регистрац"* && $register_html == *'name="csrf_token"'* ]]
[[ $login_html == *"Вход"* && $login_html == *'name="csrf_token"'* ]]
books_payload=$(curl -fsS --max-time 6 http://127.0.0.1:3000/api/v1/books)
if [[ $books_payload == *"Первое знакомство"* ]]; then
  echo "Refusing: old hard-coded demo book appears in real runtime API" >&2
  false
fi

# HTTPS still routes to the same loopback service; check externally via local Nginx.
curl -fsS --max-time 8 --resolve pandaolate.ru:443:127.0.0.1 \
  https://pandaolate.ru/readyz | grep -qx ok

# The schema marker only proves that SQLx ran. Auto-activation must also
# have evidence that the real PostgreSQL runtime completed HTTPS acceptance.
# Never write this root-owned marker before successful production cutover.
pg_active_marker="$schema_dir/pg-activated"
if [[ -L $pg_active_marker ]]; then
  echo "Refusing symlink for PostgreSQL activation marker" >&2
  false
fi
pg_active_tmp=$(mktemp "$schema_dir/.pg-activated.XXXXXXXX")
printf '%s\n' 'PG_ACTIVATED' > "$pg_active_tmp"
chown root:root "$pg_active_tmp"
chmod 0644 "$pg_active_tmp"
mv -fT "$pg_active_tmp" "$pg_active_marker"

trap - ERR
[[ -z $backup_dropin ]] || rm -f "$backup_dropin"

# TOR_RUST_METRICS_AUTO_START_BEGIN
# Web and HTTPS are ready. Activate only the isolated metrics companion.
# A failure is visible but cannot roll back a healthy site; the next normal
# signed release retries it. The existing daemon-reload loaded the units.
if [[ $rust_metrics_prepared == 1 ]]; then
  if timeout 25s systemctl enable --now tor-rust-metrics.timer >/dev/null 2>&1 &&
     timeout 35s systemctl start tor-rust-metrics.service >/dev/null 2>&1 &&
     systemctl is-active --quiet tor-rust-metrics.timer; then
    echo "TOR_RUST_METRICS_AUTO_READY"
  else
    echo "TOR_RUST_METRICS_SETUP_INCOMPLETE stage=start" >&2
  fi
fi
# TOR_RUST_METRICS_AUTO_START_END

# TOR_SECURITY_DASHBOARD_START_BEGIN
# Only start the observer after web/HTTPS acceptance. Missing Fail2ban is
# not a deployment failure; the unit's condition leaves the report absent.
if [[ $security_dashboard_prepared == 1 ]]; then
  if timeout 25s systemctl enable --now tor-security-dashboard-fail2ban.timer >/dev/null 2>&1 &&
     timeout 15s systemctl start --no-block tor-security-dashboard-fail2ban.service >/dev/null 2>&1; then
    echo "TOR_SECURITY_DASHBOARD_OBSERVER_QUEUED"
  else
    echo "TOR_SECURITY_DASHBOARD_SETUP_INCOMPLETE stage=start" >&2
  fi
fi
# TOR_SECURITY_DASHBOARD_START_END

# TOR_SECURITY_LOG_ACCESS_BEGIN
# Signed v2 has already activated the managed Nginx includes. Restrict only
# these two fixed logs and numbered rotations, never the whole Nginx directory.
# A companion/rotation problem must not undo an otherwise healthy web release.
if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 ]]; then
  if ! /usr/bin/python3 -I - <<'TOR_LOG_PY'
import grp
import os
import pwd
import re
import stat
import subprocess

root = "/var/log/nginx"
stems = ("tor-edge.log", "tor-security.log")
try:
    adm = grp.getgrnam("adm").gr_gid
    nginx = pwd.getpwnam("www-data").pw_uid
    if os.path.realpath(root) != root:
        raise ValueError
    d = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        info = os.fstat(d)
        if info.st_uid != 0 or info.st_mode & 0o022:
            raise ValueError
        if not (info.st_mode & 0o001 or
                (info.st_gid == adm and info.st_mode & 0o010)):
            raise ValueError
        names = set(os.listdir(d))
        if not set(stems).issubset(names):
            raise ValueError
        for name in sorted(names):
            if not any(name == stem or re.fullmatch(
                    re.escape(stem) + r"\.(?:[1-9]|[12][0-9]|3[01])(?:\.gz)?", name)
                    for stem in stems):
                continue
            fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=d)
            try:
                info = os.fstat(fd)
                if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1
                        or info.st_uid not in (0, nginx) or info.st_mode & 0o022):
                    raise ValueError
                os.fchmod(fd, 0o640)
                os.fchown(fd, info.st_uid, adm)
            finally:
                os.close(fd)
    finally:
        os.close(d)
except (OSError, KeyError, ValueError):
    print("TOR_SECURITY_LOG_ACCESS_REFUSED")
    raise SystemExit(1)
print("TOR_SECURITY_LOG_ACCESS_OK")
# Standard Debian/Ubuntu Nginx wildcard rotation covers both logs. Do not
# install a duplicate rule or rotate production files as part of activation.
try:
    checked = subprocess.run(
        ["/usr/sbin/logrotate", "--debug", "/etc/logrotate.conf"],
        env={"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C"},
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=15, check=False,
    )
    covered = checked.returncode == 0 and all(
        ("considering log " + root + "/" + stem).encode() in checked.stdout
        for stem in stems
    )
except (OSError, subprocess.SubprocessError):
    covered = False
print("TOR_SECURITY_LOG_ROTATION_COVERED" if covered else "TOR_SECURITY_LOG_ROTATION_REVIEW")
TOR_LOG_PY
  then
    echo "TOR_SECURITY_LOG_OPERATIONS_INCOMPLETE" >&2
  fi
fi
# TOR_SECURITY_LOG_ACCESS_END

# The v2 builder embeds the fixed receiver and provisioning code into this
# already signed script. Only normal verified activation may install the
# exact narrow sudoers rule. No checkout, VPS download or separate root action.
# Recovery, manual v1 activation and read-only checks never provision it.
if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 && $forward_release == 1 && $recovery == 0 ]]; then
  if ! /usr/bin/python3 -I - <<'TOR_SECURITY_RECEIVER_PY'
# TOR_SECURITY_RECEIVER_PAYLOAD
raise SystemExit("TOR_SECURITY_RECEIVER_NOT_EMBEDDED")
TOR_SECURITY_RECEIVER_PY
  then
    echo "TOR_SECURITY_RECEIVER_SETUP_INCOMPLETE" >&2
  fi
fi

# Provision only; removal is a separate fixed command after COMMITTED and
# the workflow's independent HTTPS check. Recovery and staging cannot prune.
if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 && $forward_release == 1 && $recovery == 0 ]]; then
  if ! /usr/bin/python3 -I - <<'TOR_RELEASE_RETENTION_PY'
# TOR_RELEASE_RETENTION_PAYLOAD
raise SystemExit("TOR_RELEASE_RETENTION_NOT_EMBEDDED")
TOR_RELEASE_RETENTION_PY
  then
    echo "TOR_RETENTION_RECEIVER_SETUP_INCOMPLETE" >&2
  fi
fi

# TOR_MANAGED_BACKUP_AUTO_BEGIN
# A normal signed forward release installs the independent backup timer.
# No package install, backup network I/O or database restart in the cutover.
# Staging, diagnostics and recovery never provision it.
if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 && $forward_release == 1 && $recovery == 0 ]]; then
  if ! /usr/bin/python3 -I - <<'TOR_MANAGED_BACKUP_PY'
# TOR_MANAGED_BACKUP_PAYLOAD
raise SystemExit("TOR_MANAGED_BACKUP_NOT_EMBEDDED")
TOR_MANAGED_BACKUP_PY
  then
    echo "TOR_BACKUP_PROVISION_INCOMPLETE" >&2
  fi
fi
# TOR_MANAGED_BACKUP_AUTO_END

echo "TOR_PRODUCTION_OK $sha"
echo "POSTGRES_READY_OK ($hist/$hist migrations, tor_app read-only schema history)"
echo "AUTH_PAGES_OK /register /login"
echo "HTTPS_READY_OK https://pandaolate.ru/readyz"
echo "REAL_DATA_MODE: PostgreSQL; no RAM demo"
free -h
