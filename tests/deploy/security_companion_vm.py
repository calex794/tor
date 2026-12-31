"""Security companion acceptance inside the existing disposable deployment VM.

The vendor endpoint is never contacted. A synthetic MMDB and local curl stub
exercise the real service, credential loader, verifier and refresh script.
"""
import grp
import json
import os
from pathlib import Path
import stat
import subprocess
import tarfile

from hosted_vm_acceptance import ROOT, LAB, need
import release_executor_v2 as executor

OPS = ROOT / "ops/security"
FIXTURE = Path("/usr/local/libexec/tor-security-fixture")
TOKEN = b"fixture-only-token"
NAMESPACE = "tor-security-release-v1"


def mmdb():
    # Same one-node synthetic MMDB structure as crates/security/tests/geo.rs.
    def string(value):
        data = value.encode("ascii")
        return bytes([0x40 + len(data)]) + data

    result = bytearray([0, 0, 17, 0, 0, 17])
    result.extend(bytes(16))
    result.append(0xe6)
    for value in ("country_code", "ZZ", "country", "Demo", "continent_code",
                  "EU", "continent", "Europe", "asn", "AS64512", "as_name",
                  "Fixture"):
        result.extend(string(value))
    result.extend(b"\xab\xcd\xefMaxMind.com\xe8")
    fields = (
        ("binary_format_major_version", b"\xa1\x02"),
        ("binary_format_minor_version", b"\xa0"),
        ("ip_version", b"\xa1\x06"),
        ("record_size", b"\xa1\x18"),
        ("node_count", b"\xc1\x01"),
        ("database_type", string("ipinfo test lite")),
        ("description", b"\xe1" + string("en") + string("Synthetic")),
        ("build_epoch", b"\x01\x02\x2a"),
    )
    for name, value in fields:
        result.extend(string(name))
        result.extend(value)
    return bytes(result)


def new_file(path, data, mode):
    with path.open("xb") as target:
        target.write(data)
        os.fchmod(target.fileno(), mode)


def mkdir(path, mode):
    path.mkdir()
    path.chmod(mode)


def command(*args, **kwargs):
    return subprocess.run(args, env=executor.SAFE_ENV, capture_output=True,
                          timeout=kwargs.pop("timeout", 60), **kwargs)


def require_ok(*args, **kwargs):
    result = command(*args, **kwargs)
    need(result.returncode == 0, "security fixture command failed: " + args[0])
    return result


