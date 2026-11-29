# MAIL-OPS-03 — product runtime admission (staged, not enabled)

This narrow configuration candidate depends on the integrated MAIL-05/06
implementation in #1412. It must not be merged or used independently on
an older release. Keep Draft until the parent and its actual worker
acceptance, exact-head CI and controlled operational review are complete.

The root-owned go-live validator previously refused all three existing
product flags, even explicit 0. Do not circumvent it with unreviewed
systemd overrides. The existing managed-runtime prerequisites, secret
validation, stop budget and MAIL-OPS-02 operator fence remain intact.

| Existing setting | Accepted by this candidate |
| --- | --- |
| TOR_MAIL_CAPTURE_REGISTRATION | 0/absent or 1 with a valid existing quota key |
| TOR_MAIL_REGISTRATION_DISPATCH_ENABLED | 0/absent or 1 with capture and the complete managed runtime |
| TOR_MAIL_SUPPORT_DISPATCH_ENABLED | 0/absent or 1 with the complete managed runtime |

Complete managed runtime means all three existing flags
TOR_PASSWORD_RESET_ENABLED, TOR_PASSWORD_RESET_QUEUE_ENABLED and
TOR_MAIL_DISPATCH_WORKER_ENABLED equal 1, with valid independent quota
and profile keys, key version, configured operator mailbox, and effective
130–180s stop budget. Capture alone records keyed signup evidence under
the existing retention policy; it neither starts a worker nor selects
registration delivery. No new application flag or default-on behavior.
A valid configuration never confers SMTP authorization.

Preserve default-off product delivery until the corresponding exact
PostgreSQL/worker/SMTP acceptance and real operator/provider approval.
Do not start accepting registration proof flows against an older binary.
Re-run the root-pinned diagnostic for the approved release and follow
the existing controlled startup and launch procedure. Do not set these
flags on the current VPS solely because this candidate exists.

The actual guard harness covers all 64 boolean combinations, missing
dependencies, disabled staging, capture-only key validation, stop
budget, invalid values, split-file duplicates and unknown news/relay
flags. Optional cloud feedback remains outside this change, pending
its separate cost/operational review. No production modification,
configuration secrets, real mail or provider contact.
