# DR-AUTO-02 — managed independent S3 backup

Extends DR-AUTO-01 and the existing DR-03 copy/check/seal script. A normal
signed forward V2 update provisions tor-managed-objects.timer alongside the
PG/config timer. No backup starts as part of web cutover. No credentials,
provider buckets, WAL settings or restore operations are created by release.

## Default operation

- Hourly scheduled copy (first after 10 minutes, retries on subsequent runs).
  Existing objects are never deleted or overwritten by the copy command.
- First successful run and then a full verification once 24 hours have
  elapsed: byte-level one-way verification against the current source,
  followed by sealing the approved recovery key bundle to an offline age
  recipient and read-back verification of its ciphertext. The hourly
  copy-only marker is intentionally not verification evidence. A failed daily
  check is retried on the next run. Long-running jobs cannot overlap the same
  service.
- Source is a single complete live bucket shared by all currently configured
  TOR storage roles. Multiple buckets or an absent/mismatched runtime
  inventory are refused rather than silently backing up only part of TOR.
- The managed wrapper runs the existing DR-03 script with private, approved
  input snapshots in /run (tmpfs); its lock is shared with the manual path.
  No shell sourcing of the managed configuration. Provider output is not
  logged. Object copies and the PG/config timer use distinct state files.
- This is still not an independent full-inventory proof. An object lost before
  it was ever copied may be missing. Changes to existing same-key objects
  fail the immutable copy/check rather than silently replace history. Mutable
  staging objects may require a separately reviewed policy. Full comparisons
  can consume substantial network traffic; no RPO guarantee or remote alert
  is claimed. Independent inventory, historical keys and actual restore
  acceptance remain I-11 requirements.

## One-time operator approval

Use the existing DR-03 process to establish separate read-only primary and
restricted backup accounts, a private protected backup bucket (never the live
bucket), independent crypt and age recovery custody, and a real sandbox
restore. Managed mode uses exact root:root 0600 files:

    /etc/tor/offsite-objects.env
    /etc/tor/offsite-rclone.conf
    /etc/tor/offsite-recovery-keys.bundle

The env file accepts exactly the five literal assignments:

    TOR_DR_PRIMARY_REMOTE=tor-primary-ro:tore
    TOR_DR_OFFSITE_REMOTE=tor-offsite-crypt:tor
    TOR_DR_RCLONE_CONFIG=/etc/tor/offsite-rclone.conf
    TOR_DR_AGE_RECIPIENT=REPLACE_WITH_APPROVED_AGE_PUBLIC_RECIPIENT
    TOR_DR_SECRET_BUNDLE=/etc/tor/offsite-recovery-keys.bundle

Use explicit HTTPS endpoints, explicit distinct scoped S3 access keys
(no ambient environment credentials), and standard filename encryption on
the rclone crypt remote. The configured source must cover all live runtime
buckets. Keep crypt passwords, age private identity and historical KEK inventory
independently recoverable; never put actual values in Git or chat.
The bundle is the existing DR-03 operator-supplied key archive. Do not assume
that arbitrary nonempty bytes constitute a complete key inventory; validate
RECOVERY-04a against real database usage before approval.

Only after external IAM/retention, actual restore and key inventory have been
verified, bind the exact current inputs to the root-only approval file:

    umask 077
    python3 -I - <<'PY'
    import hashlib
    from pathlib import Path
    p = Path("/etc/tor")
    names = ("offsite-objects.env", "offsite-rclone.conf",
             "offsite-recovery-keys.bundle")
    pin = hashlib.sha256(b"\0".join((p / n).read_bytes() for n in names)).hexdigest()
    with (p / "offsite-objects-approved.sha256").open("x") as f:
        f.write(pin + "\n")
    PY

Changing any of the three inputs requires explicit reapproval. No cloud
operation happens when the approval is absent or mismatched. Changing
historical keys must preserve earlier usable copies.

## Check

    systemctl status tor-managed-objects.timer
    journalctl -u tor-managed-objects.service -n 30 --no-pager
    sudo /usr/bin/python3 -I /usr/local/libexec/tor-managed-backup/managed-objects.py status

The status command reports CONFIG, POSTGRES, S3_COPY and S3_VERIFY separately
as OK, STALE or BLOCKED and returns nonzero unless all are fresh under their
current approval. A changed application configuration is STALE until copied. It reads local evidence only; it is not an external
monitoring/restore test. Config/PG freshness threshold is 26 hours, object
copy 2 hours and full verification 26 hours. The private
/var/lib/tor-managed-backup/objects-success.json includes the last sealed key
archive selector; retain it independently using the established DR-03 procedure.
Do not display its contents in public logs. Never restore on the running VPS.
