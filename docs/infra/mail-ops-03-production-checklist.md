# MAIL-OPS-03 — first production acceptance of Postbox

Status: not executed. Software baseline: main
`ea65f9bed58f8dd1bc9e5933d9b0bc34e3621fb4`, #1408 merged.
[Post-merge Integration CI](https://github.com/calex794/tor/actions/runs/46283793259)
passed 23/23, and [Repository rules](https://github.com/calex794/tor/actions/runs/46283793342)
passed. A newer deployment SHA must have its own full acceptance. This is a
checklist for the owner of the dedicated TOR VPS, not a rollout script.

## A. Read-only checks before changing anything

From a trusted terminal on the TOR VPS (dig from dnsutils, OpenSSL, curl
and systemctl must already be available; install packages separately if approved):

```sh
dig +time=3 +tries=1 pandaolate.ru NS
dig +time=3 +tries=1 pandaolate.ru TXT
dig +time=3 +tries=1 _dmarc.pandaolate.ru TXT
dig +time=3 +tries=1 pandaolate.ru MX
getent ahosts postbox.cloud.yandex.net
timeout 15s openssl s_client -connect postbox.cloud.yandex.net:465 \
  -servername postbox.cloud.yandex.net \
  -verify_hostname postbox.cloud.yandex.net -verify_return_error -brief </dev/null
systemctl is-active tor-web.service
systemctl show tor-web.service --property=TimeoutStopUSec --value
readlink -f /opt/tor/current
curl --fail --silent --show-error --max-time 10 https://pandaolate.ru/readyz
```

Check DNS response status as well as answers. Timeout, SERVFAIL, and an
empty answer are different outcomes. A TLS success is not SMTP AUTH,
domain verification, or evidence of mail delivery. Do not send SMTP
credentials in a shell command. No MX change is required merely to
send mail through Postbox; preserve any existing inbound setup.

## B. Provider identity and DNS

After separate approval of cloud costs and configuration, reuse an existing
approved DNS zone and Postbox identity if available. Otherwise create an
identity for pandaolate.ru, select Easy DKIM, and obtain the two actual
CNAME names and targets from that identity. Never invent selectors or
delete the inactive rotation record. Query both exact names with
`dig +time=3 +tries=1 <record-name> CNAME` and compare against the console.
Require provider verification status Success.

For the root-domain SPF policy, preserve existing authorized senders.
If no SPF exists, the provider example is
`v=spf1 include:spf.postbox.yandexcloud.net ~all`.
If one exists, integrate the include before its terminal all mechanism;
do not add a second SPF policy. Multiple SPF policies are a blocker.
Check the full SPF expansion and lookup limit. Preserve a stricter
existing DMARC policy; if no policy exists, consider the documented
monitoring policy `v=DMARC1;p=none` before separately approving enforcement.

Use a dedicated sending service account in the identity's folder with
only the required postbox.sender permission and an API key scoped to
yc.postbox.send. Retain the credentials securely. Select the final
sender address explicitly; it must belong to the verified identity.
A Postbox identity ID, sender email, API key ID, and API key secret are
different inputs. Do not assume a proposed sender exists as an inbox.

## C. Cost and recovery gates

Review the billing account, actual cloud-wide consumption and approved
quotas (documented defaults 200 per rolling 24 hours and 1 per second),
current rate and the available free allowance. First 2,000 monthly
messages are free only to the extent still available. Accepted recipient
messages may be billed even if delivery fails. TOR conservatively charges
reserved attempts, including uncertain outcomes. Unknown free allowance
means zero; never reset counters to obtain free quota.

The approved software envelope is 500 RUB/month for Postbox, with
warnings at 100 and 300 RUB and news pause at 400 RUB. It is not approval
to incur costs or increase quotas, and is not a total-cloud spending cap.
Record a separate actual approved estimate before sending. Use the
current Moscow billing month and a protected independent evidence
document (billing baseline, external use, durable attempt counts,
recovery evidence and approved estimate); supply its SHA-256 in admin.
Hashing an assertion alone does not establish its truth.

Retain the existing quota key and profile master key/version independently
of database backups. For a first installation only, generate separate
32-byte keys using a secure random generator, retain them in approved
secret custody, and enter them without printing to shared terminals,
logs, tickets, chat or Git. Do not replace a bound key. Confirm recovery
against an isolated backup, never experiment on production tables.

## D. VPS configuration and release

Follow [MAIL-OPS-01](mail-ops-01-controlled-acceptance.md) for exact
root-owned environment file permissions, optional paired runtime drop-in,
keys and three managed flags. Start with all three flags disabled; do
not overwrite existing S3/PostgreSQL values or duplicate environment
names. Use an independently verified administrator mailbox for
TOR_MAIL_OPERATOR_TEST_RECIPIENT. Set the effective stop budget to 150s
within the supported 130–180s interval, using the separate mail drop-in
if needed. Do not replace the runtime or PostgreSQL overrides.

Use the reviewed, pinned release script from the approved SHA; for the
existing root-pinned copy on this host the diagnostic is:

```sh
sudo bash /root/tor-go-live.sh --check-runtime
```

First verify that this is the current approved script containing the
MAIL-OPS-01 diagnostic, not a stale copy. A redacted error blocks rollout.
TOR_RUNTIME_ENV_OK does not prove DNS, provider, or recovery. The stop
budget gate is enforced when the managed flags are selected. Check
effective systemd settings independently even while disabled.

Use the existing [one-click workflow](https://github.com/calex794/tor/actions/workflows/tor-one-click-release.yml)
and [production release procedure](tor-production-activation.md).
Record the exact approved 40-character main SHA, full CI, backup and
rollback evidence. Stage only or export v2 as appropriate to the
installed protocol; these modes do not constitute an installation.
Do not start a workflow against an unexpected new main. A normal
installation changes the running site and requires explicit approval.
A post-merge check does not deploy anything.

With a separate managed-startup approval, set the three flags together,
rerun the diagnostic including effective stop budget, and use the
approved release/restart procedure. A fresh process is locally stopped;
public reset ingress may enqueue references, so check that intended
ingress is part of the approval. No legacy MTA and no raw provider
credentials in runtime environment files.

## E. Exact operator test and working activation

1. Open https://pandaolate.ru/odmen/system-mail as the administrator
   whose live account email equals the independently configured test
   mailbox. Confirm sending is stopped.
2. Enter the actual identity ID, sender, API key ID and secret through
   the protected profile form. Confirm with the current administrator
   password. Save only the encrypted profile; the key is never shown again.
3. Verify current usage and limits, then reconcile the stopped month
   against independent evidence. Use the non-sending connection test
   (AUTH/NOOP). Success alone does not enable sending.
4. With explicit approval for one charged attempt, select operator_test,
   review and confirm once. Verify the provider receipt and durable
   result, exactly one reserved attempt, actual mailbox delivery and
   Authentication-Results (SPF/DKIM/DMARC and domain alignment). Do not
   export message content, addresses or the secret delivery code.
   If rejected, lost acknowledgement, missing inbox receipt, suppression
   or inconsistent budget: stop, investigate and reconcile; no automatic retry.
5. Stop sending, create new independently reviewed evidence after the
   test, then reconcile the same current month. The old evidence hash,
   Message-ID, prior profile, or old delivery code cannot substitute.
6. Confirm the provider feedback procedure and separately approve
   ordinary dispatch. Enter the 64-character code from the actual
   message and fresh administrator password. Confirm dispatch once.
   Test password recovery with an operator-owned account, not a real
   unrelated customer. Confirm successful reset and old-session revocation.
7. For emergency stop use the admin stop control. After restart, recovery
   or profile change, follow the staged acceptance again. A successful
   process rollback does not automatically restore safe mail authority.

## F. Feedback boundary

The signed relay already exists in source, but its production environment
names are not allowed by the current root runtime validator. Do not
bypass the allowlist via an undocumented drop-in or service environment.
It also requires separate approved cloud costs, restricted IAM and
actual feedback acceptance; see [relay contract](../contracts/mail-postbox-relay-v1.md).
Keep it disabled. Review existing provider suppression/feedback manually
and agree a safe feedback operating procedure before ordinary dispatch.
If automatic relay is required, handle its supported runtime configuration
and real acceptance as a separate narrow task after cost approval.
Do not weaken the existing requirement to review feedback evidence.

## G. Record only non-secret evidence

Record date/time, approved release SHA, stage results, verified DNS
status, approved budget and aggregate attempts, provider AUTH outcome,
delivery and alignment pass/fail, feedback/recovery review, and operator
approval references in a protected operational record. No secrets,
recipient addresses, message bodies, delivery codes or raw headers in
Git, public issue threads or CI. Unavailable observations are marked
unknown, not success. As of this document no production DNS observation,
cloud configuration, real SMTP AUTH/send, VPS change or activation
has been performed.

Provider documentation (reviewed 2026-11-29):
- https://yandex.cloud/ru/docs/postbox/concepts/dns-records
- https://yandex.cloud/ru/docs/postbox/operations/check-domain
- https://yandex.cloud/en/docs/postbox/operations/send-email
- https://yandex.cloud/ru/docs/postbox/pricing
- https://yandex.cloud/ru/docs/postbox/concepts/limits
