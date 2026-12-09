# MAIL-OPS-01 — controlled operator acceptance (not enabled)

Baseline: `477347cf`, #1391 merged and post-merge integration passed.
This slice extends the existing root-owned environment validator and release
shutdown envelope. It does not configure the VPS, provision keys, activate a
sender, contact Postbox or send real mail. The operator must explicitly approve
each of the following production actions.

For the production operator's concrete DNS, identity, release and evidence
checklist after MAIL-OPS-02, see [MAIL-OPS-03](mail-ops-03-production-checklist.md).
The checklist does not authorize or perform any production operation.

## 1. Prepare while disabled

Keep the existing `/etc/tor/tor-app.env` and optional
`/etc/tor/tor-runtime.env` + `30-runtime.conf` pair (root:root, 0700 directory,
0600 environment files, 0644 single-link drop-in). Do not source or log the files.
Use separate independently retained keys, never use sample or CI values:
 
| Parameter | Production configuration contract |
| --- | --- |
| TOR_PASSWORD_RESET_ENABLED | 0 until approved managed startup |
| TOR_PASSWORD_RESET_QUEUE_ENABLED | 0 until approved managed startup |
| TOR_MAIL_DISPATCH_WORKER_ENABLED | 0 until approved managed startup |
| TOR_MAIL_QUOTA_KEY | 32 nonzero random bytes, canonical lowercase 64 hex digits |
| TOR_POSTBOX_PROFILE_MASTER_KEY | independently generated nonzero 32 bytes, standard padded base64 |
| TOR_POSTBOX_PROFILE_KEY_VERSION | positive i32, retained with the key |
| TOR_MAIL_OPERATOR_TEST_RECIPIENT | independently verified administrator mailbox; conservative canonical lowercase ASCII local/domain syntax |

A version/master pair is required together. Mail keys must differ. Existing S3
and database settings remain disjoint and subject to their existing guards.
The mailbox value is syntax-checked, not proof of ownership.
The three enabled flags are accepted only together with all required mail
settings. This deliberately refuses production use of the legacy local MTA or
an ingress-only public reset queue. No new SMTP host or raw Postbox API
credential environment parameter is supported.

## 2. Verify shutdown and recovery before startup

Before permitting a managed mail runtime, an operator must install an effective
`TimeoutStopSec` between 130 and 180 seconds (recommended 150s), e.g. the
separate `35-mail-drain.conf` example; do not overwrite 30-runtime.conf.
The existing read-only `--check-runtime` gate checks the effective systemd
value only when mail is selected. Missing, invalid, unbounded or insufficient
time is refused. The service template uses 150s. V2 executor uses bounded
210s stop and 300s restart command deadlines. No automatic changes are made
to an installed unit or operator drop-in.

Run the trusted current go-live script's `--check-runtime` diagnostic as root.
It must report only `TOR_RUNTIME_ENV_OK` or redacted diagnostics; no credentials,
database changes or mail. This checks configuration, not the provider, DNS or
restore evidence. Verify key custody and recovery, existing quota key binding,
migrations, deployment path and effective unit on the real host separately.
Never rotate a previously bound quota key just to pass preflight.

## 3. Controlled acceptance (not executed here)

Keep public dispatch disabled at the launch fence. Enabling managed startup
requires separate operator approval; a new process is stopped but the reset
ingress may queue references. In /odmen/system-mail, save the encrypted profile,
review independent actual billing/restore evidence, reconcile the current
Moscow month, and perform the non-sending AUTH/NOOP probe. Select operator_test
only, using the independently verified configured account address. Confirm
once; verify the SMTP result, exactly one charge, actual mailbox delivery and
provider feedback. Stop and reconcile again. An accepted SMTP receipt is not
proof of inbox delivery; never retry an uncertain attempt automatically.

Before normal dispatch, separately approve the delivery/restore/feedback
evidence and the public reset flow. Reconcile again with a new evidence hash
after the accepted test has finished. The same administrator must enter the
64-character delivery code from that test message and confirm with a fresh
password. The server requires the latest activation to be the exact accepted
operator test for the same profile, month, database incarnation and actor.
A failed/missing test, a reused code after dispatch, changed profile, absent
ledger/correlation or unchanged reconciliation evidence refuses activation.
The code is a domain-separated HMAC of the test correlation, using the
existing quota key. The Message-ID or webhook marker is not the code.
The configured mailbox and live account address must still match the exact
charged recipient. The code is not provider-signed proof of inbox placement.
Registration confirmation, support notifications and opt-in news are separate
product source gates; do not claim they are installed outbound handlers.

No VPS change, real provider probe, real test send or production activation
was performed by this slice. CI uses synthetic configuration only.
