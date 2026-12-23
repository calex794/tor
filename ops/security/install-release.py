#!/usr/bin/python3 -I
"""Install only the signed, currently active TOR security companion release.

The only privileged entry point is installed explicitly by the VPS operator.
No repository checkout, user-writable paths or secret-bearing argv are used.
"""
import fcntl
import grp
import os
from pathlib import Path
import pwd
import re
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import tempfile

NAMESPACE = "tor-security-release-v1"
SIGNERS = Path("/etc/tor/tor-release-allowed-signers")
LOCK = Path("/run/lock/tor-one-click-release.lock")
MAX_ARCHIVE = 128 * 1024 * 1024
MAX_SIGNATURE = 8192
TOKEN = re.compile(rb"[A-Za-z0-9_-]{1,128}")
SHA = re.compile(rb"[0-9a-f]{40}\n")
FILES = {
    "release-sha": 41,
    "tor-security": 96 * 1024 * 1024,
    "refresh-mmdb.sh": 65536,
    "report.sh": 65536,
    "tor-security-geo.service": 65536,
    "tor-security-geo.timer": 65536,
    "tor-security-report.service": 65536,
    "tor-security-report.timer": 65536,
}
SAFE_ENV = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LANG": "C",
            "HOME": "/root"}


class Refused(Exception):
    pass


def require(condition, code="invalid"):
    if not condition:
        raise Refused(code)


def run(args, *, stdin=None, timeout=30):
    return subprocess.run(
        args, stdin=stdin if stdin is not None else subprocess.DEVNULL,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        timeout=timeout, env=SAFE_ENV, check=False,
    ).returncode == 0


def trusted(path, directory=False):
    info = path.lstat()
    # Only callers' fixed paths enter this helper, never an archive name.
    require(path.resolve(strict=True) == path and info.st_uid == 0
            and info.st_gid == 0 and not info.st_mode & 0o022,
            "unsafe_owner_mode")
    require(stat.S_ISDIR(info.st_mode) if directory else
            stat.S_ISREG(info.st_mode) and info.st_nlink == 1,
            "unsafe_file_type")
    return info


def receive(stream, stage):
    """Bounded input; secret remains in memory until all checks pass."""
    line = stream.readline(130)
    require(line.endswith(b"\n"))
    token = line[:-1]
    require(not token or TOKEN.fullmatch(token))
    length = stream.readline(6)
    require(re.fullmatch(rb"[1-9][0-9]{0,3}\n", length))
    size = int(length)
    require(size <= MAX_SIGNATURE)
    signature = stream.read(size)
    require(len(signature) == size)
    (stage / "signature").write_bytes(signature)
    count = 0
    with (stage / "bundle.tar").open("xb") as out:
        while True:
            chunk = stream.read(65536)
            if not chunk:
                break
            count += len(chunk)
            require(count <= MAX_ARCHIVE)
            out.write(chunk)
    require(count > 0)
    return token


def verify_bundle(stage, signers, active_sha):
    """Authenticate all bytes before parsing the archive; no tar extraction."""
    archive = stage / "bundle.tar"
    with archive.open("rb") as data:
        require(run(["/usr/bin/ssh-keygen", "-Y", "verify", "-f",
                     str(signers), "-I", "tor-release", "-n", NAMESPACE,
                     "-s", str(stage / "signature")], stdin=data), "signature")
    extracted = stage / "files"
    extracted.mkdir(mode=0o700)
    seen = set()
    with tarfile.open(archive, mode="r:") as package:
        for member in package:
            require(member.name in FILES and member.name not in seen
                    and member.type in (tarfile.REGTYPE, tarfile.AREGTYPE)
                    and 0 < member.size <= FILES[member.name])
            seen.add(member.name)
            with package.extractfile(member) as source, (
                    extracted / member.name).open("xb") as target:
                shutil.copyfileobj(source, target, 65536)
        require(seen == set(FILES))
    sha = (extracted / "release-sha").read_bytes()
    require(SHA.fullmatch(sha) and sha == active_sha.encode("ascii") + b"\n",
            "active_sha_mismatch")
    return extracted


def root_dir(path, mode=0o755):
    if not os.path.lexists(path):
        trusted(path.parent, directory=True)
        path.mkdir(mode=mode)
        # mkdir is affected by the root receiver's umask 077. Services must
        # be able to traverse the public, immutable executable directories.
        path.chmod(mode)
    info = trusted(path, directory=True)
    require(not mode & 0o001 or bool(info.st_mode & 0o001),
            "directory_not_traversable")