def accept(transport, key, active):
    # This function is called only after the existing hosted VM guard,
    # fixture SSH setup, and verified real web release; never on the VPS.
    need(os.geteuid() == 0 and os.environ.get("GITHUB_ACTIONS") == "true"
         and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
         and (LAB / "approved-checkout").is_file()
         and transport.HOST == "127.0.0.1"
         and transport.PORT == 22222
         and transport.verify_release(active).returncode == 0,
         "security acceptance is disposable loopback VM only")
    for path in (FIXTURE, Path("/etc/tor-security"),
                 Path("/var/lib/tor-security-geo"),
                 Path("/var/lib/tor-security-reports")):
        need(not os.path.lexists(path), "unexpected existing security fixture path")
    pid = executor.service_pid()
    # The ordinary signed release must already have installed both files.
    # Do not manually install them in the acceptance fixture.
    helper = "/usr/local/sbin/tor-security-install"
    receiver = Path(helper)
    sudoers = Path("/etc/sudoers.d/tor-security-install")
    expected = (
        '# TOR security companion: fixed stdin-only helper\n'
        'tor-deploy ALL=(root) NOPASSWD: NOLOG_INPUT: NOLOG_OUTPUT: /usr/local/sbin/tor-security-install ""\n'
    )
    for path, data, mode in (
        (receiver, (OPS / "install-release.py").read_bytes(), 0o755),
        (sudoers, expected.encode(), 0o440),
    ):
        info = path.lstat()
        need(path.resolve(strict=True) == path and stat.S_ISREG(info.st_mode)
             and info.st_uid == info.st_gid == 0 and info.st_nlink == 1
             and stat.S_IMODE(info.st_mode) == mode and path.read_bytes() == data,
             "normal signed release did not install exact trusted receiver")
    require_ok("visudo", "-c")

    # Fixture-only network isolation: no vendor access or production token.
    if not FIXTURE.parent.exists():
        mkdir(FIXTURE.parent, 0o755)
    mkdir(FIXTURE, 0o755)
    candidate = FIXTURE / "candidate.mmdb"
    new_file(candidate, mmdb(), 0o644)
    new_file(FIXTURE / "curl", b'''#!/usr/bin/python3 -I
from pathlib import Path
import sys
a = sys.argv[1:]
assert a[0] == "--disable"
assert a[a.index("--config") + 1] == "-"
assert sys.stdin.buffer.read() == b'url = "https://ipinfo.io/data/ipinfo_lite.mmdb?token=fixture-only-token"\\n'
assert "fixture-only-token" not in " ".join(a)
Path(a[a.index("--output") + 1]).write_bytes(Path("/usr/local/libexec/tor-security-fixture/candidate.mmdb").read_bytes())
''', 0o755)
    geo_dropin = Path("/etc/systemd/system/tor-security-geo.service.d")
    mkdir(geo_dropin, 0o755)
    new_file(geo_dropin / "fixture.conf",
             b"[Service]\nPrivateNetwork=yes\nEnvironment=PATH=/usr/local/libexec/tor-security-fixture:/usr/bin:/bin\n", 0o644)

    # Use the actual Nginx logs after signed v2 cutover, not a synthetic
    # report-service override. Both must be readable by the eventual account.
    logs = Path("/var/log/nginx")
    adm = grp.getgrnam("adm").gr_gid
    for stem in ("tor-security.log", "tor-edge.log"):
        info = (logs / stem).stat()
        need(info.st_gid == adm and stat.S_IMODE(info.st_mode) == 0o640,
             "signed release did not provision private log rights")
    # Exercise the actual packaged wildcard rule only on this disposable VM.
    require_ok("logrotate", "--force", "--state", str(LAB / "logrotate.state"),
               "/etc/logrotate.d/nginx", timeout=60)
    for stem in ("tor-security.log", "tor-edge.log"):
        for suffix in ("", ".1"):
            info = (logs / (stem + suffix)).stat()
            need(info.st_gid == adm and stat.S_IMODE(info.st_mode) == 0o640,
                 "rotation did not preserve private log rights")

    archive = LAB / "security.tar"
    sha = LAB / "security-release-sha"
    new_file(sha, (active + "\n").encode(), 0o600)
    with tarfile.open(archive, "w", format=tarfile.USTAR_FORMAT) as tar:
        tar.add(sha, arcname="release-sha", recursive=False)
        tar.add(ROOT / "target/release/tor-security", arcname="tor-security", recursive=False)
        for name in ("refresh-mmdb.sh", "report.sh", "tor-security-geo.service",
                     "tor-security-geo.timer", "tor-security-report.service",
                     "tor-security-report.timer"):
            tar.add(OPS / name, arcname=name, recursive=False)
    require_ok("ssh-keygen", "-Y", "sign", "-f", str(key), "-n", NAMESPACE, str(archive))
    signature = archive.with_suffix(".tar.sig").read_bytes()
    body = archive.read_bytes()
    def deliver(token, data=body):
        return command("ssh", "-T", "-p", str(transport.PORT), *transport.options(),
                       transport.DEST, "sudo -n " + helper,
                       input=token + b"\n" + str(len(signature)).encode() + b"\n" + signature + data,
                       timeout=240)

    need(transport.run("sudo -n -l " + helper).returncode == 0,
         "workflow sudo preflight does not authorize the fixed helper")
    need(transport.run("sudo -n " + helper + " extra").returncode != 0,
         "helper sudo rule accepted arbitrary arguments")
    refused = deliver(TOKEN, body + b"tampered")
    need(refused.returncode != 0 and TOKEN not in refused.stdout + refused.stderr
         and not Path("/etc/tor-security").exists(), "tampered signed archive accepted")

    # First start without token still enables offline reporting; subsequent
    # release can deliver the credential without a manual copy.
    first = deliver(b"")
    if first.returncode != 0:
        # The tokenless attempt cannot disclose a credential. Emit the fixed
        # receiver diagnostics; expose unit verification only on this VM.
        print(f"TOR_SECURITY_VM_TOKENLESS_EXIT {first.returncode}", flush=True)
        for line in (first.stdout + first.stderr).splitlines():
            if line.startswith((b"TOR_SECURITY_", b"sudo: ", b"ssh: ")):
                print(line.decode("ascii", "replace"), flush=True)
        if Path("/etc/systemd/system/tor-security-report.service").is_file():
            checked = command("systemd-analyze", "verify",
                              "/etc/systemd/system/tor-security-report.service",
                              "/etc/systemd/system/tor-security-geo.service")
            print("TOR_SECURITY_VM_UNIT_VERIFY", checked.returncode,
                  checked.stderr.decode("utf-8", "replace")[:2000], flush=True)
    need(first.returncode == 0 and b"TOR_SECURITY_GEO_NO_CREDENTIAL" in first.stdout,
         "tokenless security deployment failed")
    need(not Path("/etc/tor-security/ipinfo.token").exists(),
         "tokenless install created credential")
    second = deliver(TOKEN)
    if second.returncode != 0:
        print(f"TOR_SECURITY_VM_CREDENTIAL_EXIT {second.returncode}", flush=True)
        for line in (second.stdout + second.stderr).splitlines():
            if line.startswith(b"TOR_SECURITY_") and TOKEN not in line:
                print(line.decode("ascii", "replace"), flush=True)
    need(second.returncode == 0 and b"TOR_SECURITY_RELEASE_OK" in second.stdout
         and TOKEN not in second.stdout + second.stderr, "signed security update failed")
    credential = Path("/etc/tor-security/ipinfo.token")
    need(credential.read_bytes() == TOKEN + b"\n" and credential.stat().st_uid == 0
         and stat.S_IMODE(credential.stat().st_mode) == 0o600,
         "unsafe credential installation")
    for user in ("tor-deploy", "tor-security"):
        need(command("runuser", "-u", user, "--", "test", "-r", str(credential)).returncode != 0,
             "credential readable by service/deploy account")
    active_db = Path("/var/lib/tor-security-geo/ipinfo_lite.mmdb")
    need(active_db.read_bytes() == mmdb(), "real refresh did not install synthetic MMDB")
    require_ok("runuser", "-u", "tor-security", "--", "/usr/local/bin/tor-security",
               "verify-db", "--db", str(active_db))
    for stem in ("tor-security.log", "tor-edge.log"):
        for suffix in ("", ".1"):
            path = str(logs / (stem + suffix))
            # SupplementaryGroups=adm belongs to the report service, not
            # the login account. Mirror that identity without adding membership.
            identity = ("runuser", "-u", "tor-security", "-g", "tor-security", "-G", "adm", "--")
            require_ok(*identity, "test", "-r", path)
            need(command(*identity, "test", "-w", path).returncode != 0,
                 "report account can modify a production-shaped log")
    # Rebuild reports immediately so the daily cache from the tokenless phase
    # cannot mask the newly available geo database.
    require_ok("systemctl", "stop", "tor-security-report.service")
    reports = Path("/var/lib/tor-security-reports")
    for path in reports.glob("*.json"):
        path.unlink()
    require_ok("systemctl", "start", "tor-security-report.service", timeout=90)
    report = json.loads((reports / "daily-report.json").read_text())
    edge = json.loads((reports / "daily-edge.json").read_text())
    paired = json.loads((reports / "daily-pair.json").read_text())
    need(paired["state"] in ("partial_or_different", "matched_observed_aggregates")
         and paired["edge"]["requests"] == edge["requests"]
         and paired["security"]["requests"] == report["requests"]
         and paired["edge_minus_security"] == edge["requests"] - report["requests"],
         "paired report did not compare real rotated logs")
    need(report["db_epoch"] == 42 and report["requests"] > 0
         and report["invalid_lines"] == 0 and edge["requests"] > 0
         and edge["invalid_lines"] == 0 and edge["forwarded_denials"] == 0,
         "real offline report did not consume both rotated Nginx logs")
    # The actual unprivileged report unit must publish the sanitized dashboard
    # export; the web identity must not read the private source or write either
    # export directory. The root Fail2ban unit is independent of the report.
    dashboard = Path("/var/lib/tor-security-dashboard")
    export = dashboard / "public" / "daily.json"
    reader = grp.getgrnam("tor-dashboard-read")
    web = command("systemctl", "show", "tor-web.service", "--property=User", "--value").stdout.decode().strip()
    need(web in ("tor-web", "tor-deploy"), "unexpected web identity")
    need(set(reader.gr_mem) == {web}, "dashboard reader membership differs")
    for path, mode in ((dashboard, 0o755), (dashboard / "public", 0o2750),
                       (dashboard / "fail2ban", 0o750), (export, 0o640)):
        need(path.resolve(strict=True) == path and stat.S_IMODE(path.stat().st_mode) == mode,
             "unsafe dashboard export path or mode")
    need(export.stat().st_gid == reader.gr_gid, "wrong dashboard export group")
    require_ok("runuser", "-u", web, "--", "test", "-r", str(export))
    for path in (export, dashboard / "public", dashboard / "fail2ban"):
        need(command("runuser", "-u", web, "--", "test", "-w", str(path)).returncode != 0,
             "web identity can alter dashboard reports")
    need(command("runuser", "-u", web, "--", "test", "-r",
                 str(reports / "daily-report.json")).returncode != 0,
         "web identity can read private report")
    need(command("runuser", "-u", "tor-security", "--", "test", "-w",
                 str(dashboard / "fail2ban")).returncode != 0,
         "unprivileged collector can alter root observer directory")
    published = json.loads(export.read_text())
    need(published["version"] == 1 and published["requests"] == report["requests"]
         and published["edge_requests"] == edge["requests"]
         and published["blocked"] == edge["effectiveness"]["perimeter_denied_without_upstream"]
         and "per_minute" not in published and "organization" not in export.read_text(),
         "dashboard did not export independent aggregate observations")
    require_ok("systemctl", "is-enabled", "--quiet", "tor-security-dashboard-fail2ban.timer")
    require_ok("systemctl", "is-active", "--quiet", "tor-security-dashboard-fail2ban.timer")
    print("TOR_SECURITY_DASHBOARD_VM_EXPORT_OK", flush=True)
    candidate.write_bytes(b"corrupt")
    failed = command("systemctl", "start", "tor-security-geo.service")
    need(failed.returncode != 0 and active_db.read_bytes() == mmdb(),
         "failed refresh replaced verified database")
    for timer in ("tor-security-geo.timer", "tor-security-report.timer"):
        require_ok("systemctl", "is-active", "--quiet", timer)
    need(executor.service_pid() == pid and transport.verify_release(active).returncode == 0,
         "security companion restarted or changed website")
    from rust_metrics_vm import accept as accept_rust_metrics
    accept_rust_metrics(transport, active)
    print("TOR_SECURITY_VM_ACCEPTANCE_OK", flush=True)
