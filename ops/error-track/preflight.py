"""Read-only admission check. Does not install, grant access or reload Nginx."""
import grp
import os
from pathlib import Path
import pwd
import stat
import sys


def require(condition):
    if not condition:
        raise ValueError()


def check(path, owner, group, mode, directory=True):
    path = Path(path)
    st = path.lstat()
    require(path.resolve(strict=True) == path)
    require((stat.S_ISDIR if directory else stat.S_ISREG)(st.st_mode))
    require((st.st_uid, st.st_gid, stat.S_IMODE(st.st_mode)) ==
            (pwd.getpwnam(owner).pw_uid, grp.getgrnam(group).gr_gid, mode))


def limited(path, maximum):
    require(os.path.ismount(path))
    fs = os.statvfs(path)
    require(0 < fs.f_blocks * fs.f_frsize <= maximum * 1024**2)
    require(fs.f_bavail > fs.f_blocks // 4)


def main():
    root = Path("/var/lib/tor-errors")
    logs = Path("/var/log/tor-errors")
    limited(root, 32)
    limited(logs, 64)
    require(root.stat().st_dev != logs.stat().st_dev)
    check(root, "root", "root", 0o711)
    check(logs, "root", "tor-security", 0o750)
    check(logs / "pages.log", "root", "tor-security", 0o640, False)
    check(root / "private", "tor-security", "tor-security", 0o700)
    check(root / "public", "tor-security", "tor-error-read", 0o2750)
    check(root / "probe", "tor-error-probe", "tor-error-probe", 0o700)
    check(root / "checks", "tor-error-probe", "tor-error-read", 0o2750)
    for name in ("tor-web", "tor-error-probe"):
        groups = os.getgrouplist(name, pwd.getpwnam(name).pw_gid)
        require(grp.getgrnam("tor-error-read").gr_gid in groups)
        for group in ("adm", "tor-security"):
            require(grp.getgrnam(group).gr_gid not in groups)
    require(pwd.getpwnam("tor-web").pw_uid != pwd.getpwnam("tor-error-probe").pw_uid)


if __name__ == "__main__":
    try:
        main()
    except Exception:
        sys.exit("TOR_ERROR_TRACK_ADMISSION_BLOCKED")
    print("TOR_ERROR_TRACK_STORAGE_OK")
