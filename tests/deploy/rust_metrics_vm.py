"""Exercise the actual private collector on the disposable hosted VM only."""
import json
import os
from pathlib import Path
import stat
import time

from edge_runtime import application
from hosted_vm_acceptance import LAB, executor, need, secrets_witness
from security_companion_vm import OPS, command, mkdir, new_file, require_ok

TIMER = "tor-rust-metrics.timer"
SERVICE = "tor-rust-metrics.service"
TOKEN = Path("/etc/tor/tor-rust-metrics.token")
APP_ENV = Path("/etc/tor/tor-app.env")
REPORT = Path("/var/lib/tor-rust-metrics/daily-rust.json")


def restart_fixture(transport, active):
    require_ok("systemctl", "restart", executor.APP, timeout=180)
    for _ in range(30):
        if transport.verify_release(active).returncode == 0:
            return
        time.sleep(0.5)
    raise AssertionError("fixture lost release readiness")


def check_samples():
    need(application("/metrics")[0] == 404, "anonymous metrics access")
    group = Path("/sys/fs/cgroup/system.slice/tor-web.service")
    identity = require_ok("systemctl", "show", executor.APP,
                          "--property=InvocationID", "--value").stdout.strip()
    need(os.getxattr(group, "user.invocation_id") == identity
         and (group / "cgroup.procs").read_text().split() == [str(executor.service_pid())],
         "web cgroup does not match the manager's InvocationID and MainPID")
    print("TOR_METRICS_VM_IDENTITY_OK", flush=True)
    if command("systemctl", "start", SERVICE).returncode:
        status = command("systemctl", "show", SERVICE, "-p", "ExecMainStatus",
                         "-p", "ExecMainCode", "--value").stdout.splitlines()
        print("TOR_METRICS_VM_EXIT", [int(n) for n in status if n.isdigit()][:2], flush=True)
        logs = command("journalctl", "--no-pager", "-o", "cat", "-u", SERVICE,
                       "-n", "30").stdout.splitlines()
        for line in logs:
            fields = line.split()
            if (len(fields) == 2 and fields[0] in (b"TOR_RUST_METRICS_FAILED",
                                                   b"TOR_RUST_METRICS_SAMPLE_UNAVAILABLE")
                    and fields[1] in (b"counter_format", b"counter_bound", b"observe_gauge",
                                      b"counter_duplicate", b"counter_missing", b"web_inactive",
                                      b"web_identity", b"web_pid", b"token_bound", b"token_format",
                                      b"metrics_denied", b"metrics_unavailable", b"metrics_bound",
                                      b"web_restarted_during_scrape", b"systemctl", b"environment",
                                      b"sqlite", b"permission", b"missing_file", b"io", b"http",
                                      b"encoding", b"invalid", b"unprivileged_no_arguments")):
                print("TOR_METRICS_VM_REASON", fields[1].decode("ascii"), flush=True)
        raise AssertionError("private collector startup failed")
    first = json.loads(REPORT.read_bytes())
    need(first["latest_scrape_ok"] and first["latest_observe"]
         and first["samples"] == 1 and first["admission"] is None,
         "first private scrape was not a baseline")
    need(application("/catalog")[0] == 200, "observe blocked catalog")
    require_ok("systemctl", "start", TIMER)
    require_ok("systemctl", "is-active", "--quiet", TIMER)
    # Wait for the next UTC minute, including the timer accuracy allowance.
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        raw = REPORT.read_bytes()
        report = json.loads(raw)
        if report["samples"] >= 2:
            need(stat.S_IMODE(REPORT.stat().st_mode) == 0o600
                 and TOKEN.read_bytes().strip() not in raw
                 and report["latest_scrape_ok"] and report["latest_observe"]
                 and report["observe_seconds"] == report["covered_seconds"] > 0
                 and report["admission"]["total"]["requests"] >= 1
                 and report["admission"]["total"]["refused"] == 0,
                 "scheduled counter delta or report privacy failed")
            return
        time.sleep(1)
    raise AssertionError("no second private scrape from timer")


def accept(transport, active):
    need(os.geteuid() == 0 and os.environ.get("GITHUB_ACTIONS") == "true"
         and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
         and (LAB / "approved-checkout").read_text().strip() == os.environ["GITHUB_SHA"]
         and transport.HOST == "127.0.0.1" and transport.PORT == 22222
         and transport.verify_release(active).returncode == 0,
         "metrics acceptance is disposable loopback VM only")
    for path in (TOKEN, REPORT.parent, Path("/etc/tor/tor-runtime.env"),
                 Path("/usr/local/libexec/tor-rust-metrics"),
                 Path("/etc/systemd/system") / SERVICE, Path("/etc/systemd/system") / TIMER):
        need(not os.path.lexists(path), "unexpected existing metrics fixture")
    source = LAB / "private-metrics"
    mkdir(source, 0o700)
    for name in ("prepare-rust-metrics.py", "rust-metrics.py", SERVICE, TIMER):
        new_file(source / name, (OPS / name).read_bytes(), 0o600)
    original = APP_ENV.read_bytes()
    before = secrets_witness()
    pid = executor.service_pid()
    stage = ("/usr/bin/python3", "-I", str(source / "prepare-rust-metrics.py"), "--stage")
    with executor.release_lock():
        need(command(*stage).returncode == 2 and not TOKEN.exists()
             and secrets_witness() == before, "staging ignored release lock")
    require_ok(*stage)
    staged = APP_ENV.read_bytes()
    token = TOKEN.read_bytes()
    need(TOKEN.stat().st_uid == 0 and stat.S_IMODE(TOKEN.stat().st_mode) == 0o600
         and len(token.strip()) == 64 and staged.startswith(original)
         and b"TOR_METRICS_TOKEN=" + token in staged
         and b"TOR_ADMISSION_MODE=observe\n" in staged, "unsafe staged configuration")
    again = require_ok(*stage)
    need(executor.service_pid() == pid and APP_ENV.read_bytes() == staged
         and TOKEN.read_bytes() == token and token.strip() not in again.stdout + again.stderr
         and not REPORT.exists(), "staging changed the running service or rotated the token")
    for user in ("tor-deploy", "tor-security"):
        need(command("runuser", "-u", user, "--", "test", "-r", str(TOKEN)).returncode != 0,
             "metrics credential readable by unrelated account")
    # Only the VM test applies and restores its own fixture configuration.
    # The operator helper must never activate units or restart the site.
    require_ok("systemctl", "daemon-reload")
    try:
        restart_fixture(transport, active)
        check_samples()
    finally:
        require_ok("systemctl", "stop", TIMER, SERVICE)
        restore = APP_ENV.with_name("tor-app.env.fixture-restore")
        new_file(restore, original, 0o600)
        os.replace(restore, APP_ENV)
        restart_fixture(transport, active)
    need(secrets_witness() == before, "fixture configuration not restored")
    print("TOR_RUST_METRICS_VM_OK", flush=True)