def atomic_write(path, data, mode):
    trusted(path.parent, directory=True)
    fd, name = tempfile.mkstemp(prefix=".tor-security-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as target:
            shutil.copyfileobj(data, target, 65536)
            os.fchmod(target.fileno(), mode)
            target.flush()
            os.fsync(target.fileno())
        os.replace(name, path)
        directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        if os.path.lexists(name):
            os.unlink(name)


def atomic_copy(source, path, mode):
    with source.open("rb") as data:
        atomic_write(path, data, mode)


def active_release():
    root = Path("/opt/tor")
    releases = root / "releases"
    trusted(root, directory=True)
    trusted(releases, directory=True)
    link = root / "current"
    require(link.is_symlink() and link.lstat().st_uid == 0)
    target = link.resolve(strict=True)
    require(target.parent == releases and re.fullmatch(r"[0-9a-f]{40}", target.name))
    trusted(target, directory=True)
    trusted(target / "tor-web")
    require(run(["/usr/bin/systemctl", "is-active", "--quiet", "tor-web.service"]))
    return target.name


def install(files, token):
    # All destinations are fixed, root-owned and outside the app release tree.
    try:
        account = pwd.getpwnam("tor-security")
    except KeyError:
        require(run(["/usr/sbin/useradd", "--system", "--user-group",
                     "--no-create-home", "--shell", "/usr/sbin/nologin",
                     "tor-security"]), "create_account")
        account = pwd.getpwnam("tor-security")
    group = grp.getgrnam("tor-security")
    require(account.pw_uid != 0 and account.pw_gid == group.gr_gid and group.gr_gid != 0,
            "account_identity")
    grp.getgrnam("adm")
    config = Path("/etc/tor-security")
    root_dir(config, 0o700)
    require(stat.S_IMODE(config.stat().st_mode) == 0o700)
    credential = config / "ipinfo.token"
    if os.path.lexists(credential):
        require(stat.S_IMODE(trusted(credential).st_mode) == 0o600)
    # The binary and units are privileged installation destinations. A
    # writable ancestor could invalidate trust in a root-owned leaf.
    for parent in (Path("/usr"), Path("/usr/local"), Path("/etc"),
                   Path("/etc/systemd")):
        trusted(parent, directory=True)
    root_dir(Path("/usr/local/bin"))
    root_dir(Path("/usr/local/libexec"))
    scripts = Path("/usr/local/libexec/tor-security")
    root_dir(scripts)
    units = Path("/etc/systemd/system")
    trusted(units, directory=True)

    # Quiesce only the companion, not TOR web, PostgreSQL or Nginx.
    timers = ("tor-security-geo.timer", "tor-security-report.timer")
    services = ("tor-security-geo.service", "tor-security-report.service")
    for name in timers + services:
        if os.path.lexists(units / name):
            require(run(["/usr/bin/systemctl", "stop", name], timeout=60),
                    "stop_companion")
    atomic_copy(files / "tor-security", Path("/usr/local/bin/tor-security"), 0o755)
    for name in ("refresh-mmdb.sh", "report.sh"):
        atomic_copy(files / name, scripts / name, 0o755)
    for name in timers + services:
        atomic_copy(files / name, units / name, 0o644)
    require(run(["/usr/bin/systemd-analyze", "verify",
                 *(str(units / name) for name in timers + services)]),
            "verify_units")
    require(run(["/usr/bin/systemctl", "daemon-reload"]), "daemon_reload")

    if token:
        import io
        atomic_write(credential, io.BytesIO(token + b"\n"), 0o600)
    geo_ok = True
    if credential.exists():
        # Keep daily retries enabled even when the first IPinfo fetch fails.
        geo_timer = run(["/usr/bin/systemctl", "enable", "--now", timers[0]])
        geo_refresh = run(["/usr/bin/systemctl", "start", services[0]], timeout=620)
        geo_ok = geo_timer and geo_refresh
        print("TOR_SECURITY_GEO_OK" if geo_ok else "TOR_SECURITY_GEO_RETRY", flush=True)
    else:
        print("TOR_SECURITY_GEO_NO_CREDENTIAL", flush=True)
    reports = run(["/usr/bin/systemctl", "enable", "--now", timers[1]])
    if reports:
        reports = run(["/usr/bin/systemctl", "start", "--no-block", services[1]])
    print("TOR_SECURITY_REPORT_QUEUED" if reports else
          "TOR_SECURITY_REPORT_SETUP_FAILED", flush=True)
    return geo_ok and reports


def timeout_handler(_signum, _frame):
    raise Refused()


def main():
    phase = "entry"
    try:
        require(os.geteuid() == 0 and len(sys.argv) == 1, "root_no_arguments")
        os.umask(0o077)
        phase = "signers"
        trusted(SIGNERS)
        # Match the existing release lock; never race the web activation.
        phase = "release_lock"
        fd = os.open(LOCK, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
        try:
            info = os.fstat(fd)
            require(stat.S_ISREG(info.st_mode) and info.st_uid == 0
                    and info.st_nlink == 1 and not info.st_mode & 0o077)
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            phase = "active_release"
            active = active_release()
            with tempfile.TemporaryDirectory(prefix=".tor-security-", dir="/root") as temp:
                stage = Path(temp)
                signal.signal(signal.SIGALRM, timeout_handler)
                signal.alarm(180)
                phase = "receive"
                try:
                    token = receive(sys.stdin.buffer, stage)
                finally:
                    signal.alarm(0)
                phase = "verify_bundle"
                files = verify_bundle(stage, SIGNERS, active)
                phase = "active_recheck"
                require(active_release() == active)
                phase = "install_companion"
                ok = install(files, token)
            print("TOR_SECURITY_RELEASE_OK" if ok else "TOR_SECURITY_RELEASE_DEGRADED")
            return 0 if ok else 1
        finally:
            os.close(fd)
    except (Refused, OSError, ValueError, KeyError, tarfile.TarError,
            subprocess.SubprocessError) as exc:
        # Only constant phase names and explicit, fixed refusal codes. Never
        # print an OS error, subprocess output, credential or input bytes.
        code = exc.args[0] if isinstance(exc, Refused) and exc.args else "operation"
        allowed = {"invalid", "unsafe_owner_mode", "unsafe_file_type", "signature",
                   "active_sha_mismatch", "directory_not_traversable", "create_account",
                   "account_identity", "stop_companion", "verify_units", "daemon_reload",
                   "root_no_arguments", "operation"}
        if not isinstance(code, str) or code not in allowed:
            code = "operation"
        print(f"TOR_SECURITY_RELEASE_REFUSED phase={phase} code={code}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
