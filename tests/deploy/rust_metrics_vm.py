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


def check_samples():
    need(application("/metrics")[0] == 404, "anonymous metrics access")
    group = Path("/sys/fs/cgroup/system.slice/tor-web.service")
    identity = require_ok("systemctl", "show", executor.APP,
                          "--property=InvocationID", "--value").stdout.strip()
    need(os.getxattr(group, "user.invocation_id") == identity
         and (group / "cgroup.procs").read_text().split() == [str(executor.service_pid())],
         "web cgroup does not match the manager's InvocationID and MainPID")
    print("TOR_METRICS_VM_IDENTITY_OK", flush=True)
    require_ok("systemctl", "is-enabled", "--quiet", TIMER)
    require_ok("systemctl", "is-active", "--quiet", TIMER)
    first = json.loads(REPORT.read_bytes())
    need(first["latest_scrape_ok"] and first["latest_observe"] and first["samples"] >= 1,
         "automatic initial private scrape missing")
    baseline = first["admission"]["total"]["requests"] if first["admission"] else 0
    need(application("/catalog")[0] == 200, "observe blocked catalog")
    deadline = time.monotonic() + 95
    while time.monotonic() < deadline:
        raw = REPORT.read_bytes()
        report = json.loads(raw)
        if report["last_sample_epoch"] > first["last_sample_epoch"]:
            need(stat.S_IMODE(REPORT.stat().st_mode) == 0o600
                 and TOKEN.read_bytes().strip() not in raw
                 and report["latest_scrape_ok"] and report["latest_observe"]
                 and report["observe_seconds"] == report["covered_seconds"] > 0
                 and report["admission"]["total"]["requests"] >= 1
                 and report["admission"]["total"]["refused"] == 0,
                 "scheduled counter delta or report privacy failed")
            if report["admission"]["total"]["requests"] > baseline:
                return
        time.sleep(1)
    raise AssertionError("no increased counter from automatically started timer")


def accept(transport, active):
    need(os.geteuid() == 0 and os.environ.get("GITHUB_ACTIONS") == "true"
         and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
         and (LAB / "approved-checkout").read_text().strip() == os.environ["GITHUB_SHA"]
         and transport.HOST == "127.0.0.1" and transport.PORT == 22222
         and transport.verify_release(active).returncode == 0,
         "metrics acceptance is disposable loopback VM only")
    need(TOKEN.is_file() and REPORT.is_file(), "automatic metrics installation missing")
    source = LAB / "private-metrics"
    mkdir(source, 0o700)
    for name in ("prepare-rust-metrics.py", "rust-metrics.py", SERVICE, TIMER):
        new_file(source / name, (OPS / name).read_bytes(), 0o600)
    original = APP_ENV.read_bytes()
    before = secrets_witness()
    pid = executor.service_pid()
    token = TOKEN.read_bytes()
    stage = ("/usr/bin/python3", "-I", str(source / "prepare-rust-metrics.py"), "--stage")
    with executor.release_lock():
        need(command(*stage).returncode == 2 and TOKEN.read_bytes() == token
             and secrets_witness() == before, "staging ignored release lock")
    again = require_ok(*stage)
    need(executor.service_pid() == pid and APP_ENV.read_bytes() == original
         and TOKEN.read_bytes() == token and token.strip() not in again.stdout + again.stderr,
         "manual retry changed the running service or rotated the token")
    for user in ("tor-deploy", "tor-security"):
        need(command("runuser", "-u", user, "--", "test", "-r", str(TOKEN)).returncode != 0,
             "metrics credential readable by unrelated account")
    check_samples()
    need(executor.service_pid() == pid and secrets_witness() == before
         and transport.verify_release(active).returncode == 0,
         "automatic sampler changed live web or configuration")
    print("TOR_RUST_METRICS_VM_OK", flush=True)
