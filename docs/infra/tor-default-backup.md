# DR-AUTO-01 — default deployment of the TOR backup companion

Status: implementation candidate; no external provider acceptance or production
installation is claimed. This extends I-11, not a second backup repository.
A signed V2 normal forward update automatically installs the managed timer
after application/HTTPS checks. New servers acquire it on their first normal
signed update; isolated first-start, diagnostics, staging, rollback and
disaster-recovery paths do not install it. No extra sudo rule or root download.

## Default runtime

- Timer checks configuration hourly and after installation, persistent across
  reboot. Missing restic/rclone/age/pgBackRest are installed from the existing
  trusted OS package sources by a separate systemd unit; no OS upgrade or
  PostgreSQL configuration/restart in the release. If restic is too old
  (less than 0.17), backup refuses rather than silently weakening DR-01.
- Once the independent repository is approved, capture changed application
  configuration (including S3 origin and credentials) and refresh the
  configuration snapshot daily. Stream an encrypted restic logical PostgreSQL
  snapshot daily; retry failures on the next timer. The pg_dump subprocess
  runs with an empty inherited environment (only fixed PATH and locale), not
  the restic/S3 credentials. No plaintext temporary archives or secret values
  in journal output. Retain all snapshots: no
  automatic forget, prune, deletion or provider changes.
- Existing manual backup timer is not silently overwritten or duplicated.
  The new schedule uses the same lock as the manual PG backup. Backup
  preparation/availability failures never restart or roll back the website.
- DR-AUTO-02 installs an independent object-copy timer on the same signed
  forward update. See [managed S3 backup](tor-managed-object-backup.md).
  DR-AUTO-03 also provisions the physical-backup and WAL-health timers,
  gated on an independently approved existing PostgreSQL archive.
  See [managed PITR](tor-managed-pitr.md). DR-AUTO-04 provisions independent
  outbound backup health signals, with explicit destination enrollment:
  [external monitoring](tor-managed-backup-alerts.md). DR-AUTO-05 adds
  [signed release retention offsite](tor-managed-release-backup.md).
  Historical key custody, independent trust custody, actual alert delivery
  acceptance and restore tests remain explicit I-11 stages.

## One-time external configuration

The operator selects a separate private, retained backup repository, initializes
restic independently and verifies an actual sandbox restore and provider
permissions. A source-site identity must not be able to delete backup history;
restic lock objects require their own compatible permission boundary. Do not
use the live tore bucket. Use existing DR-01 config names in root:root 0600
/etc/tor/offsite-backup.env and root:root 0600 /etc/tor/offsite-restic-password.
Only strict literal assignments are accepted. Keep the password and independent
repository access procedure outside the source VPS. The password file is
intentionally excluded from its own encrypted archive. Preserve historical
content KEKs independently according to RECOVERY-04a.

After verified external repository/restore approval, bind the exact current
configuration and password to a root-only authorization file. This command
writes only a digest, not a credential; do not run it before provider and
restore acceptance:

    umask 077
    python3 -I - <<'PY'
    import hashlib
    from pathlib import Path
    root = Path("/etc/tor")
    a = root.joinpath("offsite-backup.env").read_bytes()
    b = root.joinpath("offsite-restic-password").read_bytes()
    with root.joinpath("offsite-backup-approved.sha256").open("x") as f:
        f.write(hashlib.sha256(a + b"\0" + b).hexdigest() + "\n")
    PY

After an approved credential rotation replace this marker deliberately; the
timer will not automatically approve a new destination or decryption key.

Inspect systemctl status tor-managed-backup.timer, journalctl -u
tor-managed-backup-tools.service and journalctl -u tor-managed-backup.service.
TOR_BACKUP_TIMER_PROVISIONED is only installation evidence.
TOR_MANAGED_BACKUP_BLOCKED external_repository_not_approved means there is no
approved destination and no remote backup was attempted. TOR_CONFIG_BACKUP_OK
and TOR_PG_BACKUP_OK mean separate successful snapshot operations, not tested
recovery. Confirm the snapshot age independently and perform the existing
I-11 restore drill. Never restore the config tar blindly to a running or
compromised host.

The normal release does not change tor-app.env, create backup credentials,
enable WAL, synchronously copy the production object bucket, run a restore or
promise RPO. The object timer can copy only after independent approval.
