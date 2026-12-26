#!/usr/bin/env python3
"""Provision the narrow security receiver only from a reviewed signed v2 release."""

import hashlib
import os
from pathlib import Path
import stat
import subprocess
import tempfile

HELPER = Path("/usr/local/sbin/tor-security-install")
RULE = Path("/etc/sudoers.d/tor-security-install")
RULE_BYTES = (
    b"# TOR security companion: fixed stdin-only helper\n"
    b'tor-deploy ALL=(root) NOPASSWD: NOLOG_INPUT: NOLOG_OUTPUT: /usr/local/sbin/tor-security-install ""\n'
)
ENV = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C", "HOME": "/root"}
MAX_SOURCE = 1024 * 1024


class ProvisionError(ValueError):
    pass


def trusted(path, uid=0, gid=0, *, directory=False, mode=None):
    info = path.lstat()
    if (path.resolve(strict=True) != path
            or info.st_uid != uid or info.st_gid != gid
            or info.st_mode & 0o022):
        raise ProvisionError("unsafe owner, mode or path")
    if directory:
        if not stat.S_ISDIR(info.st_mode):
            raise ProvisionError("unsafe directory")
    elif not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise ProvisionError("unsafe file")
    if mode is not None and stat.S_IMODE(info.st_mode) != mode:
        raise ProvisionError("unexpected mode")
    return info


def existing(path, expected, mode, uid, gid):
    if not os.path.lexists(path):
        return False
    info = trusted(path, uid, gid, mode=mode)
    if info.st_size != len(expected) or path.read_bytes() != expected:
        raise ProvisionError("existing receiver or sudoers differs; operator review required")
    return True


def visudo(path=None):
    args = ["/usr/sbin/visudo", "-c"]
    if path is not None:
        args += ["-f", str(path)]
    result = subprocess.run(
        args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL, env=ENV, timeout=15, check=False,
    )
    if result.returncode:
        raise ProvisionError("sudoers validation failed")


def sync_dir(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def publish(path, data, mode, uid, gid, validate=None, *, previous_sha256=None):
    """Create exclusively, or replace a specifically approved predecessor."""
    fd, name = tempfile.mkstemp(prefix=".tor-security-", dir=path.parent)
    temp = Path(name)
    try:
        with os.fdopen(fd, "wb") as stream:
            os.fchmod(stream.fileno(), mode)
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        trusted(temp, uid, gid, mode=mode)
        if validate is not None:
            validate(temp)
        if previous_sha256 is None:
            # Both directories are trusted; link refuses a racing destination.
            os.link(temp, path, follow_symlinks=False)
            temp.unlink()
        else:
            # Recheck the root-owned predecessor immediately before replacing.
            info = trusted(path, uid, gid, mode=mode)
            if (not 0 < info.st_size <= MAX_SOURCE or
                    hashlib.sha256(path.read_bytes()).hexdigest() != previous_sha256):
                raise ProvisionError("approved predecessor changed")
            os.replace(temp, path)
        sync_dir(path.parent)
    finally:
        temp.unlink(missing_ok=True)


def provision(receiver, helper, rule, *, uid=0, gid=0, check=visudo,
              rule_bytes=RULE_BYTES,
              marker=b'NAMESPACE = "tor-security-release-v1"',
              approved_previous_sha256=None):
    if not 0 < len(receiver) <= MAX_SOURCE:
        raise ProvisionError("invalid receiver size")
    compile(receiver, "tor-security-install", "exec")
    if marker not in receiver.splitlines():
        raise ProvisionError("unexpected receiver identity")
    for parent in (helper.parent, rule.parent):
        trusted(parent, uid, gid, directory=True)
    upgrade = False
    if approved_previous_sha256 is not None and os.path.lexists(helper):
        info = trusted(helper, uid, gid, mode=0o755)
        if not 0 < info.st_size <= MAX_SOURCE:
            raise ProvisionError("invalid existing receiver size")
        current = helper.read_bytes()
        have_helper = current == receiver
        if not have_helper:
            upgrade = hashlib.sha256(current).hexdigest() == approved_previous_sha256
            if not upgrade:
                raise ProvisionError("unknown receiver; operator review required")
    else:
        have_helper = existing(helper, receiver, 0o755, uid, gid)
    have_rule = existing(rule, rule_bytes, 0o440, uid, gid)
    check()
    if not have_helper:
        publish(helper, receiver, 0o755, uid, gid,
                previous_sha256=approved_previous_sha256 if upgrade else None)
    if not have_rule:
        publish(rule, rule_bytes, 0o440, uid, gid, check)
        try:
            check()
        except (OSError, ProvisionError, subprocess.SubprocessError):
            # Remove only the new exact rule, never an operator's rule.
            if existing(rule, rule_bytes, 0o440, uid, gid):
                rule.unlink()
                sync_dir(rule.parent)
            raise
    return have_helper and have_rule


def main(receiver, helper=HELPER, rule=RULE, *, rule_bytes=RULE_BYTES,
         marker=b'NAMESPACE = "tor-security-release-v1"',
         label="TOR_SECURITY_RECEIVER", approved_previous_sha256=None):
    try:
        if os.geteuid() != 0:
            raise ProvisionError("root required")
        os.umask(0o077)
        # No untrusted parent, no symlink, no deployment-writable source.
        for parent in {*helper.parents, *rule.parents}:
            trusted(parent, directory=True)
        subprocess.run(["/usr/bin/id", "tor-deploy"], env=ENV,
                       stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL, timeout=10, check=True)
        already = provision(receiver, helper, rule, rule_bytes=rule_bytes, marker=marker,
                            approved_previous_sha256=approved_previous_sha256)
    except (OSError, ValueError, SyntaxError, subprocess.SubprocessError):
        print(label + "_REFUSED", flush=True)
        return 1
    print(label + ("_ALREADY_READY" if already else "_READY"), flush=True)
    return 0
