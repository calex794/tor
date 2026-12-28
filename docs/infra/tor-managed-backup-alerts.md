# DR-AUTO-04 — independent backup health alerts

Normal signed forward V2 deployment provisions tor-managed-backup-alerts.timer
alongside the existing backup timers. The monitor is separate from application
startup, backup jobs and the PostgreSQL service. No incoming network port, public
status page, notification credential or external account is created on deploy.

## Monitoring contract

Every five minutes, and once after installation, the monitor sends one small
HTTPS signal per check to the independently hosted Healthchecks.io ping API.
The API endpoint is fixed to hc-ping.com; successful checks send a normal ping,
failed/blocked/stale checks send a /fail ping. All enrolled check UUIDs are distinct; DR-AUTO-05 adds RELEASE.
The service sends an empty POST body: no chapter text, user data, IP inventory,
database output, S3 credentials, file names or other raw diagnostics. The
provider necessarily sees the connection's source IP, timing and signal.
No provider error or UUID is printed, even on a failed delivery. Only a
200 response with the actual OK body is accepted; redirects are not followed.

Check names and existing thresholds:

| Check | Evidence |
| --- | --- |
| HOST | The monitoring process itself ran and reached the independent provider |
| CONFIG | Current configuration matches a successful snapshot, maximum age 26 h |
| POSTGRES | Logical database snapshot, maximum age 26 h |
| S3_COPY | Last completed object-copy operation, maximum age 2 h |
| S3_VERIFY | Last full byte comparison and key sealing, maximum age 26 h |
| PITR_HEALTH | Last successful WAL/physical repository health observation, maximum age 10 min |
| RELEASE | Current committed signed V2 release has a confirmed offsite snapshot, catalog checked within 35 min |

The corresponding backup timer must be enabled/active and its service must not
report a failed run. A failure in a status subprocess fails that entire group;
one unavailable group does not suppress the other checks. These are local
evidence/health signals, NOT independent proof of a complete backup inventory
or restore. A temporarily fresh last backup is not a successful failed job.
The HOST signal is not an HTTP availability test of pandaolate.ru.

## One-time enrollment (outside Git, CI and deploy)

Use an independently hosted Healthchecks.io account/project. Configure seven
checks with a 5-minute period and 5-minute grace time, and select an actual
notification channel in the provider (for example email or Telegram). Do not
reuse a UUID across checks. The provider sends missing-heartbeat alerts even
if the entire VPS or outbound network is down. In nominal operation the
missing-ping deadline is 10 minutes from the last received ping, excluding
provider/notification delay. Explicit /fail pings do not wait for that deadline.

Install a root:root 0600 regular file /etc/tor/backup-alerts.env with these seven
literal keys (replace the placeholders with real check UUIDs, not entire URLs):

    TOR_DR_HC_HOST=REPLACE_WITH_CHECK_UUID
    TOR_DR_HC_CONFIG=REPLACE_WITH_CHECK_UUID
    TOR_DR_HC_POSTGRES=REPLACE_WITH_CHECK_UUID
    TOR_DR_HC_S3_COPY=REPLACE_WITH_CHECK_UUID
    TOR_DR_HC_S3_VERIFY=REPLACE_WITH_CHECK_UUID
    TOR_DR_HC_PITR_HEALTH=REPLACE_WITH_CHECK_UUID
    TOR_DR_HC_RELEASE=REPLACE_WITH_CHECK_UUID

The UUIDs are secrets. Preserve them in a protected recovery record independent
of the VPS; never put the file in Git or chat. Enrolling this root-only file
explicitly authorizes the fixed outbound signals. No external request is
attempted if the file is absent, invalid or missing any of the original six.
An existing six-check enrollment keeps delivering those checks; until RELEASE
is enrolled the monitor explicitly reports NOT_ENROLLED and exits nonzero. If a replacement VPS
uses new checks, retire the old ones only after the new checks are accepted.
Do not have old and replacement production hosts ping the same UUIDs at the
same time: one healthy host could hide another host's failure.

## Operator acceptance

    systemctl status tor-managed-backup-alerts.timer
    systemctl start tor-managed-backup-alerts.service
    journalctl -u tor-managed-backup-alerts.service -n 30 --no-pager

Confirm seven signals appear at the independent provider, including explicit
failures when appropriate. On a disposable host, simulate a stale status,
failed service, network failure and stopped heartbeat, then confirm the
notification channel receives failure and recovery notifications. On real
production, do not stop the database, site or backup services merely to test
alerts. Until notification delivery and missed-heartbeat behavior have been
observed, report external alerts as configured/unproved, not accepted.
The timer's successful exit proves delivery of the signals only; it does not
mean all reported backup states are healthy. Provider/API outage or an invalid
UUID makes the monitor exit nonzero; the site and backup jobs remain unaffected.

API reference: https://healthchecks.io/docs/http_api/
