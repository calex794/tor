# DR-AUTO-03 — default physical PostgreSQL 18 backup and WAL health

Extends DR-AUTO-01/02. A normal signed forward V2 update provisions two
additional timers. They do not start a stopped PostgreSQL, change its
configuration, create a stanza, restart services, enable archive_mode or
contact a backup provider during release. The application remains independent
of these jobs. No production acceptance is claimed.

## Automatic operation after one-time acceptance

- Backup scheduler checks the actual pgBackRest repo1 catalog hourly and
  requires an accepted baseline full backup for the exact PG18 system ID.
  A full is due after seven days; otherwise a differential is due after
  24 hours since the latest valid backup. Catalog entries marked as erroneous
  never count as successful backups. A failure is retried at the
  next hourly check; no new success is claimed without a new catalog receipt.
- WAL health runs every five minutes and uses the existing DR-04 evaluator:
  active archive settings, latest WAL success/failure, ready backlog
  over 10 minutes, free WAL disk at least 25%, physical backup at most
  36 hours old. A failed check invalidates the local last-success state.
- Backup uses pgBackRest archive-check and disables automatic expiration.
  Configure expire-auto=n in the approved repository as well. This retains
  history indefinitely until a separate reviewed retention process; monitor
  remote storage cost/capacity. No automatic WAL deletion, restore, or
  change to the live content bucket.
- The scheduler accepts only one explicitly configured encrypted remote S3
  repository, local PG18 cluster, and existing current-cluster backup chain.
  Configuration/identity mismatches or absent approval fail before backup.
  Catalog evidence is not proof of WAL continuity or a tested restore.

## One-time operator prerequisites (not a release hook)

Follow DR-01 and DR-02: make and restore a logical offsite copy first, verify
provider IAM, TLS, encryption, protected history and independent credential
custody, then test physical backup and PITR on a different disposable PG18.
Only after acceptance schedule a separately approved maintenance window to
configure the actual PostgreSQL 18 archive, create the stanza and take its
initial full backup. Follow the existing DR-02 procedure; this PR does not
authorize a production restart or provide a shortcut around that procedure.

Use the existing pgBackRest config example with these additional constraints
for managed mode:

- /etc/pgbackrest/pgbackrest.conf root:postgres 0640, trusted root-owned
  parent directories, no additional .conf files in conf.d. The postgres OS
  user can read but cannot edit the approved configuration.
- Exact [global] and [tor] sections from the template, no includes, extra
  repositories, remote database hosts, or unknown options. Set expire-auto=n,
  repo1-storage-verify-tls=y, process-max=1 or 2. Use real dedicated repository
  credentials and an independently recoverable strong cipher passphrase.
  Do not point at tore or another active TOR content bucket.
- The effective archive command remains
  pgbackrest --stanza=tor archive-push %p, with archive_mode=on,
  wal_level=replica or logical, archive_timeout at most 900 seconds.
  Confirm the actual archiver uses this exact repository (no alternate
  PGBACKREST environment overrides or different configuration).
- The running database is PG18, not a standby, at the approved local data
  directory/socket. Take and verify its first real full backup with WAL
  before approving automatic operation. Preserve the approval and required
  configuration/secret material independently of the VPS.

After completing these checks, record the exact config SHA-256 and live
system_identifier in /etc/tor/offsite-pitr-approved.json root:root 0600.
For example (run only after real external acceptance, never in CI):

    umask 077
    python3 -I - <<'PY'
    import hashlib, json, subprocess
    from pathlib import Path
    p = Path("/etc/pgbackrest/pgbackrest.conf")
    sid = subprocess.check_output([
        "/usr/sbin/runuser", "-u", "postgres", "--",
        "/usr/lib/postgresql/18/bin/psql", "-X", "-w", "-At",
        "-h", "/var/run/postgresql", "-p", "5432", "-d", "tor",
        "-c", "SELECT system_identifier::text FROM pg_control_system()"
    ], text=True).strip()
    record = {"schema_version": 1, "config_sha256": hashlib.sha256(p.read_bytes()).hexdigest(),
              "system_id": sid}
    with Path("/etc/tor/offsite-pitr-approved.json").open("x") as f:
        json.dump(record, f)
        f.write("\n")
    PY

Changes to repo config or cluster require explicit new approval. Do not
reuse approval on a replacement cluster or auto-generate a new one on deploy.
The approved first full and WAL must exist remotely before timers do work.
Remove or deliberately migrate the legacy manual timer files (full, diff
and health) before approval. The managed wrapper refuses when these fixed
legacy timers remain installed. Existing pgBackRest locking is retained,
and the managed backup service uses no private /tmp.

## Operator status

    systemctl status tor-managed-pitr.timer tor-managed-pitr-health.timer
    journalctl -u tor-managed-pitr.service -u tor-managed-pitr-health.service -n 40 --no-pager
    sudo /usr/bin/python3 -I /usr/local/libexec/tor-managed-backup/managed-pitr.py status

Before configuration/acceptance the service reports BLOCKED. The status
command reads local approval and recent health evidence only. Independent
external alerting acceptance (see [DR-AUTO-04](tor-managed-backup-alerts.md)),
an independent inventory, full restore, and a measured RPO/RTO remain separate
gates. The 15-minute archive timeout does not ensure
a 15-minute loss bound.
