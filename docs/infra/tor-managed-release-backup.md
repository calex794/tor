# DR-AUTO-05 — signed release archive offsite

A normal signed forward V2 release provisions an independent systemd timer.
The timer reuses the already approved encrypted DR-01 Restic repository.
It creates no new cloud account, credentials, signing key, sudo rule,
incoming port, or production backup destination. Without existing external
repository approval it does not perform backup network I/O.

## What is saved

Every 15 minutes (and after provisioning), observe the currently committed
V2 release using the installed trusted release executor, its journal and
current application pointer. Refuse an unfinished, unverified, or
nonmatching transaction. Never archive arbitrary incoming builds or a
different SHA. Only the exact signed V2 file allowlist is copied and its
signature and full checksums are verified in a private stage before upload.

The archive contains release-files/ with the three executables, signed
manifest, signature and all fixed signed migration/installation/edge
payloads; allowed_signers (public); receipt.json with release, manifest and
signer digests; and the installed release_bundle_v2.py verifier version.
No private signing key, database dump or application secret is included
by this job. The archive is streamed through restic --stdin-from-command
with a stable filename tor-release-SHA.tar and release/manifest/signer tags.
An incomplete tar command is not accepted. The successful Restic JSON summary and the remote catalog must confirm
the same new matching snapshot ID; subsequent checks confirm that exact ID
is still listed. No automatic forget, prune, deletion, activation or rollback.

The live release lock is held only while observing identity. No remote
network I/O or large staging copy holds it. If a rapid deployment/retention
removes the selected release while staging, retry on the next timer.
Local staging requires room for one full release plus 25% free filesystem
space (at least 256 MiB). The temporary private copy is removed on normal
completion/failure. A process kill can leave a private stage that must be
reviewed before cleanup; no automatic removal of arbitrary paths.

This captures observed committed releases, not necessarily every release
if multiple deployments occur between successful checks. It does not
retroactively label all local rollback candidates as committed. Keep
at least the last three independently verified releases offsite, including
the older releases if not observed by this timer, using RECOVERY-01.
No remote retention deletion is enabled yet.

## Health and recovery

    systemctl status tor-managed-release-backup.timer
    journalctl -u tor-managed-release-backup.service -n 30 --no-pager
    sudo /usr/bin/python3 -I /usr/local/libexec/tor-managed-backup/managed-release.py status

RELEASE reports OK only if the current identity matches the exact catalog
receipt and the observation is no more than 35 minutes old. It becomes
STALE after another deployment until that release has a recorded snapshot.
Absent approval or ambiguous/unavailable local release state is BLOCKED.
This is catalog evidence, not a byte-level read-back or restore proof.
The DR-AUTO-04 monitor can send a seventh, independently enrolled RELEASE
check. Existing six-check enrollment continues but reports NOT_ENROLLED.

Independently preserve trusted recovery media, the accepted manifest and
signer SHA-256 pins, backup decryption material and approved checkpoints
outside the source VPS and GitHub. Pins taken only from the same backed-up
receipt after compromise are NOT independent trust. A valid signature alone
does not establish trusted recovery after signing-key compromise.

Use the independently retained Restic restore access to retrieve the
specific snapshot and extract its tar into a private disposable directory.
Verify the exact release-files directory using RECOVERY-01 --format v2 and
independently held manifest/signers pins and verifier. Do not execute files
directly from the archive or restore onto the running site. The full
isolated PG/WAL/S3/keys/rights/HTTP drill and measured RPO/RTO remain
required. See tor-recovery-release.md and i11-independent-dr-acceptance.md.

No production backup, independent trust custody or restore is claimed by
the presence of these files and synthetic tests.
